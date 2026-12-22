//! Choosing the packing grid per job (`SearchTuning::adaptive_grid`).
//!
//! A finer packing grid lowers a build only while the build can still be
//! lowered. No layout that places every part can be lower than the tallest
//! part lying in its flattest allowed orientation: the *height floor*. So
//! the job is first tried on a coarse grid, at a fraction of the cost, and
//! only with layouts that would reach the floor: no part stands taller than
//! the floor, nothing is placed above it, and the attempt ends at the first
//! part that finds no place. If every part fits, no grid can lower the build
//! and that layout is the result. Otherwise the job is packed on the planned
//! grid exactly as it would have been without the attempt.
//!
//! Every decision compares layouts or fixed predictions, never timings, so
//! the choice is as reproducible as the packer itself.

use crate::metrics::layout_metrics;
use crate::pack::{choose_geometry, run_planned, Geometry};
use crate::pipeline::{Control, PackResult, StopReason};
use crate::prep::Prepared;
use pn_model::{Params, UnplacedReason};
use serde::{Deserialize, Serialize};

/// Which packing grid produced a layout, and why. Recorded in the metrics.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GridChoice {
    /// Packing cell size in print voxels.
    pub cell_voxels: i64,
    pub cells: u64,
    /// No layout with every part placed can be lower than this.
    pub height_floor_voxels: i64,
    /// Whether a coarser grid was tried first.
    pub coarse_attempt: bool,
    pub reason: String,
}

/// The height floor as a goal for one packing run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FloorGoal {
    /// In print voxels from the bottom of the build volume.
    pub height: i64,
    /// Look only for layouts that can reach the floor, and give up at the
    /// first part that has no place in one.
    pub or_nothing: bool,
}

/// A hard lower bound on the height of any layout that places every part
/// that fits the volume: the wall margin plus the largest, over all parts,
/// of the smallest height an allowed orientation can have.
pub fn height_floor(prep: &Prepared) -> i64 {
    let tallest = prep.fits.iter().filter_map(|f| f.iter().map(|o| o.1[2] as i64).min()).max().unwrap_or(0);
    prep.params.wall_margin_voxels as i64 + tallest
}

/// Share of the space below the floor that the parts would fill.
fn fill_below_floor(prep: &Prepared, floor: i64) -> f64 {
    let m = prep.params.wall_margin_voxels as i64;
    let mm = |v: i64| prep.grid.vox_to_mm(v);
    let space = mm(prep.grid.dims[0] as i64 - 2 * m) * mm(prep.grid.dims[1] as i64 - 2 * m) * mm(floor - m);
    let solid: f64 = prep.instances.iter().filter(|i| !prep.fits[i.0 as usize].is_empty()).map(|i| prep.volume_mm3[i.0 as usize]).sum();
    if space > 0.0 {
        solid / space
    } else {
        f64::INFINITY
    }
}

/// A job that would have to fill more than this share of the space below its
/// height floor is packed on the planned grid at once. In the benchmark no
/// coarse attempt succeeded above 33%. A wrong guess here costs time only,
/// never height.
const HOPELESS_FILL: f64 = 0.4;

/// The coarse attempt uses at most this fraction of the planned cells.
const LEAST_SAVING: u64 = 4;

pub fn run(prep: &Prepared, ctl: &Control, planned: &Params) -> PackResult {
    let floor = height_floor(prep);
    let cells = |g: &Geometry| (g.g[0] * g.g[1] * g.g[2]) as u64;
    let choice = |g: &Geometry, coarse_attempt: bool, reason: String| {
        Some(GridChoice { cell_voxels: g.k, cells: cells(g), height_floor_voxels: floor, coarse_attempt, reason })
    };
    let fine = choose_geometry(planned);
    let mut params = planned.clone();
    params.tuning.packing_cells_target = params.tuning.probe_cells_target.min(cells(&fine) / LEAST_SAVING).max(1000);
    // The planned grid may have scaled the reach of the distance score to its
    // own cells; the coarse grid is close to the one that setting is made for.
    params.tuning.distance_cap = prep.params.tuning.distance_cap;
    let coarse = choose_geometry(&params);
    let fill = fill_below_floor(prep, floor);
    let skip = if cells(&coarse) > cells(&fine) / LEAST_SAVING {
        Some("planned grid: it is already coarse".to_string())
    } else if fill > HOPELESS_FILL {
        Some(format!("planned grid: at the lowest possible height the parts would fill {:.0}% of the build, more than a coarse grid achieves", fill * 100.0))
    } else {
        None
    };

    let mut attempt = None;
    if skip.is_none() {
        let mut a = run_planned(prep, ctl, &params, Some(FloorGoal { height: floor, or_nothing: true }));
        if a.layout.unplaced.is_empty() && layout_metrics(prep, &a.layout).build_height_voxels <= floor {
            a.grid = choice(&coarse, true, "coarse grid: every part is placed and the build is as low as its tallest part allows, so a finer grid cannot lower it".into());
            return a;
        }
        for u in &mut a.layout.unplaced {
            u.reason = UnplacedReason::NotAttempted;
            u.detail = "the run stopped before it was tried on the planned packing grid".into();
        }
        a.grid = choice(&coarse, true, "coarse grid: the run was cut off before the planned grid placed as many parts".into());
        if ctl.cancelled() {
            return a;
        }
        attempt = Some(a);
    }

    let mut r = run_planned(prep, ctl, planned, Some(FloorGoal { height: floor, or_nothing: false }));
    let coarse_attempt = attempt.is_some();
    if let Some(mut a) = attempt {
        // Both place the same parts in the same order, so if the run was cut
        // off before the planned grid got as far as the attempt did, the
        // attempt is the better layout.
        let cut_off = matches!(r.stop_reason, StopReason::TimeBudget | StopReason::Cancelled);
        if cut_off && a.layout.placements.len() > r.layout.placements.len() {
            a.stop_reason = r.stop_reason;
            return a;
        }
        r.pack_seconds += a.pack_seconds + a.refine_seconds;
    }
    r.grid = choice(&fine, coarse_attempt, skip.unwrap_or_else(|| "planned grid: a coarse grid could not fit every part at the lowest possible height".into()));
    r
}
