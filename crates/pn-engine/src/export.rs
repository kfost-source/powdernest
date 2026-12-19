//! Export of an approved job: a versioned JSON manifest and one 3MF file of
//! the arranged build, plus loading a manifest back to verify or replay it.
//!
//! The manifest records the engine version, printer profile, every
//! parameter, the seed, the metrics, the verifier result and, for each part
//! instance, its source file, mesh hash, copy index, rotation, translation
//! in voxels and millimetres, placed bounding box and volume. Parts that did
//! not come from a file (the random generator) are written next to the
//! manifest so the manifest and its folder are self-contained.

use crate::metrics::Metrics;
use crate::pipeline::{NestOutcome, PackerKind};
use crate::shapes::{rotated_extent, voxel_dims};
use pn_io::{ImportOptions, TmfItem, TmfObject, Unit};
use pn_model::{BuildGrid, ImportReport, Job, Layout, Params, Placement, PrinterProfile, RotationMode, UnplacedPart};
use pn_verify::VerifyReport;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const MANIFEST_SCHEMA: &str = "powdernest.manifest/1";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ManifestPart {
    pub index: u32,
    pub name: String,
    /// Path of the source file. Relative paths are relative to the manifest.
    pub source_file: Option<String>,
    pub source_sha256: Option<String>,
    pub units: String,
    /// SHA-256 of the repaired mesh on the 1 nm lattice.
    pub mesh_sha256: String,
    pub quantity: u32,
    pub priority: i32,
    pub rotation_mode: Option<RotationMode>,
    pub allowed_rotations: Option<Vec<u16>>,
    pub volume_mm3: f64,
    pub triangles: usize,
    pub import_report: ImportReport,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ManifestInstance {
    pub part: u32,
    pub copy: u32,
    pub source_file: Option<String>,
    pub mesh_sha256: String,
    /// Index into the rotation table, and the matrix for readers that do not
    /// have the table.
    pub rotation_index: u16,
    pub rotation_matrix: [[f64; 3]; 3],
    pub translation_voxels: [i32; 3],
    pub translation_mm: [f64; 3],
    pub bbox_min_mm: [f64; 3],
    pub bbox_max_mm: [f64; 3],
    pub volume_mm3: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub schema: String,
    pub engine_version: String,
    pub created_utc: String,
    pub approved_by_operator: bool,
    pub printer_profile: PrinterProfile,
    pub parameters: Params,
    pub seed: u64,
    pub packer: PackerKind,
    pub grid: BuildGrid,
    /// How to place a part from this manifest.
    pub placement_convention: String,
    pub stop_reason: String,
    pub search_rounds: u32,
    pub metrics: Metrics,
    pub verifier: VerifyReport,
    pub parts: Vec<ManifestPart>,
    pub instances: Vec<ManifestInstance>,
    pub unplaced: Vec<UnplacedPart>,
    pub build_file: String,
}

#[derive(Clone, Debug)]
pub struct ExportPaths {
    pub manifest: PathBuf,
    pub build_3mf: PathBuf,
    pub part_files: Vec<PathBuf>,
}

fn utc_now() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as i64;
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // civil-from-days (Howard Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, (rem % 3600) / 60, rem % 60)
}

fn safe_name(s: &str) -> String {
    let t: String = s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' }).collect();
    if t.is_empty() {
        "part".into()
    } else {
        t
    }
}

/// The world transform of a placement in millimetres: the rotation matrix
/// and the translation such that `world = R · p_mesh + T`.
pub fn placement_transform(job: &Job, grid: &BuildGrid, p: &Placement) -> ([[f64; 3]; 3], [f64; 3]) {
    let mesh = &job.parts[p.part as usize].mesh;
    let r = pn_model::rotation_matrix(p.rotation);
    // minimum corner of the rotated mesh, exactly as rotate_canonical finds it
    let integral = pn_model::rotation::ortho_matrix(p.rotation).is_some();
    let mut lo = [i64::MAX; 3];
    for v in &mesh.vertices {
        for a in 0..3 {
            let q = if integral {
                r[a][0] as i64 * v[0] as i64 + r[a][1] as i64 * v[1] as i64 + r[a][2] as i64 * v[2] as i64
            } else {
                (r[a][0] * v[0] as f64 + r[a][1] * v[1] as f64 + r[a][2] * v[2] as f64).round() as i64
            };
            lo[a] = lo[a].min(q);
        }
    }
    let mut t = [0.0; 3];
    for a in 0..3 {
        t[a] = (p.translation[a] as i64 * grid.voxel_nm - lo[a]) as f64 / 1e6;
    }
    (r, t)
}

