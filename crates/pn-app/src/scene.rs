//! Turning a nested layout into what the 3D view draws: the original meshes
//! at their placed transforms. For large jobs the display meshes are
//! simplified; the geometry used for nesting and verification never is.

use pn_engine::NestOutcome;
use pn_model::Job;
use pn_view::{DisplayMesh, Scene, SceneItem};
use std::sync::Arc;

/// Triangles drawn across all instances before display meshes are simplified.
const TRIANGLE_BUDGET: f64 = 3_000_000.0;

pub fn display_mesh(mesh: &pn_model::Mesh) -> DisplayMesh {
    DisplayMesh {
        positions: mesh.vertices.iter().map(|v| [v[0] as f32 / 1e6, v[1] as f32 / 1e6, v[2] as f32 / 1e6]).collect(),
        indices: mesh.triangles.iter().flat_map(|t| [t[0], t[1], t[2]]).collect(),
    }
}

/// Build the scene for an outcome. Returns the scene and whether any
/// display mesh was simplified.
pub fn build(job: &Job, out: &NestOutcome) -> (Scene, bool) {
    let mut count = vec![0u32; job.parts.len()];
    for p in &out.layout.placements {
        count[p.part as usize] += 1;
    }
    let total: f64 = job.parts.iter().zip(&count).map(|(p, c)| p.mesh.triangles.len() as f64 * *c as f64).sum();
    let factor = if total > TRIANGLE_BUDGET { TRIANGLE_BUDGET / total } else { 1.0 };
    let mut simplified = false;
    let meshes: Vec<Arc<DisplayMesh>> = job
        .parts
        .iter()
        .zip(&count)
        .map(|(p, c)| {
            if *c == 0 {
                return Arc::new(DisplayMesh::default());
            }
            let full = display_mesh(&p.mesh);
            let n = p.mesh.triangles.len();
            let target = ((n as f64 * factor) as usize).max(1500);
            if factor < 1.0 && n > target {
                simplified = true;
                Arc::new(pn_view::simplify(&full, target))
            } else {
                Arc::new(full)
            }
        })
        .collect();
    let items = out
        .layout
        .placements
        .iter()
        .enumerate()
        .map(|(i, pl)| {
            let (r, t) = pn_engine::export::placement_transform(job, &out.grid, pl);
            let mut m = [[0f32; 4]; 4];
            for c in 0..3 {
                for row in 0..3 {
                    m[c][row] = r[row][c] as f32;
                }
            }
            m[3] = [t[0] as f32, t[1] as f32, t[2] as f32, 1.0];
            SceneItem { mesh: pl.part as usize, transform: m, color: pn_view::part_color(i), id: i as u32 }
        })
        .collect();
    let bv = out.params.build_volume_mm;
    (Scene { meshes, items, build_volume_mm: [bv[0] as f32, bv[1] as f32, bv[2] as f32] }, simplified)
}
