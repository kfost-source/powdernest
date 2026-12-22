//! Multi-step exits for the packer (`multi_step_removal`).
//!
//! The packer normally places a part only where it can leave in one straight
//! line. With this switch a position is also accepted when the part can
//! first be moved, by a few straight moves inside the build, to a place from
//! which it leaves in a straight line: a short part slid under a lip, a pin
//! in a dog-leg channel.
//!
//! Validity. Masks are conservative (every packing cell the solid touches)
//! and the part moves one whole cell at a time along an axis, so while it
//! moves it stays inside the union of its masks before and after the step.
//! If neither mask meets an occupied cell the move is collision-free. The
//! path is checked against every part already placed, so taking the parts
//! out in reverse placement order still works: whatever was placed later has
//! already gone. Removing or re-inserting other parts during the search only
//! ever removes obstacles from a recorded path or appends parts behind it.
//!
//! Search. Breadth first by number of moves (not by distance), so the path
//! found has the fewest straight moves possible; both the number of moves
//! and the number of positions visited are capped by constants.
//!
//! Refinement afterwards slides parts toward the floor. Parts with a
//! multi-step exit stay where they are, and `drop_limits` works out, for every
//! part placed before one, how far it may sink without entering the path.

use super::{CPart, Placed, State};
use crate::bits::Bits3;
use std::collections::{HashMap, HashSet};

/// `Placed::esc` of a part that needs several moves. The straight
/// directions are 0 to 5.
pub const MULTI: u8 = 6;

/// (axis, sign) in the order of the escape directions: +Z +X -X +Y -Y -Z.
const DIRS: [(usize, i32); 6] = [(2, 1), (0, 1), (0, -1), (1, 1), (1, -1), (2, -1)];

/// Positions one search may visit.
const MAX_POSITIONS: usize = 4096;
/// Searches per placement.
pub(super) const MAX_SEARCHES: usize = 32;

/// A multi-step exit on the packing grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Way {
    /// Where the part stands, then every position at which it changes
    /// direction. Consecutive points differ along one axis only.
    pub points: Vec<[u16; 3]>,
    /// Straight direction in which it leaves from the last point.
    pub exit: u8,
}

/// Per direction, the cells of a mask with no cell of the mask next to them
/// on that side: the only cells that can newly touch something when the part
/// moves one cell in that direction.
pub(super) fn leading_cells(mask: &Bits3) -> [Vec<[u16; 3]>; 6] {
    let mut out: [Vec<[u16; 3]>; 6] = Default::default();
    mask.for_each(|x, y, z| {
        let p = [x, y, z];
        for (d, &(axis, sign)) in DIRS.iter().enumerate() {
            let c = p[axis] as i32 + sign;
            let mut n = p;
            n[axis] = c.max(0) as usize;
            if c < 0 || c as usize >= mask.dims[axis] || !mask.get(n[0], n[1], n[2]) {
                out[d].push([x as u16, y as u16, z as u16]);
            }
        }
    });
    out
}

/// The position one cell from `p` in direction `d`, if the part stays inside
/// the grid and enters no occupied cell.
fn step(st: &State, cp: &CPart, p: [u16; 3], d: usize) -> Option<[u16; 3]> {
    let (axis, sign) = DIRS[d];
    let c = p[axis] as i32 + sign;
    if c < 0 || c as usize + cp.dims[axis] > st.g[axis] {
        return None;
    }
    let mut n = p;
    n[axis] = c as u16;
    let base = st.idx(n[0] as usize, n[1] as usize, n[2] as usize);
    let (sy, sz) = (st.g[0], st.g[0] * st.g[1]);
    let hit = cp.leading()[d].iter().any(|l| st.occ[base + l[2] as usize * sz + l[1] as usize * sy + l[0] as usize] != 0);
    (!hit).then_some(n)
}

