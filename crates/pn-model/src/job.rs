//! Jobs: the parts an operator has loaded and how many of each to nest.

use crate::geom::Mesh;
use crate::params::RotationMode;
use crate::rotation::rotations_for;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// What import did to a mesh. Every repair is counted so the operator can see
/// what was changed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportReport {
    /// Triangles in the source file.
    pub source_triangles: usize,
    /// Vertices merged because they coincided on the 1 nm lattice.
    pub merged_vertices: usize,
    /// Zero-area triangles removed.
    pub removed_degenerate: usize,
    /// Exact duplicate triangles removed.
    pub removed_duplicates: usize,
    /// Triangles whose winding was flipped to make the mesh consistent.
    pub flipped_triangles: usize,
    /// Holes closed, and the triangles added to close them.
    pub filled_holes: usize,
    pub hole_triangles_added: usize,
    /// Disconnected shells kept; several shells form one rigid part.
    pub shells: usize,
    /// Fully enclosed void shells removed (voids are treated as solid).
    pub removed_void_shells: usize,
    /// Anything else worth telling the operator.
    pub notes: Vec<String>,
}

impl ImportReport {
    /// True if import changed the geometry beyond lattice snapping.
    pub fn repaired(&self) -> bool {
        self.removed_degenerate > 0
            || self.removed_duplicates > 0
            || self.flipped_triangles > 0
            || self.filled_holes > 0
            || self.removed_void_shells > 0
    }

    /// One line for the parts list, or `None` if nothing was changed.
    pub fn summary(&self) -> Option<String> {
        let mut parts = Vec::new();
        if self.removed_degenerate > 0 {
            parts.push(format!("removed {} degenerate triangle(s)", self.removed_degenerate));
        }
        if self.removed_duplicates > 0 {
            parts.push(format!("removed {} duplicate triangle(s)", self.removed_duplicates));
        }
        if self.flipped_triangles > 0 {
            parts.push(format!("fixed winding of {} triangle(s)", self.flipped_triangles));
        }
        if self.filled_holes > 0 {
            parts.push(format!("closed {} hole(s)", self.filled_holes));
        }
        if self.removed_void_shells > 0 {
            parts.push(format!("filled {} internal void(s)", self.removed_void_shells));
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join(", "))
        }
    }
}

/// One line of the parts list.
#[derive(Clone, Debug)]
pub struct PartEntry {
    pub name: String,
    /// Path of the source file, if the part came from disk.
    pub source: Option<String>,
    /// SHA-256 of the source file bytes, hex.
    pub source_hash: Option<String>,
    /// Unit the source file was interpreted in ("mm", "cm", "m", "in", "um").
    pub units: String,
    pub mesh: Arc<Mesh>,
    /// `Mesh::content_hash` of the repaired lattice mesh.
    pub mesh_hash: String,
    pub quantity: u32,
    /// Higher priority parts are placed first when not everything fits.
    pub priority: i32,
    /// Per-part override of the global rotation mode.
    pub rotation_mode: Option<RotationMode>,
    /// Optional explicit list of allowed rotation indices (intersected with
    /// the mode's set).
    pub allowed_rotations: Option<Vec<u16>>,
    pub report: ImportReport,
}

impl PartEntry {
    pub fn new(name: impl Into<String>, mesh: Mesh, report: ImportReport) -> PartEntry {
        let mesh_hash = mesh.content_hash();
        PartEntry {
            name: name.into(),
            source: None,
            source_hash: None,
            units: "mm".into(),
            mesh: Arc::new(mesh),
            mesh_hash,
            quantity: 1,
            priority: 0,
            rotation_mode: None,
            allowed_rotations: None,
            report,
        }
    }

    /// The rotation indices this part may use under the global mode.
    pub fn rotations(&self, global: RotationMode) -> Vec<u16> {
        let base = rotations_for(self.rotation_mode.unwrap_or(global));
        match &self.allowed_rotations {
            Some(list) => {
                let v: Vec<u16> = base.iter().copied().filter(|r| list.contains(r)).collect();
                if v.is_empty() {
                    vec![0]
                } else {
                    v
                }
            }
            None => base,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Job {
    pub parts: Vec<PartEntry>,
}

impl Job {
    /// Total number of part instances requested.
    pub fn instance_count(&self) -> usize {
        self.parts.iter().map(|p| p.quantity as usize).sum()
    }

    /// Every (part index, copy index) pair, in parts-list order.
    pub fn instances(&self) -> Vec<(u32, u32)> {
        let mut v = Vec::with_capacity(self.instance_count());
        for (i, p) in self.parts.iter().enumerate() {
            for c in 0..p.quantity {
                v.push((i as u32, c));
            }
        }
        v
    }
}