pub fn build_manifest(job: &Job, out: &NestOutcome, profile: &PrinterProfile, approved: bool, build_file: &str, source_override: &[Option<String>]) -> Manifest {
    let grid = out.grid;
    let parts = job
        .parts
        .iter()
        .enumerate()
        .map(|(i, p)| ManifestPart {
            index: i as u32,
            name: p.name.clone(),
            source_file: source_override.get(i).cloned().flatten().or_else(|| p.source.clone()),
            source_sha256: p.source_hash.clone(),
            units: p.units.clone(),
            mesh_sha256: p.mesh_hash.clone(),
            quantity: p.quantity,
            priority: p.priority,
            rotation_mode: p.rotation_mode,
            allowed_rotations: p.allowed_rotations.clone(),
            volume_mm3: p.mesh.volume_mm3(),
            triangles: p.mesh.triangles.len(),
            import_report: p.report.clone(),
        })
        .collect::<Vec<_>>();
    let instances = out
        .layout
        .placements
        .iter()
        .map(|pl| {
            let part = &job.parts[pl.part as usize];
            let d = voxel_dims(rotated_extent(&part.mesh, pl.rotation), grid.voxel_nm);
            let ext = rotated_extent(&part.mesh, pl.rotation);
            let vmm = grid.voxel_mm();
            let tmm = [pl.translation[0] as f64 * vmm, pl.translation[1] as f64 * vmm, pl.translation[2] as f64 * vmm];
            let _ = d;
            ManifestInstance {
                part: pl.part,
                copy: pl.copy,
                source_file: parts[pl.part as usize].source_file.clone(),
                mesh_sha256: part.mesh_hash.clone(),
                rotation_index: pl.rotation,
                rotation_matrix: pn_model::rotation_matrix(pl.rotation),
                translation_voxels: pl.translation,
                translation_mm: tmm,
                bbox_min_mm: tmm,
                bbox_max_mm: [tmm[0] + ext[0] as f64 / 1e6, tmm[1] + ext[1] as f64 / 1e6, tmm[2] + ext[2] as f64 / 1e6],
                volume_mm3: part.mesh.volume_mm3(),
            }
        })
        .collect();
    Manifest {
        schema: MANIFEST_SCHEMA.into(),
        engine_version: pn_model::VERSION.into(),
        created_utc: utc_now(),
        approved_by_operator: approved,
        printer_profile: profile.clone(),
        parameters: out.params.clone(),
        seed: out.params.seed,
        packer: out.packer,
        grid,
        placement_convention: "Rotate the mesh by rotation_matrix (rotation_index in the engine's table), translate it so the minimum corner of its bounding box is at the origin, then translate by translation_voxels × voxel size. Coordinates are right-handed with Z as the build direction and the origin at the minimum corner of the build volume.".into(),
        stop_reason: out.stop_reason.as_str().into(),
        search_rounds: out.metrics.search_rounds,
        metrics: out.metrics.clone(),
        verifier: out.verify.clone(),
        parts,
        instances,
        unplaced: out.layout.unplaced.clone(),
        build_file: build_file.into(),
    }
}

