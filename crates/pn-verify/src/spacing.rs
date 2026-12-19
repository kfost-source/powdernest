//! The spacing rule at print resolution.
//!
//! The rule is stated here from the brief, independently of the packer's
//! structuring element. For occupied voxels `a` and `b` of two different
//! parts with `d = |a - b|` per axis:
//!   1. `d` is never all zeros;
//!   2. if exactly one component is non-zero it must exceed `gap_linear`;
//!   3. if two or three are non-zero the largest must exceed `gap_diagonal`.

use crate::bitvol::BitVol;
use crate::Inst;

/// The rule, literally. `true` means the offset between two voxels of
/// different parts is not allowed.
pub fn forbidden(d: [i64; 3], gap_linear: i64, gap_diagonal: i64) -> bool {
    let a = [d[0].abs(), d[1].abs(), d[2].abs()];
    let nonzero = a.iter().filter(|c| **c != 0).count();
    let max = a[0].max(a[1]).max(a[2]);
    match nonzero {
        0 => true,
        1 => max <= gap_linear,
        _ => max <= gap_diagonal,
    }
}

/// A set of offsets to test for: overlap, on-axis offsets up to `lin`, and
/// diagonal offsets with largest component up to `diag`. A radius of 0
/// switches that part off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Element {
    pub overlap: bool,
    pub lin: i64,
    pub diag: i64,
}

impl Element {
    /// The full rule for the given gaps.
    pub fn rule(gap_linear: i64, gap_diagonal: i64) -> Element {
        Element { overlap: true, lin: gap_linear, diag: gap_diagonal }
    }
    pub fn reach(&self) -> i64 {
        self.lin.max(self.diag).max(0)
    }
    /// Whether an offset belongs to the element (used by tests as the
    /// reference for `dilate_element`).
    pub fn contains(&self, d: [i64; 3]) -> bool {
        let a = [d[0].abs(), d[1].abs(), d[2].abs()];
        let nonzero = a.iter().filter(|c| **c != 0).count();
        let max = a[0].max(a[1]).max(a[2]);
        match nonzero {
            0 => self.overlap,
            1 => max <= self.lin,
            _ => max <= self.diag,
        }
    }
}

/// All cells reachable from a set cell by an offset in the element.
pub fn dilate_element(a: &BitVol, e: Element) -> BitVol {
    let mut acc = if e.overlap { a.clone() } else { BitVol::new(a.nx, a.ny, a.nz) };
    if e.lin > 0 {
        for axis in 0..3 {
            acc.or_assign(&a.dilate(axis, e.lin as usize, true));
        }
    }
    if e.diag > 0 {
        // two or three non-zero components: for each pair of axes, both
        // non-zero, the third anything.
        let r = e.diag as usize;
        for (u, w, t) in [(0usize, 1usize, 2usize), (0, 2, 1), (1, 2, 0)] {
            let d = a.dilate(u, r, true).dilate(w, r, true).dilate(t, r, false);
            acc.or_assign(&d);
        }
    }
    acc
}

fn boxes_near(alo: [i64; 3], ahi: [i64; 3], blo: [i64; 3], bhi: [i64; 3], r: i64) -> bool {
    (0..3).all(|k| alo[k] - r < bhi[k] && blo[k] < ahi[k] + r)
}

/// Pairs of instances whose voxel bounding boxes come within `reach` of
/// each other.
pub fn candidate_pairs(insts: &[Inst], reach: i64) -> Vec<(usize, usize)> {
    let mut order: Vec<usize> = (0..insts.len()).collect();
    order.sort_by_key(|&i| (insts[i].t[0], i));
    let mut out = Vec::new();
    for (oi, &i) in order.iter().enumerate() {
        let (alo, ahi) = (insts[i].lo(), insts[i].hi());
        for &j in &order[oi + 1..] {
            let (blo, bhi) = (insts[j].lo(), insts[j].hi());
            if blo[0] >= ahi[0] + reach {
                break;
            }
            if boxes_near(alo, ahi, blo, bhi, reach) {
                out.push((i.min(j), i.max(j)));
            }
        }
    }
    out.sort_unstable();
    out
}

