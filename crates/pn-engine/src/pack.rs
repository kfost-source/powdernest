//! The true-shape packer (placeholder until milestone 3: it currently
//! delegates to the bounding-box baseline so the pipeline works end to end).

use crate::pipeline::{Control, PackResult, StopReason};
use crate::prep::Prepared;
use pn_model::Params;
use std::time::Instant;

pub fn estimate_grid_bytes(_params: &Params) -> u64 {
    0
}

pub fn run(prep: &Prepared, _ctl: &Control) -> PackResult {
    let t = Instant::now();
    let layout = crate::baseline::pack(prep);
    PackResult { layout, rounds: 1, stop_reason: StopReason::SinglePass, pack_seconds: t.elapsed().as_secs_f64(), refine_seconds: 0.0 }
}