/// Export a verified layout. Refuses a layout the verifier did not pass.
/// `approved` records that the operator approved the previewed build; the
/// application only calls this after approval.
pub fn export_job(dir: &Path, name: &str, job: &Job, out: &NestOutcome, profile: &PrinterProfile, approved: bool) -> Result<ExportPaths, String> {
    if !out.verify.pass {
        return Err("this layout did not pass the verifier and cannot be exported".into());
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let name = safe_name(name);
    let build_name = format!("{name}.3mf");
    // Parts without a source file are written next to the manifest.
    let mut overrides: Vec<Option<String>> = vec![None; job.parts.len()];
    let mut part_files = Vec::new();
    let needs_parts = job.parts.iter().any(|p| p.source.is_none());
    if needs_parts {
        let pdir = dir.join(format!("{name}-parts"));
        std::fs::create_dir_all(&pdir).map_err(|e| format!("cannot create {}: {e}", pdir.display()))?;
        for (i, p) in job.parts.iter().enumerate() {
            if p.source.is_some() {
                continue;
            }
            let file = format!("{:03}-{}.3mf", i, safe_name(&p.name));
            let path = pdir.join(&file);
            let f = std::fs::File::create(&path).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
            let ident = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, 0.0]];
            pn_io::write_3mf(&[TmfObject { name: &p.name, mesh: &p.mesh }], &[TmfItem { object: 0, transform: ident }], std::io::BufWriter::new(f)).map_err(|e| e.to_string())?;
            overrides[i] = Some(format!("{name}-parts/{file}"));
            part_files.push(path);
        }
    }
    // The arranged build: one object per part, one item per instance.
    let objects: Vec<TmfObject> = job.parts.iter().map(|p| TmfObject { name: &p.name, mesh: &p.mesh }).collect();
    let items: Vec<TmfItem> = out
        .layout
        .placements
        .iter()
        .map(|pl| {
            let (r, t) = placement_transform(job, &out.grid, pl);
            // 3MF uses row vectors: world = p · M + T, so M is R transposed.
            TmfItem { object: pl.part as usize, transform: [[r[0][0], r[1][0], r[2][0]], [r[0][1], r[1][1], r[2][1]], [r[0][2], r[1][2], r[2][2]], t] }
        })
        .collect();
    let build_path = dir.join(&build_name);
    let f = std::fs::File::create(&build_path).map_err(|e| format!("cannot write {}: {e}", build_path.display()))?;
    pn_io::write_3mf(&objects, &items, std::io::BufWriter::new(f)).map_err(|e| e.to_string())?;

    let manifest = build_manifest(job, out, profile, approved, &build_name, &overrides);
    let manifest_path = dir.join(format!("{name}.manifest.json"));
    let text = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    std::fs::write(&manifest_path, text).map_err(|e| format!("cannot write {}: {e}", manifest_path.display()))?;
    Ok(ExportPaths { manifest: manifest_path, build_3mf: build_path, part_files })
}

pub fn load_manifest(path: &Path) -> Result<Manifest, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let m: Manifest = serde_json::from_str(&text).map_err(|e| format!("{} is not a PowderNest manifest: {e}", path.display()))?;
    if m.schema != MANIFEST_SCHEMA {
        return Err(format!("{}: unsupported manifest schema '{}' (this version reads {MANIFEST_SCHEMA})", path.display(), m.schema));
    }
    Ok(m)
}

/// Re-import the parts a manifest names and check them against the recorded
/// mesh hashes. Returns the job and the layout the manifest describes.
pub fn job_from_manifest(m: &Manifest, manifest_path: &Path) -> Result<(Job, Layout), String> {
    let base = manifest_path.parent().unwrap_or(Path::new("."));
    let mut job = Job::default();
    for p in &m.parts {
        let Some(src) = &p.source_file else {
            return Err(format!("part '{}' has no source file recorded", p.name));
        };
        let mut path = PathBuf::from(src);
        if path.is_relative() {
            path = base.join(path);
        }
        let unit = Unit::parse(&p.units).unwrap_or(Unit::Mm);
        let mut e = pn_io::import_file(&path, &ImportOptions { unit, ..Default::default() }).map_err(|e| e.to_string())?;
        if e.mesh_hash != p.mesh_sha256 {
            return Err(format!("{}: the file no longer matches the manifest (mesh hash differs)", path.display()));
        }
        e.name = p.name.clone();
        e.quantity = p.quantity;
        e.priority = p.priority;
        e.rotation_mode = p.rotation_mode;
        e.allowed_rotations = p.allowed_rotations.clone();
        job.parts.push(e);
    }
    let layout = Layout {
        placements: m.instances.iter().map(|i| Placement { part: i.part, copy: i.copy, rotation: i.rotation_index, translation: i.translation_voxels }).collect(),
        unplaced: m.unplaced.clone(),
    };
    Ok((job, layout))
}
