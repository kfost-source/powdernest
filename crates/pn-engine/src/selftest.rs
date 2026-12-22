//! The built-in self-test: a small seeded job taken through generation,
//! import, voxelization, nesting, verification and export, compared with
//! expected results. Runs in well under a minute.
//!
//! Integer stages (generator, importer, voxelizer, verifier) are compared
//! exactly. The layout itself comes from a floating-point FFT whose rounding
//! can differ between CPU families, so it is checked for what matters:
//! every part placed, verifier passed, two runs identical, and the build
//! height no worse than the expected value.

use crate::pipeline::{nest, NestOptions, PackerKind};
use pn_gen::{GenSpec, Preset, SizeRange};
use pn_model::{ImportReport, Job, Layout, Mesh, Params, PartEntry, Placement, PrinterProfile};
use serde::{Deserialize, Serialize};
use std::time::Instant;

/// Expected values, recorded from the reference run of this version.
pub const EXPECT_GENERATOR: u64 = 0x77e8_4882_a010_2bc9;
pub const EXPECT_MESHES: u64 = 0x4676_910a_34f4_c802;
pub const EXPECT_VOXELS: u64 = 0x7753_e523_3c08_6b50;
/// Build height of the reference layout, in voxels.
pub const EXPECT_HEIGHT_VOXELS: i64 = 94;
/// Allowance for CPUs whose floating point rounds differently: one packing cell.
pub const HEIGHT_TOLERANCE_VOXELS: i64 = 4;
pub const EXPECT_LAYOUT: u64 = 0x8791_3376_2e13_cd4c;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Check {
    pub name: String,
    pub pass: bool,
    pub detail: String,
    pub seconds: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SelfTestReport {
    pub pass: bool,
    pub checks: Vec<Check>,
    pub seconds: f64,
    pub version: String,
}

fn fnv(h: &mut u64, bytes: &[u8]) {
    for b in bytes {
        *h ^= *b as u64;
        *h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
}

fn cube(n_vox: i32, voxel_um: i32) -> Mesh {
    let s = n_vox * voxel_um * 1000;
    Mesh {
        vertices: vec![[0, 0, 0], [s, 0, 0], [s, s, 0], [0, s, 0], [0, 0, s], [s, 0, s], [s, s, s], [0, s, s]],
        triangles: vec![[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7]],
    }
}

pub fn layout_digest(layout: &Layout) -> u64 {
    let mut p = layout.placements.clone();
    p.sort_by_key(|x| (x.part, x.copy));
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for x in &p {
        fnv(&mut h, &x.part.to_le_bytes());
        fnv(&mut h, &x.copy.to_le_bytes());
        fnv(&mut h, &x.rotation.to_le_bytes());
        for t in x.translation {
            fnv(&mut h, &t.to_le_bytes());
        }
    }
    h
}

/// Run the self-test. `progress` is called with the name of each check as
/// it starts.
pub fn run(progress: &dyn Fn(&str)) -> SelfTestReport {
    let t_all = Instant::now();
    let mut checks: Vec<Check> = Vec::new();
    let mut add = |name: &str, t: Instant, pass: bool, detail: String| {
        checks.push(Check { name: name.to_string(), pass, detail, seconds: t.elapsed().as_secs_f64() });
    };
    let profile = PrinterProfile::builtin();
    let build = [30.0, 30.0, 30.0];
    let mut params = Params::from_profile(&profile);
    params.voxel_size_um = 100;
    params.build_volume_mm = build;
    params.gap_linear_voxels = 6;
    params.gap_diagonal_voxels = 6;
    params.seed = 20_261_219;
    params.time_budget_s = 45.0;
    params.tuning.max_rounds = Some(4);
    params.tuning.packing_cells_target = 500_000;

    // 1. generator
    progress("Generating a seeded random job");
    let t = Instant::now();
    let mut spec = GenSpec::new(params.seed, Preset::Mixed, 70, build);
    spec.size = Some(SizeRange::AbsoluteMm { min: 2.5, max: 9.0 });
    let parts = pn_gen::generate(&spec);
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for p in &parts {
        fnv(&mut h, p.name.as_bytes());
        fnv(&mut h, &p.quantity.to_le_bytes());
        for v in &p.raw.positions {
            for c in v {
                fnv(&mut h, &c.to_le_bytes());
            }
        }
        for tr in &p.raw.triangles {
            for i in tr {
                fnv(&mut h, &i.to_le_bytes());
            }
        }
    }
    add("generator", t, h == EXPECT_GENERATOR, format!("{} parts, digest {h:#018x} (expected {EXPECT_GENERATOR:#018x})", parts.len()));

    // 2. import
    progress("Importing the generated parts");
    let t = Instant::now();
    let (job, notes) = crate::gen::job_from_parts(&parts);
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for p in &job.parts {
        fnv(&mut h, p.mesh_hash.as_bytes());
    }
    add(
        "import",
        t,
        notes.is_empty() && h == EXPECT_MESHES,
        format!("{} parts imported, {} rejected, digest {h:#018x} (expected {EXPECT_MESHES:#018x})", job.parts.len(), notes.len()),
    );

    // 3. voxelizer, and agreement between the packer's and the verifier's
    progress("Voxelizing");
    let t = Instant::now();
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut agree = true;
    for (i, p) in job.parts.iter().enumerate().take(6) {
        let rot = (i * 5 % 24) as u16;
        let solid = crate::vox::Solid::new(&p.mesh, rot);
        let cell = 250_000i64;
        let g = solid.voxelize_all(cell);
        fnv(&mut h, &g.digest().to_le_bytes());
        let shape = pn_verify::Shape::new(&p.mesh, rot, cell);
        let v = shape.level(1).extract(&shape.solid, [0, 0, 0], g.dims);
        for z in 0..g.dims[2] {
            for y in 0..g.dims[1] {
                for x in 0..g.dims[0] {
                    agree &= g.get(x, y, z) == v.get(x, y, z);
                }
            }
        }
    }
    add(
        "voxelizer",
        t,
        agree && h == EXPECT_VOXELS,
        format!("packer and verifier voxelizers {}, digest {h:#018x} (expected {EXPECT_VOXELS:#018x})", if agree { "agree bit for bit" } else { "DISAGREE" }),
    );

    // 4. verifier known answers: cubes exactly at the gap pass, one voxel closer fails
    progress("Checking the verifier against known answers");
    let t = Instant::now();
    let mut kp = Params::from_profile(&profile);
    kp.voxel_size_um = 50;
    kp.build_volume_mm = [5.0, 5.0, 5.0];
    kp.gap_linear_voxels = 7;
    kp.gap_diagonal_voxels = 4;
    let kjob = Job { parts: vec![PartEntry::new("a", cube(20, 50), ImportReport::default()), PartEntry::new("b", cube(20, 50), ImportReport::default())] };
    let at = |t2: [i32; 3]| {
        let layout = Layout { placements: vec![Placement { part: 0, copy: 0, rotation: 0, translation: [5, 5, 5] }, Placement { part: 1, copy: 0, rotation: 0, translation: t2 }], unplaced: vec![] };
        pn_verify::verify(&kjob, &kp, &layout, &pn_verify::VerifyOptions::default()).pass
    };
    let results = [at([32, 5, 5]), !at([31, 5, 5]), at([29, 29, 5]), !at([28, 28, 5]), !at([5, 5, 81]), at([5, 5, 80])];
    add("verifier", t, results.iter().all(|r| *r), format!("{} of {} known-answer cases correct", results.iter().filter(|r| **r).count(), results.len()));

    // 5. nesting, twice
    progress("Nesting with the true-shape packer");
    let t = Instant::now();
    let opts = NestOptions { packer: PackerKind::TrueShape, measure_energy: false, ..Default::default() };
    let first = nest(&job, &params, &profile, &opts);
    let second = nest(&job, &params, &profile, &opts);
    let mut outcome = None;
    match (first, second) {
        (Ok(a), Ok(b)) => {
            let same = a.layout == b.layout;
            let all = a.metrics.parts_placed == a.metrics.parts_requested;
            let h_ok = a.metrics.build_height_voxels <= EXPECT_HEIGHT_VOXELS + HEIGHT_TOLERANCE_VOXELS;
            let d = layout_digest(&a.layout);
            add(
                "nesting",
                t,
                a.verify.pass && a.warnings.is_empty() && same && all && h_ok,
                format!(
                    "{} of {} placed, height {} voxels (reference {}), verifier {}, two runs {}, layout {} the reference layout ({d:#018x})",
                    a.metrics.parts_placed,
                    a.metrics.parts_requested,
                    a.metrics.build_height_voxels,
                    EXPECT_HEIGHT_VOXELS,
                    if a.verify.pass { "passed" } else { "FAILED" },
                    if same { "identical" } else { "DIFFER" },
                    if d == EXPECT_LAYOUT { "matches" } else { "differs from" },
                ),
            );
            outcome = Some(a);
        }
        (Err(e), _) | (_, Err(e)) => add("nesting", t, false, format!("nesting failed: {e}")),
    }

    // 6. baseline
    progress("Nesting with the bounding-box baseline");
    let t = Instant::now();
    match nest(&job, &params, &profile, &NestOptions { packer: PackerKind::BoundingBox, measure_energy: false, ..Default::default() }) {
        Ok(b) => add("baseline", t, b.verify.pass, format!("{} of {} placed, height {} voxels, verifier {}", b.metrics.parts_placed, b.metrics.parts_requested, b.metrics.build_height_voxels, if b.verify.pass { "passed" } else { "FAILED" })),
        Err(e) => add("baseline", t, false, format!("baseline failed: {e}")),
    }

    // 7. export and read back
    progress("Exporting and re-verifying from the manifest");
    let t = Instant::now();
    if let Some(out) = outcome {
        let dir = std::env::temp_dir().join(format!("powdernest-selftest-{}", std::process::id()));
        let res = (|| -> Result<String, String> {
            let paths = crate::export::export_job(&dir, "selftest", &job, &out, &profile, false)?;
            let m = crate::export::load_manifest(&paths.manifest)?;
            let (job2, layout2) = crate::export::job_from_manifest(&m, &paths.manifest)?;
            let rep = pn_verify::verify(&job2, &m.parameters, &layout2, &pn_verify::VerifyOptions { measure_gaps: false, ..Default::default() });
            if !rep.pass {
                return Err("the re-imported layout failed verification".into());
            }
            if layout2.placements != out.layout.placements {
                return Err("the manifest does not reproduce the layout".into());
            }
            Ok(format!("manifest and 3MF written, re-imported and verified ({} instances)", layout2.placements.len()))
        })();
        let _ = std::fs::remove_dir_all(&dir);
        match res {
            Ok(d) => add("export", t, true, d),
            Err(e) => add("export", t, false, e),
        }
    } else {
        add("export", t, false, "skipped because nesting failed".into());
    }

    let pass = checks.iter().all(|c| c.pass);
    SelfTestReport { pass, checks, seconds: t_all.elapsed().as_secs_f64(), version: pn_model::VERSION.to_string() }
}