/// Find a way out for a part at the free position `q`, which has no straight
/// exit, in at most `max_moves` straight moves including the last one.
/// Positions visited by a search that fails go into `dead`, so that nearby
/// starting points are not searched again during the same placement.
pub(super) fn search(st: &State, cp: &CPart, q: [u16; 3], max_moves: u32, dead: &mut HashSet<[u16; 3]>) -> Option<Way> {
    // (position, index of the position this move started from)
    let mut nodes: Vec<([u16; 3], u32)> = vec![(q, 0)];
    let mut depth: HashMap<[u16; 3], u32> = HashMap::from([(q, 0)]);
    let mut layer = 0..1;
    'search: for moves in 1..max_moves {
        for i in layer.clone() {
            for d in 0..6 {
                let mut p = nodes[i].0;
                while let Some(n) = step(st, cp, p, d) {
                    p = n;
                    match depth.get(&p) {
                        // A position reached in fewer moves makes this same
                        // slide itself, at no more moves than here.
                        Some(&k) if k < moves => break,
                        Some(_) => continue,
                        None => {}
                    }
                    depth.insert(p, moves);
                    nodes.push((p, i as u32));
                    if let Some(exit) = st.escape(cp, p) {
                        let mut points = vec![p];
                        let mut at = i;
                        loop {
                            points.push(nodes[at].0);
                            if at == 0 {
                                break;
                            }
                            at = nodes[at].1 as usize;
                        }
                        points.reverse();
                        return Some(Way { points, exit });
                    }
                    if nodes.len() >= MAX_POSITIONS {
                        break 'search;
                    }
                }
            }
        }
        layer = layer.end..nodes.len();
        if layer.is_empty() {
            break;
        }
    }
    dead.extend(nodes.into_iter().map(|n| n.0));
    None
}

/// Mark every cell the part passes through on its way out.
fn mark_way(cp: &CPart, way: &Way, g: [usize; 3], out: &mut Bits3) {
    let at = |out: &mut Bits3, p: [u16; 3], l: &[u16; 3]| out.set((p[0] + l[0]) as usize, (p[1] + l[1]) as usize, (p[2] + l[2]) as usize);
    let mut p = way.points[0];
    cp.mask.for_each(|x, y, z| at(out, p, &[x as u16, y as u16, z as u16]));
    for &t in &way.points[1..] {
        let d = DIRS.iter().position(|&(a, s)| (t[a] as i32 - p[a] as i32) * s > 0).unwrap();
        while p != t {
            p[DIRS[d].0] = (p[DIRS[d].0] as i32 + DIRS[d].1) as u16;
            for l in &cp.leading()[d] {
                at(out, p, l);
            }
        }
    }
    let (axis, sign) = DIRS[way.exit as usize];
    let (u, w) = match axis {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    };
    for l in &cp.lines[axis] {
        let mut c = [0usize; 3];
        c[u] = (p[u] + l[0]) as usize;
        c[w] = (p[w] + l[1]) as usize;
        let range = if sign > 0 { (p[axis] + l[2]) as usize..g[axis] } else { 0..(p[axis] + l[3]) as usize + 1 };
        for v in range {
            c[axis] = v;
            out.set(c[0], c[1], c[2]);
        }
    }
}

