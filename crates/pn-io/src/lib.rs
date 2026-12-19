//! PowderNest mesh import, repair and export.
//!
//! Reading is two steps. A reader (`read_raw_bytes`) turns STL, OBJ or 3MF
//! bytes into a [`RawMesh`]: floating-point positions in the file's own units
//! and a triangle list that may be a soup. [`import_raw`] then snaps that to
//! the 1 nm lattice, repairs it and returns a closed, outward-wound
//! [`Mesh`] together with an [`ImportReport`] that counts every change.
//!
//! Nothing in this crate panics on malformed input; every failure is an
//! [`ImportError`] whose text tells a machine operator what to do next.

#![forbid(unsafe_code)]

mod obj;
mod repair;
mod solid;
mod stl;
mod tmf;
mod xml;

#[cfg(test)]
mod tests;

use sha2::{Digest, Sha256};
use std::fmt;
use std::path::Path;

pub use pn_model::{ImportReport, Mesh, PartEntry, RawMesh};
pub use repair::import_raw;
pub use stl::write_stl_binary;
pub use tmf::{write_3mf, TmfItem, TmfObject};

/// `import_file` refuses files larger than this before reading them: the
/// whole file and its raw mesh are held in memory during import (roughly four
/// times the size of a binary STL at the peak).
pub const MAX_FILE_BYTES: u64 = 1024 * 1024 * 1024;

/// Length unit of a source file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Unit {
    Um,
    Mm,
    Cm,
    M,
    Inch,
}

impl Unit {
    /// Millimetres per one file unit.
    pub fn mm_per_unit(self) -> f64 {
        match self {
            Unit::Um => 0.001,
            Unit::Mm => 1.0,
            Unit::Cm => 10.0,
            Unit::M => 1000.0,
            Unit::Inch => 25.4,
        }
    }

    /// Parse a unit name. Accepts the short names returned by
    /// [`Unit::as_str`] and the long names used by 3MF, case-insensitively.
    pub fn parse(s: &str) -> Option<Unit> {
        let t = s.trim().to_lowercase();
        Some(match t.as_str() {
            "um" | "µm" | "μm" | "micron" | "microns" | "micrometer" | "micrometre" => Unit::Um,
            "mm" | "millimeter" | "millimetre" | "millimeters" | "millimetres" => Unit::Mm,
            "cm" | "centimeter" | "centimetre" | "centimeters" | "centimetres" => Unit::Cm,
            "m" | "meter" | "metre" | "meters" | "metres" => Unit::M,
            "in" | "inch" | "inches" | "\"" => Unit::Inch,
            _ => return None,
        })
    }

    /// Short name: "um", "mm", "cm", "m" or "in".
    pub fn as_str(self) -> &'static str {
        match self {
            Unit::Um => "um",
            Unit::Mm => "mm",
            Unit::Cm => "cm",
            Unit::M => "m",
            Unit::Inch => "in",
        }
    }
}

impl fmt::Display for Unit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// File format, as detected from the content.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    StlBinary,
    StlAscii,
    Obj,
    ThreeMf,
}

impl fmt::Display for Format {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Format::StlBinary => "binary STL",
            Format::StlAscii => "ASCII STL",
            Format::Obj => "OBJ",
            Format::ThreeMf => "3MF",
        })
    }
}

/// Import settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportOptions {
    /// Unit to assume when the file does not declare one (STL and OBJ never
    /// do; 3MF always does).
    pub unit: Unit,
    /// Holes with at most this many boundary edges are closed automatically;
    /// a larger hole rejects the file.
    pub max_hole_edges: usize,
}

impl Default for ImportOptions {
    fn default() -> Self {
        ImportOptions { unit: Unit::Mm, max_hole_edges: 64 }
    }
}

