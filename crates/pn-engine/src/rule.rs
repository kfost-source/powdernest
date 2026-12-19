//! The spacing rule as a replaceable component.
//!
//! The packer never looks at gap parameters directly. It asks a
//! `SpacingRule` which voxel offsets between two parts are forbidden, and
//! derives everything else (the keep-out element at any packing-cell size)
//! from that. Refining the rule means implementing this trait; the packer
//! does not change. (The verifier states the rule independently.)

/// A rule on the offset `d = a - b` between an occupied voxel `a` of one part
/// and an occupied voxel `b` of another.
pub trait SpacingRule: Send + Sync {
    /// Is this offset forbidden? Must be symmetric in the sign of each
    /// component and must forbid the zero offset.
    fn forbidden(&self, d: [i64; 3]) -> bool;

    /// Largest absolute component of any forbidden offset.
    fn reach(&self) -> i64;

    /// Does any forbidden offset lie in the inclusive box `lo..=hi`?
    /// The default tries every offset; rules should override it with a
    /// closed form, because packing cells can be hundreds of voxels wide.
    fn any_forbidden_in_box(&self, lo: [i64; 3], hi: [i64; 3]) -> bool {
        let r = self.reach();
        let c = |a: i64, b: i64| (a.max(-r), b.min(r));
        let (x0, x1) = c(lo[0], hi[0]);
        let (y0, y1) = c(lo[1], hi[1]);
        let (z0, z1) = c(lo[2], hi[2]);
        for z in z0..=z1 {
            for y in y0..=y1 {
                for x in x0..=x1 {
                    if self.forbidden([x, y, z]) {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// The keep-out element for packing cells of `k` voxels: every cell
    /// offset `Δ` such that two voxels lying in cells `Δ` apart could be at a
    /// forbidden offset. Two voxels in cells Δ apart differ by
    /// `k·Δ + (r - s)` with `0 <= r, s < k`, so Δ is forbidden exactly when a
    /// forbidden offset lies in `k·Δ - (k-1) ..= k·Δ + (k-1)` on every axis.
    /// A layout that keeps cell sets apart by this element therefore
    /// satisfies the rule at print resolution, for any rule.
    fn coarse_element(&self, k: i64) -> CoarseElement {
        let rc = if self.reach() <= 0 { 0 } else { (self.reach() - 1) / k + 1 };
        let mut offsets = Vec::new();
        for dz in -rc..=rc {
            for dy in -rc..=rc {
                for dx in -rc..=rc {
                    let lo = [k * dx - (k - 1), k * dy - (k - 1), k * dz - (k - 1)];
                    let hi = [k * dx + (k - 1), k * dy + (k - 1), k * dz + (k - 1)];
                    if self.any_forbidden_in_box(lo, hi) {
                        offsets.push([dx as i16, dy as i16, dz as i16]);
                    }
                }
            }
        }
        CoarseElement::Offsets(offsets)
    }
}

/// A keep-out element on the packing grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CoarseElement {
    /// A cube of radius `cube` joined with an axis cross of radius `cross`.
    CubeCross { cube: i64, cross: i64 },
    /// An explicit list of cell offsets (always includes the zero offset).
    Offsets(Vec<[i16; 3]>),
}

impl CoarseElement {
    pub fn reach(&self) -> i64 {
        match self {
            CoarseElement::CubeCross { cube, cross } => (*cube).max(*cross),
            CoarseElement::Offsets(v) => v.iter().map(|o| o[0].abs().max(o[1].abs()).max(o[2].abs()) as i64).max().unwrap_or(0),
        }
    }

    pub fn contains(&self, d: [i64; 3]) -> bool {
        match self {
            CoarseElement::CubeCross { cube, cross } => {
                let a = [d[0].abs(), d[1].abs(), d[2].abs()];
                let max = a[0].max(a[1]).max(a[2]);
                let nonzero = a.iter().filter(|c| **c != 0).count();
                max <= *cube || (nonzero <= 1 && max <= *cross)
            }
            CoarseElement::Offsets(v) => v.iter().any(|o| o[0] as i64 == d[0] && o[1] as i64 == d[1] && o[2] as i64 == d[2]),
        }
    }

    /// Every offset in the element.
    pub fn offsets(&self) -> Vec<[i16; 3]> {
        match self {
            CoarseElement::Offsets(v) => v.clone(),
            CoarseElement::CubeCross { .. } => {
                let r = self.reach();
                let mut v = Vec::new();
                for z in -r..=r {
                    for y in -r..=r {
                        for x in -r..=r {
                            if self.contains([x, y, z]) {
                                v.push([x as i16, y as i16, z as i16]);
                            }
                        }
                    }
                }
                v
            }
        }
    }
}

/// The rule from the brief: no overlap; on-axis offsets must exceed
/// `gap_linear`; diagonal offsets must have a largest component exceeding
/// `gap_diagonal`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinearDiagonalRule {
    pub gap_linear: i64,
    pub gap_diagonal: i64,
}

impl SpacingRule for LinearDiagonalRule {
    fn forbidden(&self, d: [i64; 3]) -> bool {
        let a = [d[0].abs(), d[1].abs(), d[2].abs()];
        let max = a[0].max(a[1]).max(a[2]);
        match a.iter().filter(|c| **c != 0).count() {
            0 => true,
            1 => max <= self.gap_linear,
            _ => max <= self.gap_diagonal,
        }
    }

    fn reach(&self) -> i64 {
        self.gap_linear.max(self.gap_diagonal)
    }

    fn any_forbidden_in_box(&self, lo: [i64; 3], hi: [i64; 3]) -> bool {
        if (0..3).any(|a| lo[a] > hi[a]) {
            return false;
        }
        let has_zero = |a: usize| lo[a] <= 0 && hi[a] >= 0;
        // rule 1
        if has_zero(0) && has_zero(1) && has_zero(2) {
            return true;
        }
        // rule 2: exactly one non-zero component, at most gap_linear
        let g = self.gap_linear;
        for a in 0..3 {
            let (b, c) = ((a + 1) % 3, (a + 2) % 3);
            if has_zero(b) && has_zero(c) && g >= 1 && ((lo[a] <= g && hi[a] >= 1) || (lo[a] <= -1 && hi[a] >= -g)) {
                return true;
            }
        }
        // rule 3: two or three non-zero components, all at most gap_diagonal
        let g = self.gap_diagonal;
        if g >= 1 {
            let mut nonzero_axes = 0;
            for a in 0..3 {
                let (l, h) = (lo[a].max(-g), hi[a].min(g));
                if l > h {
                    return false;
                }
                if !(l == 0 && h == 0) {
                    nonzero_axes += 1;
                }
            }
            if nonzero_axes >= 2 {
                return true;
            }
        }
        false
    }

    fn coarse_element(&self, k: i64) -> CoarseElement {
        let up = |g: i64| if g <= 0 { 0 } else { (g - 1) / k + 1 };
        if k == 1 {
            // At print resolution the exact set is not a cube-and-cross when
            // gap_diagonal > gap_linear (on-axis offsets between the two
            // gaps are allowed). The cube is then a slight superset, which
            // is conservative.
            return CoarseElement::CubeCross { cube: self.gap_diagonal, cross: self.gap_linear.max(self.gap_diagonal) };
        }
        CoarseElement::CubeCross { cube: up(self.gap_diagonal), cross: up(self.gap_linear.max(self.gap_diagonal)) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same rule without the closed forms, to exercise the generic
    /// derivation.
    struct Plain(LinearDiagonalRule);
    impl SpacingRule for Plain {
        fn forbidden(&self, d: [i64; 3]) -> bool {
            self.0.forbidden(d)
        }
        fn reach(&self) -> i64 {
            self.0.reach()
        }
    }

    #[test]
    fn closed_form_box_test_matches_brute_force() {
        let mut s = 0x1357_9bdf_2468_ace1u64;
        let mut r = |m: i64| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s % (2 * m as u64 + 1)) as i64 - m
        };
        for &(gl, gd) in &[(0i64, 0i64), (3, 3), (5, 2), (2, 5), (0, 4), (4, 0), (1, 1)] {
            let rule = LinearDiagonalRule { gap_linear: gl, gap_diagonal: gd };
            for _ in 0..3000 {
                let a = [r(8), r(8), r(8)];
                let b = [a[0] + r(3).abs(), a[1] + r(3).abs(), a[2] + r(3).abs()];
                assert_eq!(rule.any_forbidden_in_box(a, b), Plain(rule).any_forbidden_in_box(a, b), "gaps {gl},{gd} box {a:?}..{b:?}");
            }
        }
    }

    #[test]
    fn coarse_element_is_conservative_and_matches_the_generic_derivation() {
        for &(gl, gd) in &[(20i64, 20i64), (7, 3), (3, 7), (0, 0), (1, 0), (0, 1), (20, 5)] {
            let rule = LinearDiagonalRule { gap_linear: gl, gap_diagonal: gd };
            for &k in &[1i64, 2, 3, 7, 10, 40] {
                let fast = rule.coarse_element(k);
                let generic = Plain(rule).coarse_element(k);
                let r = fast.reach().max(generic.reach()) + 1;
                for z in -r..=r {
                    for y in -r..=r {
                        for x in -r..=r {
                            let d = [x, y, z];
                            // conservative: everything the definition forbids is in the element
                            if generic.contains(d) {
                                assert!(fast.contains(d), "gaps {gl},{gd} k {k}: {d:?} missing");
                            }
                            // and it is exact except at k = 1 with gd > gl
                            if !(k == 1 && gd > gl) {
                                assert_eq!(fast.contains(d), generic.contains(d), "gaps {gl},{gd} k {k}: {d:?}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn default_gaps_at_the_reference_cell_size() {
        // 20-voxel gaps on 40-voxel cells: one cell of keep-out all round.
        let e = LinearDiagonalRule { gap_linear: 20, gap_diagonal: 20 }.coarse_element(40);
        assert_eq!(e, CoarseElement::CubeCross { cube: 1, cross: 1 });
        assert_eq!(e.offsets().len(), 27);
        // zero gaps: only overlap is forbidden
        let e = LinearDiagonalRule { gap_linear: 0, gap_diagonal: 0 }.coarse_element(40);
        assert_eq!(e.offsets(), vec![[0, 0, 0]]);
    }
}