/// Exact test: is there a voxel of `a` and a voxel of `b` whose offset is in
/// the element?
pub fn pair_hits(a: &Inst, b: &Inst, e: Element) -> bool {
    let r = e.reach();
    let (alo, ahi) = (a.lo(), a.hi());
    let (blo, bhi) = (b.lo(), b.hi());
    if !boxes_near(alo, ahi, blo, bhi, r) {
        return false;
    }
    // The part of A that can matter, in A's own voxel frame.
    let mut la = [0i64; 3];
    let mut ha = [0i64; 3];
    for k in 0..3 {
        la[k] = alo[k].max(blo[k] - r) - a.t[k];
        ha[k] = ahi[k].min(bhi[k] + r) - a.t[k];
        if ha[k] <= la[k] {
            return false;
        }
    }
    // Brick-level cull on 64-voxel cells in A's lattice.
    let m = 64i64;
    let rc = if r == 0 { 0 } else { (r - 1) / m + 1 };
    let mut c_lo = [0i64; 3];
    let mut dims = [0usize; 3];
    for k in 0..3 {
        c_lo[k] = la[k].div_euclid(m);
        let c_hi = -((-ha[k]).div_euclid(m));
        dims[k] = (c_hi - c_lo[k]) as usize;
    }
    let a64 = a.cells(m, c_lo, dims);
    if !a64.any() {
        return false;
    }
    let pad = rc as usize;
    let pdims = [dims[0] + 2 * pad, dims[1] + 2 * pad, dims[2] + 2 * pad];
    let porigin = [c_lo[0] - rc, c_lo[1] - rc, c_lo[2] - rc];
    let b64 = b.resampled(m, a.t, porigin, pdims);
    if !b64.any() {
        return false;
    }
    let mut near_b = b64;
    for axis in 0..3 {
        near_b = near_b.dilate(axis, pad, false);
    }
    let mut cand: Vec<[i64; 3]> = Vec::new();
    a64.for_each_set(|x, y, z| {
        if near_b.get(x + pad, y + pad, z + pad) {
            cand.push([c_lo[0] + x as i64, c_lo[1] + y as i64, c_lo[2] + z as i64]);
        }
    });
    let ru = r as usize;
    for c in cand {
        // A's voxels in this brick, cropped to their bounding box.
        let org = [c[0] * m, c[1] * m, c[2] * m];
        let a1 = a.cells(1, org, [64, 64, 64]);
        let Some((lo, hi)) = a1.bbox() else { continue };
        let n = [hi[0] - lo[0] + 1 + 2 * ru, hi[1] - lo[1] + 1 + 2 * ru, hi[2] - lo[2] + 1 + 2 * ru];
        // window origin in world voxels
        let w0 = [
            a.t[0] + org[0] + lo[0] as i64 - r,
            a.t[1] + org[1] + lo[1] as i64 - r,
            a.t[2] + org[2] + lo[2] as i64 - r,
        ];
        let vb = b.cells(1, [w0[0] - b.t[0], w0[1] - b.t[1], w0[2] - b.t[2]], n);
        if !vb.any() {
            continue;
        }
        let mut va = BitVol::new(n[0], n[1], n[2]);
        let width = hi[0] - lo[0] + 1;
        let mask = if width == 64 { u64::MAX } else { (1u64 << width) - 1 };
        for z in lo[2]..=hi[2] {
            for y in lo[1]..=hi[1] {
                let w = (a1.d[a1.row_index(y, z)] >> lo[0]) & mask;
                va.or_word(y - lo[1] + ru, z - lo[2] + ru, ru as i64, w);
            }
        }
        if dilate_element(&va, e).intersects(&vb) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_rule() {
        // overlap
        assert!(forbidden([0, 0, 0], 0, 0));
        // on-axis: 20 empty voxels between means an offset of 21
        assert!(forbidden([20, 0, 0], 20, 5));
        assert!(!forbidden([21, 0, 0], 20, 5));
        assert!(!forbidden([0, -21, 0], 20, 50));
        // diagonal: largest component governs
        assert!(forbidden([5, 1, 0], 0, 5));
        assert!(!forbidden([6, 1, 0], 0, 5));
        assert!(forbidden([3, -5, 5], 0, 5));
        assert!(!forbidden([1, 1, 6], 0, 5));
        // with zero gaps, touching is allowed
        assert!(!forbidden([1, 0, 0], 0, 0));
        assert!(!forbidden([1, 1, 1], 0, 0));
    }

    #[test]
    fn dilation_matches_the_literal_rule() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for &(gl, gd) in &[(0i64, 0i64), (1, 1), (3, 2), (2, 4), (4, 0), (0, 3), (5, 5)] {
            let n = 15usize;
            let mut a = BitVol::new(n, n, n);
            for _ in 0..3 {
                a.set((next() % n as u64) as usize, (next() % n as u64) as usize, (next() % n as u64) as usize);
            }
            let e = Element::rule(gl, gd);
            let d = dilate_element(&a, e);
            for z in 0..n {
                for y in 0..n {
                    for x in 0..n {
                        let mut want = false;
                        a.for_each_set(|ax, ay, az| {
                            let off = [x as i64 - ax as i64, y as i64 - ay as i64, z as i64 - az as i64];
                            if forbidden(off, gl, gd) {
                                want = true;
                            }
                        });
                        assert_eq!(d.get(x, y, z), want, "gaps {gl},{gd} at {x},{y},{z}");
                    }
                }
            }
        }
    }
}