/// Why a file could not be imported (or written).
#[derive(Clone, Debug, PartialEq)]
pub enum ImportError {
    /// The file could not be read from disk.
    Io { path: String, message: String },
    /// The file has no bytes.
    EmptyFile,
    /// Neither the content nor the extension identifies a supported format.
    UnknownFormat { ext: String },
    /// The file is recognisably of `format` but is corrupt or truncated.
    Malformed { format: Format, message: String },
    /// The file is valid but uses something this importer does not handle.
    /// The message is a complete sentence for the operator.
    Unsupported { message: String },
    /// No triangles.
    EmptyMesh,
    /// A coordinate is NaN or infinite.
    NonFinite,
    /// A triangle refers to a vertex that does not exist.
    IndexOutOfRange { index: u64, vertices: usize },
    /// `mm_per_unit` is not a positive finite number.
    BadScale,
    /// The part is larger than the lattice can hold.
    TooBig { size_mm: [f64; 3], limit_mm: f64 },
    /// Every point lands on the same lattice position.
    ZeroSize,
    /// `edges` edges are shared by more than two triangles.
    NonManifold { edges: usize },
    /// The mesh has holes and at least one is too large to close.
    OpenMesh { open_edges: usize, holes: usize, largest_hole_edges: usize, max_hole_edges: usize },
    /// The open edges do not form simple loops.
    BadBoundary { open_edges: usize },
    /// Holes were small enough but could not be closed cleanly.
    HoleFillFailed { holes: usize },
    /// A shell has no consistent orientation.
    NotOrientable,
    /// The mesh (or one of its shells) encloses no volume.
    ZeroVolume,
    /// The repaired mesh failed the final closed-and-oriented check.
    Invalid { reason: String },
    /// Writing a file failed.
    Write { message: String },
    /// Any of the above, with the name of the file it happened in.
    InFile { name: String, error: Box<ImportError> },
}

impl ImportError {
    /// The underlying error with any file-name wrapper removed.
    pub fn root(&self) -> &ImportError {
        match self {
            ImportError::InFile { error, .. } => error.root(),
            other => other,
        }
    }

    pub(crate) fn malformed(format: Format, message: impl Into<String>) -> ImportError {
        ImportError::Malformed { format, message: message.into() }
    }

    pub(crate) fn unsupported(message: impl Into<String>) -> ImportError {
        ImportError::Unsupported { message: message.into() }
    }

    fn in_file(self, name: &str) -> ImportError {
        match self {
            e @ ImportError::InFile { .. } => e,
            e => ImportError::InFile { name: name.to_string(), error: Box::new(e) },
        }
    }
}

fn fmt_mm(v: f64) -> String {
    if !v.is_finite() || v.abs() >= 1e12 {
        "more than 1e12".to_string()
    } else if v.abs() >= 100.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.3}")
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

const FIX_IN_CAD: &str = "Repair the model in CAD and re-export.";

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImportError::Io { path, message } => write!(f, "cannot read {path}: {message}"),
            ImportError::EmptyFile => {
                write!(f, "the file is empty (0 bytes). Export the part again.")
            }
            ImportError::UnknownFormat { ext } => {
                if ext.is_empty() {
                    write!(f, "the file format was not recognised. ")?;
                } else {
                    write!(f, "the file format was not recognised (extension \".{ext}\"). ")?;
                }
                write!(f, "Supported formats are STL (binary or ASCII), OBJ and 3MF.")
            }
            ImportError::Malformed { format, message } => {
                write!(f, "not a valid {format} file: {message}")
            }
            ImportError::Unsupported { message } => f.write_str(message),
            ImportError::EmptyMesh => {
                write!(f, "the file contains no triangles. Export the part again as a mesh.")
            }
            ImportError::NonFinite => write!(
                f,
                "the mesh contains a coordinate that is not a finite number (NaN or infinity). \
                 The file is corrupt; re-export the model."
            ),
            ImportError::IndexOutOfRange { index, vertices } => write!(
                f,
                "a triangle refers to vertex {index} but the mesh has only {vertices} vertices. \
                 The file is corrupt; re-export the model."
            ),
            ImportError::BadScale => write!(
                f,
                "the unit scale must be a positive, finite number of millimetres per file unit."
            ),
            ImportError::TooBig { size_mm, limit_mm } => write!(
                f,
                "the part measures {} x {} x {} mm, which is over the {} mm limit. This usually \
                 means the wrong units were chosen (for example metres or inches read as \
                 millimetres, or the reverse); select the unit the file was exported in and \
                 import it again.",
                fmt_mm(size_mm[0]),
                fmt_mm(size_mm[1]),
                fmt_mm(size_mm[2]),
                fmt_mm(*limit_mm)
            ),
            ImportError::ZeroSize => write!(
                f,
                "the part has no size: every point lands on the same position of the 1 nm \
                 lattice. Check the import units and import the file again."
            ),
            ImportError::NonManifold { edges } => write!(
                f,
                "the mesh has {} (an edge shared by more than two triangles), so its inside \
                 and outside are not well defined. {FIX_IN_CAD}",
                plural(*edges, "non-manifold edge", "non-manifold edges")
            ),
            ImportError::OpenMesh { open_edges, holes, largest_hole_edges, max_hole_edges } => {
                write!(
                    f,
                    "the mesh has {} ({}); the largest has {} edges, which is too large to \
                     close safely (the limit is {}). {FIX_IN_CAD}",
                    plural(*holes, "hole", "holes"),
                    plural(*open_edges, "open edge", "open edges"),
                    largest_hole_edges,
                    max_hole_edges
                )
            }
            ImportError::BadBoundary { open_edges } => write!(
                f,
                "the mesh is not watertight and its {} do not form simple closed loops, so the \
                 gaps cannot be closed automatically. {FIX_IN_CAD}",
                plural(*open_edges, "open edge", "open edges")
            ),
            ImportError::HoleFillFailed { holes } => write!(
                f,
                "the mesh has {} that cannot be closed without creating overlapping \
                 triangles. {FIX_IN_CAD}",
                plural(*holes, "hole", "holes")
            ),
            ImportError::NotOrientable => write!(
                f,
                "the mesh surface cannot be given a consistent inside and outside (it is \
                 one-sided, like a Moebius strip). {FIX_IN_CAD}"
            ),
            ImportError::ZeroVolume => write!(
                f,
                "the mesh has zero or negative volume: it is a flat or zero-thickness surface, \
                 not a solid. Give the model thickness in CAD and re-export."
            ),
            ImportError::Invalid { reason } => {
                write!(f, "the repaired mesh failed its final check: {reason}. {FIX_IN_CAD}")
            }
            ImportError::Write { message } => write!(f, "cannot write the file: {message}"),
            ImportError::InFile { name, error } => write!(f, "{name}: {error}"),
        }
    }
}

