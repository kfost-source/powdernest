//! Print-resolution refinement (placeholder until milestone 4: placements
//! pass through unchanged).

use crate::pack::Geometry;
use crate::pipeline::Control;
use crate::prep::Prepared;
use pn_model::Placement;

pub fn run(_prep: &Prepared, _geo: &Geometry, placements: Vec<Placement>, _ctl: &Control) -> Vec<Placement> {
    placements
}