/// For each placed part, how many cells it may sink during refinement
/// without entering the way out of a part placed after it (`None`: any
/// distance). A part that has sunk part of a cell covers the cells of its
/// mask at the whole shifts on both sides, so every whole shift up to the
/// limit is tested.
pub(super) fn drop_limits(placed: &[Placed], g: [usize; 3]) -> Vec<Option<usize>> {
    let mut out = vec![None; placed.len()];
    let mut ways: Option<Bits3> = None;
    for (i, p) in placed.iter().enumerate().rev() {
        if let Some(way) = &p.way {
            mark_way(&p.cp, way, g, ways.get_or_insert_with(|| Bits3::new(g)));
        } else if let Some(w) = &ways {
            let down = &p.cp.leading()[5];
            let q = [p.q[0] as usize, p.q[1] as usize, p.q[2] as usize];
            out[i] = (1..=q[2]).find(|j| down.iter().any(|l| w.get(q[0] + l[0] as usize, q[1] + l[1] as usize, q[2] - j + l[2] as usize))).map(|j| j - 1);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rule::{LinearDiagonalRule, SpacingRule};
    use std::sync::Arc;

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
    }

    /// A part whose mask is the union of the given boxes (lo, hi).
    fn part(dims: [usize; 3], boxes: &[([usize; 3], [usize; 3])], holes: &[([usize; 3], [usize; 3])]) -> Arc<CPart> {
        let mut m = Bits3::new(dims);
        let inside = |list: &[([usize; 3], [usize; 3])], p: [usize; 3]| list.iter().any(|(lo, hi)| (0..3).all(|k| lo[k] <= p[k] && p[k] < hi[k]));
        for z in 0..dims[2] {
            for y in 0..dims[1] {
                for x in 0..dims[0] {
                    if inside(boxes, [x, y, z]) && !inside(holes, [x, y, z]) {
                        m.set(x, y, z);
                    }
                }
            }
        }
        let rule = LinearDiagonalRule { gap_linear: 0, gap_diagonal: 0 };
        Arc::new(CPart::new(0, Arc::new(m), &rule.coarse_element(1)))
    }

    fn free(st: &State, cp: &CPart, q: [u16; 3]) -> bool {
        if (0..3).any(|k| q[k] as usize + cp.dims[k] > st.g[k]) {
            return false;
        }
        let mut ok = true;
        cp.mask.for_each(|x, y, z| ok &= st.occ[st.idx(q[0] as usize + x, q[1] as usize + y, q[2] as usize + z)] == 0);
        ok
    }

    /// Every cell of a way, one step at a time, against the occupied cells.
    fn replay(st: &State, cp: &CPart, q: [u16; 3], way: &Way) {
        assert_eq!(way.points[0], q);
        let mut p = q;
        for t in &way.points[1..] {
            assert_eq!((0..3).filter(|&k| p[k] != t[k]).count(), 1, "{way:?}");
            while p != *t {
                for k in 0..3 {
                    p[k] = (p[k] as i32 + (t[k] as i32 - p[k] as i32).signum()) as u16;
                }
                assert!(free(st, cp, p), "collision at {p:?} on {way:?}");
            }
        }
        let (axis, sign) = DIRS[way.exit as usize];
        cp.mask.for_each(|x, y, z| {
            let mut c = [p[0] as i32 + x as i32, p[1] as i32 + y as i32, p[2] as i32 + z as i32];
            while c[axis] >= 0 && (c[axis] as usize) < st.g[axis] {
                assert_eq!(st.occ[st.idx(c[0] as usize, c[1] as usize, c[2] as usize)], 0, "blocked on the way out: {way:?}");
                c[axis] += sign;
            }
        });
        // and the marked cells are exactly free of everything placed
        let mut marked = Bits3::new(st.g);
        mark_way(cp, way, st.g, &mut marked);
        marked.for_each(|x, y, z| assert_eq!(st.occ[st.idx(x, y, z)], 0));
    }

    /// Exhaustive: can the part reach a straight exit at all?
    fn reachable(st: &State, cp: &CPart, q: [u16; 3]) -> bool {
        let mut seen = HashSet::from([q]);
        let mut queue = vec![q];
        while let Some(p) = queue.pop() {
            if st.escape(cp, p).is_some() {
                return true;
            }
            for (axis, sign) in DIRS {
                let mut n = p;
                let c = p[axis] as i32 + sign;
                if c < 0 {
                    continue;
                }
                n[axis] = c as u16;
                if !seen.contains(&n) && free(st, cp, n) {
                    seen.insert(n);
                    queue.push(n);
                }
            }
        }
        false
    }

    #[test]
    fn ways_are_collision_free_and_none_is_missed_on_random_grids() {
        let mut r = Rng(0x51_7cc1_b727_2202);
        let (mut found, mut none) = (0, 0);
        for _ in 0..9000 {
            let g = [7 + r.below(5), 7 + r.below(5), 7 + r.below(5)];
            let mut st = State::new(g);
            // walls with holes: one near each side, and some in between
            for n in 0..6 + r.below(3) {
                let axis = n % 3;
                let mut lo = [0; 3];
                let mut hi = g;
                lo[axis] = if n < 3 { r.below(2) } else if n < 6 { g[axis] - 1 - r.below(2) } else { 1 + r.below(g[axis] - 2) };
                hi[axis] = lo[axis] + 1;
                let (u, w) = ((axis + 1) % 3, (axis + 2) % 3);
                let mut hl = lo;
                let mut hh = hi;
                (hl[u], hl[w]) = (r.below(g[u] - 2), r.below(g[w] - 2));
                (hh[u], hh[w]) = (hl[u] + 1 + r.below(4), hl[w] + 1 + r.below(4));
                st.place(0, &part(g, &[(lo, hi)], &[(hl, hh)]), [0; 3], 0);
            }
            let d = [1 + r.below(3), 1 + r.below(3), 1 + r.below(3)];
            let cp = part(d, &[([0; 3], [d[0], d[1], 1]), ([0; 3], [1, d[1], d[2]])], &[]);
            let q = [0, 1, 2].map(|k| r.below(g[k] - d[k] + 1) as u16);
            if !free(&st, &cp, q) || st.escape(&cp, q).is_some() {
                continue;
            }
            let mut dead = HashSet::new();
            let way = search(&st, &cp, q, u32::MAX, &mut dead);
            assert_eq!(way.is_some(), reachable(&st, &cp, q));
            match way {
                Some(w) => {
                    replay(&st, &cp, q, &w);
                    // no shorter way, and exactly this many moves suffice
                    let n = w.points.len() as u32;
                    assert_eq!(search(&st, &cp, q, n, &mut dead).map(|w| w.points.len() as u32), Some(n));
                    assert!(search(&st, &cp, q, n - 1, &mut dead).is_none());
                    found += 1;
                }
                None => {
                    assert!(dead.contains(&q));
                    none += 1;
                }
            }
        }
        assert!(found > 100 && none > 100, "{found} {none}");
    }

    #[test]
    fn a_ring_on_a_closed_bar_has_no_way_out() {
        let mut st = State::new([12, 12, 14]);
        // a bar with a plate at either end
        st.place(0, &part([9, 9, 12], &[([3, 3, 0], [6, 6, 12]), ([0, 0, 0], [9, 9, 2]), ([0, 0, 10], [9, 9, 12])], &[]), [1, 1, 1], 0);
        let ring = part([11, 11, 2], &[([0; 3], [11, 11, 2])], &[([3, 3, 0], [8, 8, 2])]);
        let q = [0, 0, 6];
        assert!(free(&st, &ring, q));
        assert!(st.escape(&ring, q).is_none());
        assert!(search(&st, &ring, q, u32::MAX, &mut HashSet::new()).is_none());
    }

    #[test]
    fn earlier_parts_may_not_sink_into_a_way_out() {
        // A tray with a lip; a block slides from under the lip to the right
        // and leaves upward. A plate placed before the block, high above
        // the lip, may sink until it would cover the way up.
        let g = [20, 6, 20];
        let mut st = State::new(g);
        st.place(0, &part([20, 6, 7], &[([0; 3], [20, 6, 7])], &[([1, 0, 1], [19, 6, 5]), ([10, 0, 5], [19, 6, 7])]), [0; 3], 0);
        let bar = part([2, 6, 2], &[([0; 3], [2, 6, 2])], &[]);
        st.place(1, &bar, [6, 0, 15], 0); // clear of the way: no limit
        st.place(2, &part([20, 2, 1], &[([0; 3], [8, 2, 1]), ([0, 0, 0], [1, 2, 1])], &[]), [0, 4, 12], 0);
        let block = part([4, 4, 3], &[([0; 3], [4, 4, 3])], &[]);
        let q = [2, 0, 1];
        assert!(st.escape(&block, q).is_none() || st.escape(&block, q) != Some(0));
        // force the way through the opening
        let way = Way { points: vec![q, [11, 0, 1]], exit: 0 };
        replay(&st, &block, q, &way);
        st.place(3, &block, q, MULTI);
        st.placed[3].way = Some(Arc::new(way));
        st.place(4, &bar, [12, 0, 15], 0); // placed later: leaves first
        let lim = drop_limits(&st.placed, g);
        // The bar at x 6..8 passes the lip's cells but stops above the way,
        // whose block slides through x 2..15 at height 1..4.
        assert_eq!(lim[1], Some(15 - 4));
        assert_eq!(lim[2], None, "a plate over y 4..6 never meets the way");
        assert_eq!(lim[4], None, "parts placed after the block are gone by then");
    }
}
