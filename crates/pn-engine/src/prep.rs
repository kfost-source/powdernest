//! Shared preparation for every packer: the grid, the instance list and, for
//! each part, the orientations that can fit the build volume at all.

use crate::shapes::{rotated_extent, voxel_dims, ShapeCache};
use pn_model::{BuildGrid, Job, Params, UnplacedPart, UnplacedReason};
use rayon::prelude::*;
use std::sync::Arc;

pub struct Prepared<'a> {
    pub job: &'a Job,
    pub params: Params,
    pub grid: BuildGrid,
    /// Every requested (part, copy).
    pub instances: Vec<(u32, u32)>,
    /// Per part: the allowed rotations whose bounding box fits inside the
    /// wall margin, with their size in print voxels. Empty = cannot fit.
    pub fits: Vec<Vec<(u16, [i32; 3])>>,
    /// Per part: solid volume in mm³.
    pub volume_mm3: Vec<f64>,
    /// Instances rejected before nesting because no orientation fits.
    pub too_large: Vec<UnplacedPart>,
    pub cache: Arc<ShapeCache>,
}

pub fn prepare<'a>(job: &'a Job, params: &Params, cache: Arc<ShapeCache>) -> Prepared<'a> {
    let grid = params.grid();
    let m = params.wall_margin_voxels as i32;
    let usable = [grid.dims[0] - 2 * m, grid.dims[1] - 2 * m, grid.dims[2] - 2 * m];
    let per_part: Vec<(Vec<(u16, [i32; 3])>, [i32; 3])> = job
        .parts
        .par_iter()
        .map(|part| {
            let mut fits = Vec::new();
            let mut smallest = [i32::MAX; 3];
            let mut smallest_key = i64::MAX;
            for rot in part.rotations(params.rotation_mode) {
                let d = voxel_dims(rotated_extent(&part.mesh, rot), grid.voxel_nm);
                let key = d.iter().map(|x| *x as i64).max().unwrap();
                if key < smallest_key {
                    smallest_key = key;
                    smallest = d;
                }
                if (0..3).all(|a| d[a] <= usable[a]) {
                    fits.push((rot, d));
                }
            }
            (fits, smallest)
        })
        .collect();
    let mut too_large = Vec::new();
    for (i, part) in job.parts.iter().enumerate() {
        if per_part[i].0.is_empty() {
            let s = per_part[i].1;
            let detail = format!(
                "{} does not fit the build volume in any allowed orientation: it needs at least {:.2} × {:.2} × {:.2} mm, and the usable volume is {:.2} × {:.2} × {:.2} mm",
                part.name,
                grid.vox_to_mm(s[0] as i64),
                grid.vox_to_mm(s[1] as i64),
                grid.vox_to_mm(s[2] as i64),
                grid.vox_to_mm(usable[0].max(0) as i64),
                grid.vox_to_mm(usable[1].max(0) as i64),
                grid.vox_to_mm(usable[2].max(0) as i64),
            );
            for copy in 0..part.quantity {
                too_large.push(UnplacedPart { part: i as u32, copy, reason: UnplacedReason::TooLarge, detail: detail.clone() });
            }
        }
    }
    Prepared {
        job,
        params: params.clone(),
        grid,
        instances: job.instances(),
        fits: per_part.into_iter().map(|p| p.0).collect(),
        volume_mm3: job.parts.iter().map(|p| p.mesh.volume_mm3()).collect(),
        too_large,
        cache,
    }
}
