//! Run metrics, defined exactly as in the brief.

use crate::grid_choice::GridChoice;
use crate::prep::Prepared;
use crate::shapes::{rotated_extent, voxel_dims};
use pn_model::Layout;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StageSeconds {
    pub prepare: f64,
    pub pack: f64,
    pub refine: f64,
    pub verify: f64,
    pub total: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EnergyMetrics {
    /// "measured" (CPU package counter, plus GPU power when available) or
    /// "cpu_time_proxy" when no energy counter could be read.
    pub source: String,
    pub cpu_package_j: Option<f64>,
    pub gpu_j: Option<f64>,
    pub total_j: Option<f64>,
    pub cpu_method: String,
    pub gpu_method: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Metrics {
    pub parts_requested: usize,
    pub parts_placed: usize,
    /// Top of the highest part above the floor of the build volume.
    pub build_height_voxels: i64,
    pub build_height_mm: f64,
    /// Solid volume of the placed parts (enclosed voids count as solid).
    pub placed_volume_mm3: f64,
    pub requested_volume_mm3: f64,
    /// placed volume / (X extent × Y extent × build height)
    pub packing_density: f64,
    /// placed volume / full build volume
    pub volume_utilization: f64,
    /// Volume-weighted mean height of the part centres (third objective).
    pub mean_part_height_mm: f64,
    pub gap_linear_requested: u32,
    pub gap_diagonal_requested: u32,
    /// Smallest achieved gaps in voxels; `None` = larger than the requested
    /// gap plus `gap_search_extra`.
    pub min_gap_linear: Option<u32>,
    pub min_gap_diagonal: Option<u32>,
    pub gap_search_extra: u32,
    pub seconds: StageSeconds,
    /// Process CPU time over the run, summed across cores.
    pub cpu_time_s: f64,
    pub peak_memory_bytes: u64,
    pub energy: Option<EnergyMetrics>,
    pub threads: usize,
    pub search_rounds: u32,
    pub stop_reason: String,
    /// The packing grid and why it was chosen (`adaptive_grid` only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub packing_grid: Option<GridChoice>,
}

/// Geometry metrics of a layout (timings and energy are filled in by the
/// pipeline).
pub fn layout_metrics(prep: &Prepared, layout: &Layout) -> Metrics {
    let mut m = Metrics {
        parts_requested: prep.instances.len(),
        parts_placed: layout.placements.len(),
        gap_linear_requested: prep.params.gap_linear_voxels,
        gap_diagonal_requested: prep.params.gap_diagonal_voxels,
        ..Default::default()
    };
    m.requested_volume_mm3 = prep.instances.iter().map(|i| prep.volume_mm3[i.0 as usize]).sum();
    let mut weighted = 0.0;
    for p in &layout.placements {
        let part = &prep.job.parts[p.part as usize];
        let d = match prep.fits[p.part as usize].iter().find(|f| f.0 == p.rotation) {
            Some(f) => f.1,
            None => voxel_dims(rotated_extent(&part.mesh, p.rotation), prep.grid.voxel_nm),
        };
        let top = p.translation[2] as i64 + d[2] as i64;
        m.build_height_voxels = m.build_height_voxels.max(top);
        let vol = prep.volume_mm3[p.part as usize];
        m.placed_volume_mm3 += vol;
        weighted += vol * prep.grid.vox_to_mm(2 * p.translation[2] as i64 + d[2] as i64) / 2.0;
    }
    m.build_height_mm = prep.grid.vox_to_mm(m.build_height_voxels);
    let bv = prep.params.build_volume_mm;
    if m.build_height_mm > 0.0 {
        m.packing_density = m.placed_volume_mm3 / (bv[0] * bv[1] * m.build_height_mm);
    }
    m.volume_utilization = m.placed_volume_mm3 / (bv[0] * bv[1] * bv[2]);
    if m.placed_volume_mm3 > 0.0 {
        m.mean_part_height_mm = weighted / m.placed_volume_mm3;
    }
    m
}