impl std::error::Error for ImportError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ImportError::InFile { error, .. } => Some(error.as_ref()),
            _ => None,
        }
    }
}

fn normalize_ext(ext_hint: &str) -> String {
    ext_hint.trim().trim_start_matches('.').to_ascii_lowercase()
}

fn skip_bom_and_space(bytes: &[u8]) -> &[u8] {
    let b = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let n = b.iter().take_while(|c| c.is_ascii_whitespace()).count();
    &b[n..]
}

fn starts_with_solid(bytes: &[u8]) -> bool {
    let t = skip_bom_and_space(bytes);
    t.len() >= 5
        && t[..5].eq_ignore_ascii_case(b"solid")
        && t.get(5).is_none_or(|c| c.is_ascii_whitespace())
}

fn contains_ci(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w.eq_ignore_ascii_case(needle))
}

const SNIFF_BYTES: usize = 64 * 1024;

/// Text files have no NUL bytes; binary STL headers and float data do.
fn is_text(bytes: &[u8]) -> bool {
    !bytes[..bytes.len().min(1024)].contains(&0)
}

fn looks_like_ascii_stl(bytes: &[u8]) -> bool {
    if !starts_with_solid(bytes) || !is_text(bytes) {
        return false;
    }
    let head = &bytes[..bytes.len().min(SNIFF_BYTES)];
    contains_ci(head, b"facet") || contains_ci(head, b"endsolid")
}

fn looks_like_obj(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(SNIFF_BYTES)];
    if head.contains(&0) {
        return false;
    }
    head.split(|&c| c == b'\n' || c == b'\r').any(|line| {
        let mut toks = line.split(|c| c.is_ascii_whitespace()).filter(|t| !t.is_empty());
        toks.next() == Some(b"v".as_slice())
            && toks.take(3).filter(|t| stl::parse_f64(t).is_some()).count() == 3
    })
}

fn detect_format(bytes: &[u8], ext: &str) -> Result<Format, ImportError> {
    if bytes.is_empty() {
        return Err(ImportError::EmptyFile);
    }
    if bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06") {
        return Ok(Format::ThreeMf);
    }
    if stl::binary_size_matches(bytes) {
        return Ok(Format::StlBinary);
    }
    if looks_like_ascii_stl(bytes) {
        return Ok(Format::StlAscii);
    }
    if looks_like_obj(bytes) {
        return Ok(Format::Obj);
    }
    match ext {
        "stl" if starts_with_solid(bytes) && is_text(bytes) => Ok(Format::StlAscii),
        "stl" => Ok(Format::StlBinary),
        "obj" => Ok(Format::Obj),
        "3mf" => Ok(Format::ThreeMf),
        _ => Err(ImportError::UnknownFormat { ext: ext.to_string() }),
    }
}

