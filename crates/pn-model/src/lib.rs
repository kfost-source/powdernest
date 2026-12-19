//! PowderNest data model.
//!
//! Everything downstream of import works on an integer lattice of 1 nm, so
//! that voxel occupancy is a pure function of (mesh, rotation, voxel size)
//! with no floating-point tolerance. See `docs/design-note.md` section 1.

pub mod geom;
pub mod job;
pub mod layout;
pub mod params;
pub mod rotation;

pub use geom::{Mesh, RawMesh};
pub use job::{ImportReport, Job, PartEntry};
pub use layout::{Layout, Placement, UnplacedPart, UnplacedReason};
pub use params::{
    BuildGrid, FieldError, Objective, Params, PlacementMode, PrinterProfile, RotationMode,
    SearchTuning,
};
pub use rotation::{rotate_canonical, rotation_count, rotation_matrix, rotations_for};

/// Engine version, stamped into the application, the installer and manifests.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub const NM_PER_UM: i64 = 1_000;
pub const NM_PER_MM: i64 = 1_000_000;

/// Largest coordinate the i32 nanometre lattice may hold (about 2 m).
pub const MAX_EXTENT_NM: i64 = 2_000_000_000;

/// Convert millimetres to lattice nanometres, rounding to nearest.
pub fn mm_to_nm(mm: f64) -> i64 {
    (mm * NM_PER_MM as f64).round() as i64
}

pub fn nm_to_mm(nm: i64) -> f64 {
    nm as f64 / NM_PER_MM as f64
}
