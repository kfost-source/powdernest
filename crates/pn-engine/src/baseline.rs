//! The bounding-box baseline packer.
//!
//! A plain first-fit shelf packer on bounding boxes at print-voxel
//! resolution: parts are laid flat, sorted by height, and placed in rows and
//! layers with the larger of the two gaps between boxes. It exists so the
//! benefit of true-shape nesting is a measured number.

use crate::prep::Prepared;
use pn_model::{Layout, Placement, UnplacedPart, UnplacedReason};

pub fn pack(prep: &Prepared) -> Layout {
    let g = prep.params.gap_linear_voxels.max(prep.params.gap_diagonal_voxels) as i64;
    let m = prep.params.wall_margin_voxels as i64;
    let n = [prep.grid.dims[0] as i64, prep.grid.dims[1] as i64, prep.grid.dims[2] as i64];
    let hi = [n[0] - m, n[1] - m, n[2] - m];

    struct Item {
        part: u32,
        copy: u32,
        rot: u16,
        d: [i64; 3],
        priority: i32,
    }
    let mut items: Vec<Item> = Vec::new();
    let mut layout = Layout::default();
    for inst in &prep.instances {
        let fits = &prep.fits[inst.0 as usize];
        if fits.is_empty() {
            continue; // reported by the pre-check
        }
        // Lay the part flat: smallest height, then smallest depth.
        let (rot, d) = fits.iter().map(|f| (f.0, f.1)).min_by_key(|(r, d)| (d[2], d[1], d[0], *r)).unwrap();
        items.push(Item { part: inst.0, copy: inst.1, rot, d: [d[0] as i64, d[1] as i64, d[2] as i64], priority: prep.job.parts[inst.0 as usize].priority });
    }
    items.sort_by(|a, b| {
        b.priority
            .cmp(&a.priority)
            .then(b.d[2].cmp(&a.d[2]))
            .then((b.d[0] * b.d[1]).cmp(&(a.d[0] * a.d[1])))
            .then(a.part.cmp(&b.part))
            .then(a.copy.cmp(&b.copy))
    });
    let (mut x, mut y, mut z) = (m, m, m);
    let (mut row_depth, mut layer_height) = (0i64, 0i64);
    for it in &items {
        let mut placed = false;
        // at most: same row, a new row, a new layer
        for _ in 0..3 {
            if x + it.d[0] > hi[0] {
                x = m;
                y += row_depth + g;
                row_depth = 0;
                continue;
            }
            if y + it.d[1] > hi[1] {
                x = m;
                y = m;
                row_depth = 0;
                z += layer_height + g;
                layer_height = 0;
                continue;
            }
            if z + it.d[2] > hi[2] {
                break;
            }
            layout.placements.push(Placement { part: it.part, copy: it.copy, rotation: it.rot, translation: [x as i32, y as i32, z as i32] });
            x += it.d[0] + g;
            row_depth = row_depth.max(it.d[1]);
            layer_height = layer_height.max(it.d[2]);
            placed = true;
            break;
        }
        if !placed {
            layout.unplaced.push(UnplacedPart {
                part: it.part,
                copy: it.copy,
                reason: UnplacedReason::NoSpace,
                detail: "no room left for its bounding box".into(),
            });
        }
    }
    layout
}
