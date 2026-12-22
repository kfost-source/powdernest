//! Removability: sequential disassembly by straight moves.
//!
//! A layout is certified if the parts can be taken out one at a time, with
//! only the parts still present as obstacles. The first choice is a single
//! straight move along +X, -X, +Y, -Y, +Z or -Z to outside the build. Only
//! when no part left in the build has one, `path.rs` looks for a part that
//! can leave in several straight moves. A part moving
//! along +Z is blocked by part B exactly when some voxel column holds a voxel
//! of the part below a voxel of B. If such an order exists no two parts are
//! linked, because each leaves along a collision-free rigid motion.
//!
//! The test is conservative: arrangements that only come apart by rotating a
//! part or by moving several parts together are rejected, and so are paths
//! narrower than `path.rs` can resolve. It never accepts a linked
//! arrangement.
//!
//! The blocking relation is decided exactly at print resolution, but coarse
//! cells (64 and 8 voxels) are consulted first so that print-resolution
//! voxels are generated only where two parts interleave.

use crate::path::{Finder, Path};
use crate::Inst;
use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// The six removal directions as (axis, positive), in the order they are
/// tried. Up comes first: it is how a powder cake is normally unpacked.
pub const DIRS: [(usize, bool); 6] = [(2, true), (0, true), (0, false), (1, true), (1, false), (2, false)];

pub fn dir_name(d: usize) -> &'static str {
    ["+Z", "+X", "-X", "+Y", "-Y", "-Z"][d]
}

const LEVELS: [i64; 3] = [64, 8, 1];

/// Exact: is there a voxel of `a` and a voxel of `b` on a common line along
/// `axis` with the voxel of `a` strictly below the voxel of `b`?
pub fn below(a: &Inst, b: &Inst, axis: usize) -> bool {
    let (alo, ahi) = (a.lo(), a.hi());
    let (blo, bhi) = (b.lo(), b.hi());
    let mut lo = [0i64; 3];
    let mut hi = [0i64; 3];
    for k in 0..3 {
        if k == axis {
            continue;
        }
        lo[k] = alo[k].max(blo[k]);
        hi[k] = ahi[k].min(bhi[k]);
        if hi[k] <= lo[k] {
            return false;
        }
    }
    if bhi[axis] - 1 <= alo[axis] {
        return false; // nothing of b is above the lowest voxel of a
    }
    lo[axis] = alo[axis];
    hi[axis] = bhi[axis];
    let (u, w) = ((axis + 1) % 3, (axis + 2) % 3);
    let span = (hi[u] - lo[u]).min(hi[w] - lo[w]);
    let start = LEVELS.iter().position(|m| span >= 2 * m).unwrap_or(LEVELS.len() - 1);
    below_region(a, b, axis, lo, hi, start)
}

fn below_region(a: &Inst, b: &Inst, axis: usize, lo: [i64; 3], hi: [i64; 3], li: usize) -> bool {
    let m = LEVELS[li];
    let (u, w) = ((axis + 1) % 3, (axis + 2) % 3);
    if m == 1 {
        const TILE: i64 = 128;
        let mut tu = lo[u];
        while tu < hi[u] {
            let mut tw = lo[w];
            while tw < hi[w] {
                let mut l = lo;
                let mut h = hi;
                l[u] = tu;
                h[u] = (tu + TILE).min(hi[u]);
                l[w] = tw;
                h[w] = (tw + TILE).min(hi[w]);
                let dims = [(h[0] - l[0]) as usize, (h[1] - l[1]) as usize, (h[2] - l[2]) as usize];
                let av = a.cells(1, [l[0] - a.t[0], l[1] - a.t[1], l[2] - a.t[2]], dims);
                if av.any() {
                    let bv = b.cells(1, [l[0] - b.t[0], l[1] - b.t[1], l[2] - b.t[2]], dims);
                    if bv.any() && av.intersects(&bv.shadow(axis, true, true)) {
                        return true;
                    }
                }
                tw += TILE;
            }
            tu += TILE;
        }
        return false;
    }
    // Conservative pass on cells of m voxels in a's lattice.
    let mut c_lo = [0i64; 3];
    let mut dims = [0usize; 3];
    for k in 0..3 {
        c_lo[k] = (lo[k] - a.t[k]).div_euclid(m);
        let c_hi = -((-(hi[k] - a.t[k])).div_euclid(m));
        dims[k] = (c_hi - c_lo[k]).max(0) as usize;
    }
    if dims.iter().any(|d| *d == 0) {
        return false;
    }
    let am = a.cells(m, c_lo, dims);
    if !am.any() {
        return false;
    }
    let bm = b.resampled(m, a.t, c_lo, dims);
    if !bm.any() {
        return false;
    }
    let mut amb = bm.shadow(axis, true, false);
    amb.and_assign(&am);
    if !amb.any() {
        return false;
    }
    // Refine only the 8x8-cell tiles that hold an ambiguous cell.
    let mut tiles: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    amb.for_each_set(|x, y, z| {
        let p = [x, y, z];
        let e = tiles.entry((p[u] / 8, p[w] / 8)).or_insert(usize::MAX);
        *e = (*e).min(p[axis]);
    });
    for ((tu, tw), min_c) in tiles {
        let mut l = lo;
        let mut h = hi;
        l[u] = lo[u].max(a.t[u] + (c_lo[u] + tu as i64 * 8) * m);
        h[u] = hi[u].min(a.t[u] + (c_lo[u] + tu as i64 * 8 + 8) * m);
        l[w] = lo[w].max(a.t[w] + (c_lo[w] + tw as i64 * 8) * m);
        h[w] = hi[w].min(a.t[w] + (c_lo[w] + tw as i64 * 8 + 8) * m);
        l[axis] = lo[axis].max(a.t[axis] + (c_lo[axis] + min_c as i64) * m);
        if h[u] <= l[u] || h[w] <= l[w] || h[axis] <= l[axis] {
            continue;
        }
        if below_region(a, b, axis, l, h, li + 1) {
            return true;
        }
    }
    false
}