/// Read a mesh file from memory.
///
/// The format is detected from the content first and from `ext_hint`
/// ("stl", "obj", "3mf", with or without a leading dot) second. Positions
/// are in file units; the third value is the unit the file itself declares
/// (3MF only).
pub fn read_raw_bytes(
    bytes: &[u8],
    ext_hint: &str,
) -> Result<(RawMesh, Format, Option<Unit>), ImportError> {
    let ext = normalize_ext(ext_hint);
    let format = detect_format(bytes, &ext)?;
    let (raw, unit) = match format {
        Format::StlBinary => (stl::read_binary(bytes)?, None),
        Format::StlAscii => (stl::read_ascii(bytes)?, None),
        Format::Obj => (obj::read(bytes)?, None),
        Format::ThreeMf => {
            let (raw, unit) = tmf::read(bytes)?;
            (raw, Some(unit))
        }
    };
    if raw.triangles.is_empty() {
        return Err(ImportError::EmptyMesh);
    }
    Ok((raw, format, unit))
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn import_named(
    name: &str,
    bytes: &[u8],
    ext_hint: &str,
    opts: &ImportOptions,
) -> Result<PartEntry, ImportError> {
    let (raw, _format, file_unit) = read_raw_bytes(bytes, ext_hint)?;
    let unit = file_unit.unwrap_or(opts.unit);
    let (mesh, mut report) = import_raw(&raw, unit.mm_per_unit(), opts)?;
    if let Some(u) = file_unit {
        if u != opts.unit {
            report.notes.push(format!(
                "The file declares its own unit ({}); the import unit setting ({}) was not used.",
                u.as_str(),
                opts.unit.as_str()
            ));
        }
    }
    let mut part = PartEntry::new(name, mesh, report);
    part.source_hash = Some(sha256_hex(bytes));
    part.units = unit.as_str().to_string();
    Ok(part)
}

/// Import a part from bytes already in memory.
///
/// Fills `name`, `source_hash` (SHA-256 of `bytes`), `units`, `mesh`,
/// `mesh_hash` and `report`; quantity is 1. A unit declared by the file
/// (3MF) takes precedence over `opts.unit`.
pub fn import_bytes(
    name: &str,
    bytes: &[u8],
    ext_hint: &str,
    opts: &ImportOptions,
) -> Result<PartEntry, ImportError> {
    import_named(name, bytes, ext_hint, opts).map_err(|e| {
        let ext = normalize_ext(ext_hint);
        let suffix = format!(".{ext}");
        if ext.is_empty() || name.to_ascii_lowercase().ends_with(&suffix) {
            e.in_file(name)
        } else {
            e.in_file(&format!("{name}{suffix}"))
        }
    })
}

/// Import a part from a file. The part name is the file stem and `source`
/// is the path as given.
pub fn import_file(path: &Path, opts: &ImportOptions) -> Result<PartEntry, ImportError> {
    let shown = path.display().to_string();
    let label = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| shown.clone());
    let io_err = |e: std::io::Error| ImportError::Io { path: shown.clone(), message: e.to_string() };
    let meta = std::fs::metadata(path).map_err(io_err)?;
    if !meta.is_file() {
        return Err(ImportError::Io { path: shown, message: "this is not a file".to_string() });
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(ImportError::unsupported(format!(
            "the file is {:.1} GiB, which is over the 1 GiB import limit. Export the part with \
             a coarser mesh.",
            meta.len() as f64 / (1u64 << 30) as f64
        ))
        .in_file(&label));
    }
    let bytes = std::fs::read(path).map_err(io_err)?;
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| label.clone());
    let ext = path.extension().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut part = import_named(&name, &bytes, &ext, opts).map_err(|e| e.in_file(&label))?;
    part.source = Some(shown);
    Ok(part)
}

/// The mesh as a `RawMesh` with positions in millimetres.
pub fn raw_from_mesh(mesh: &Mesh) -> RawMesh {
    RawMesh {
        positions: mesh
            .vertices
            .iter()
            .map(|v| [v[0] as f64 / 1e6, v[1] as f64 / 1e6, v[2] as f64 / 1e6])
            .collect(),
        triangles: mesh.triangles.clone(),
    }
}