/// One part leaving the build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    /// Instance index.
    pub inst: usize,
    /// Index into `DIRS` of the move that takes it out.
    pub dir: usize,
    /// The moves before that one, if it needs several.
    pub path: Option<Path>,
}

/// Search for a removal order. Returns the steps in order and the instances
/// that could not be removed.
pub fn removal_order(insts: &[Inst], cancel: Option<&AtomicBool>) -> (Vec<Step>, Vec<usize>) {
    let n = insts.len();
    // For each axis, the instances whose perpendicular bounding boxes overlap.
    let mut neigh: Vec<[Vec<u32>; 3]> = (0..n).map(|_| [Vec::new(), Vec::new(), Vec::new()]).collect();
    for i in 0..n {
        let (alo, ahi) = (insts[i].lo(), insts[i].hi());
        for j in i + 1..n {
            let (blo, bhi) = (insts[j].lo(), insts[j].hi());
            let ov = [alo[0] < bhi[0] && blo[0] < ahi[0], alo[1] < bhi[1] && blo[1] < ahi[1], alo[2] < bhi[2] && blo[2] < ahi[2]];
            for axis in 0..3 {
                if ov[(axis + 1) % 3] && ov[(axis + 2) % 3] {
                    neigh[i][axis].push(j as u32);
                    neigh[j][axis].push(i as u32);
                }
            }
        }
    }
    let memo: Mutex<HashMap<(u32, u32, u8), bool>> = Mutex::new(HashMap::new());
    let rel = |x: usize, y: usize, axis: usize| -> bool {
        let key = (x as u32, y as u32, axis as u8);
        if let Some(v) = memo.lock().unwrap().get(&key) {
            return *v;
        }
        let v = below(&insts[x], &insts[y], axis);
        memo.lock().unwrap().insert(key, v);
        v
    };
    let mut present = vec![true; n];
    let mut order: Vec<Step> = Vec::with_capacity(n);
    let mut finder = Finder::default();
    loop {
        if cancel.map(|c| c.load(Ordering::Relaxed)).unwrap_or(false) {
            break;
        }
        let remaining: Vec<usize> = (0..n).filter(|i| present[*i]).collect();
        if remaining.is_empty() {
            break;
        }
        let present_ref = &present;
        let free: Vec<(usize, usize)> = remaining
            .par_iter()
            .filter_map(|&i| {
                DIRS.iter()
                    .position(|&(axis, positive)| {
                        neigh[i][axis].iter().all(|&j| {
                            let j = j as usize;
                            !present_ref[j] || !(if positive { rel(i, j, axis) } else { rel(j, i, axis) })
                        })
                    })
                    .map(|d| (i, d))
            })
            .collect();
        if free.is_empty() {
            // No straight way out for anything that is left. Take out one
            // part by several moves, then try straight lines again.
            let Some((i, path)) = finder.next(insts, &present, cancel) else { break };
            present[i] = false;
            order.push(Step { inst: i, dir: path.exit, path: Some(path) });
            continue;
        }
        // Every part found free is free with all the others still present,
        // so they can leave in any sequence.
        for &(i, d) in &free {
            present[i] = false;
            finder.gone(i);
            order.push(Step { inst: i, dir: d, path: None });
        }
    }
    let stuck: Vec<usize> = (0..n).filter(|i| present[*i]).collect();
    (order, stuck)
}
