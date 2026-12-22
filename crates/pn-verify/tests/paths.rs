//! Removability by several straight moves: known cases on both sides of the
//! line, and a comparison with an exhaustive search on tiny solids.

use pn_model::Mesh;
use pn_verify::removal::{removal_order, Step, DIRS};
use pn_verify::{Inst, Shape};
use std::collections::{HashSet, VecDeque};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

type V = [i64; 3];
type Cells = HashSet<V>;

const VOXEL: i64 = 100_000;

fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// All cells of the box `lo..hi`.
fn block(lo: V, hi: V) -> Cells {
    let mut c = Cells::new();
    for z in lo[2]..hi[2] {
        for y in lo[1]..hi[1] {
            for x in lo[0]..hi[0] {
                c.insert([x, y, z]);
            }
        }
    }
    c
}

fn minus(a: Cells, b: &Cells) -> Cells {
    a.difference(b).copied().collect()
}

fn plus(a: Cells, b: &Cells) -> Cells {
    a.union(b).copied().collect()
}

/// A solid made of whole cells of `s` voxels, as a mesh of its outer faces.
fn inst(cells: &Cells, s: i64) -> Inst {
    let mut m = Mesh { vertices: vec![], triangles: vec![] };
    for c in cells {
        for axis in 0..3 {
            let (u, w) = ((axis + 1) % 3, (axis + 2) % 3);
            for side in [0i64, 1] {
                let mut n = *c;
                n[axis] += 2 * side - 1;
                if cells.contains(&n) {
                    continue;
                }
                let b = m.vertices.len() as u32;
                for (i, j) in [(0, 0), (1, 0), (1, 1), (0, 1)] {
                    let mut p = *c;
                    p[axis] += side;
                    p[u] += i;
                    p[w] += j;
                    m.vertices.push(p.map(|x| (x * s * VOXEL) as i32));
                }
                let t = if side == 1 { [[0, 1, 2], [0, 2, 3]] } else { [[0, 2, 1], [0, 3, 2]] };
                m.triangles.extend(t.map(|t| t.map(|i| i + b)));
            }
        }
    }
    assert!(m.signed_volume6() > 0);
    let t = [0, 1, 2].map(|k| cells.iter().map(|c| c[k]).min().unwrap() * s);
    let shape = Arc::new(Shape::new(&m, 0, VOXEL));
    let dims = shape.solid.dims(VOXEL);
    Inst { part: 0, copy: 0, shape, t, dims }
}

fn insts(parts: &[&Cells], s: i64) -> Vec<Inst> {
    parts.iter().map(|c| inst(c, s)).collect()
}

/// The verdict at one voxel per cell and at 3 and 10, where coarse lattices
/// come into play; it must be the same.
fn comes_apart(parts: &[&Cells]) -> Option<Vec<Step>> {
    let verdict = |s: i64| {
        let i = insts(parts, s);
        let (steps, stuck) = removal_order(&i, None);
        if s <= 3 {
            replay(&i, &steps);
        }
        stuck.is_empty().then_some(steps)
    };
    let one = verdict(1);
    for s in [3, 10] {
        assert_eq!(verdict(s).is_some(), one.is_some(), "scale {s}");
    }
    one
}

/// Carry out the steps at print resolution and check every position.
fn replay(insts: &[Inst], steps: &[Step]) {
    let vox: Vec<Vec<V>> = insts
        .iter()
        .map(|i| {
            let mut out = Vec::new();
            i.cells(1, [0; 3], i.dims.map(|d| d as usize)).for_each_set(|x, y, z| out.push([x as i64, y as i64, z as i64]));
            out
        })
        .collect();
    let mut present = vec![true; insts.len()];
    for s in steps {
        present[s.inst] = false;
        let mut others = Cells::new();
        for j in (0..insts.len()).filter(|&j| present[j]) {
            others.extend(vox[j].iter().map(|v| add(*v, insts[j].t)));
        }
        let clear = |p: V| !vox[s.inst].iter().any(|v| others.contains(&add(*v, p)));
        let mut p = insts[s.inst].t;
        if let Some(path) = &s.path {
            assert_eq!(path.points[0], p);
            assert_eq!(path.exit, s.dir);
            assert!(path.points.len() >= 2, "one move is a straight exit");
            for q in &path.points[1..] {
                assert_eq!((0..3).filter(|&k| p[k] != q[k]).count(), 1);
                while p != *q {
                    p = [0, 1, 2].map(|k| p[k] + (q[k] - p[k]).signum());
                    assert!(clear(p), "{path:?} collides at {p:?}");
                }
            }
        }
        let (axis, positive) = DIRS[s.dir];
        let (lo, hi) = others.iter().fold((i64::MAX, i64::MIN), |(l, h), v| (l.min(v[axis]), h.max(v[axis])));
        while p[axis] <= hi && p[axis] + insts[s.inst].dims[axis] > lo {
            p[axis] += if positive { 1 } else { -1 };
            assert!(clear(p), "part {} collides on its way out", s.inst);
        }
    }
}

fn multi(steps: &[Step]) -> Vec<(usize, usize)> {
    steps.iter().filter_map(|s| s.path.as_ref().map(|p| (s.inst, p.moves()))).collect()
}

/// Square ring in the plane across `axis`, `o` outside, `w` wide, `h` thick,
/// with its minimum corner at `at`.
fn ring(axis: usize, o: i64, w: i64, h: i64, at: V) -> Cells {
    let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
    let mut lo = at;
    let mut hi = add(at, [o; 3]);
    hi[axis] = at[axis] + h;
    let full = block(lo, hi);
    for k in [u, v] {
        lo[k] += w;
        hi[k] -= w;
    }
    minus(full, &block(lo, hi))
}

#[test]
fn linked_rings_never_come_apart() {
    for off in [[4, -3, 0], [4, -2, 0], [5, -5, 0]] {
        let a = ring(2, 11, 2, 2, [0, 0, 5]);
        let b = ring(0, 11, 2, 2, add([0, 0, 0], off));
        assert!(a.is_disjoint(&b));
        assert!(comes_apart(&[&a, &b]).is_none());
    }
    // the same rings side by side
    assert!(comes_apart(&[&ring(2, 11, 2, 2, [0, 0, 5]), &ring(0, 11, 2, 2, [12, 0, 0])]).is_some());
}

#[test]
fn a_hook_leaves_a_closed_loop_only_through_an_opening_wide_enough() {
    // Loop: closed ring across Y with 2 × 2 bars. Hook: a ring across X with
    // a gap cut into one side, hanging in the loop.
    let lp = ring(1, 11, 2, 2, [0, 4, 0]);
    let hook = |gap: i64| {
        let r = ring(0, 11, 2, 2, [4, 0, -5]);
        // the cut is in the bar outside the loop, away from the loop's bar
        minus(r, &block([4, 9, -2], [6, 11, -2 + gap]))
    };
    for gap in [0, 1] {
        let h = hook(gap);
        assert!(h.is_disjoint(&lp));
        assert!(comes_apart(&[&lp, &h]).is_none(), "gap {gap} is narrower than the bar");
    }
    for gap in [2, 3] {
        let steps = comes_apart(&[&lp, &hook(gap)]).unwrap_or_else(|| panic!("gap {gap} lets the bar through"));
        assert_eq!(multi(&steps).len(), 1, "it has to be unhooked: {steps:?}");
    }
}

#[test]
fn a_ring_on_a_bar_with_closed_ends_stays() {
    let bar = block([4, 4, 0], [7, 7, 20]);
    let end = |z: i64, r: i64| block([5 - r, 5 - r, z], [6 + r, 6 + r, z + 2]);
    let r = ring(2, 11, 3, 2, [0, 0, 9]); // opening 5 × 5
    let both = plus(plus(bar.clone(), &end(0, 3)), &end(18, 3)); // ends 7 × 7
    assert!(comes_apart(&[&both, &r]).is_none());
    // Ends exactly as large as the opening pass, one voxel more does not.
    let exact = plus(plus(bar.clone(), &end(0, 3)), &end(18, 2));
    assert!(comes_apart(&[&exact, &r]).is_some());
    let long = plus(plus(bar, &end(0, 3)), &block([3, 3, 18], [9, 8, 20]));
    assert!(comes_apart(&[&long, &r]).is_none());
}

#[test]
fn a_ball_leaves_a_cage_only_through_an_opening_its_size() {
    let ball = |c: V| {
        let mut b = block(add(c, [-2, -1, -1]), add(c, [3, 2, 2]));
        b.extend(block(add(c, [-1, -2, -1]), add(c, [2, 3, 2])));
        b.extend(block(add(c, [-1, -1, -2]), add(c, [2, 2, 3])));
        b
    };
    // A hollow cube with a w-wide square window in every face.
    let cage = |w: i64| {
        let mut c = minus(block([0; 3], [13; 3]), &block([2; 3], [11; 3]));
        let (a, b) = (6 - w / 2, 6 - w / 2 + w);
        for axis in 0..3 {
            let (mut lo, mut hi) = ([a; 3], [b; 3]);
            lo[axis] = 0;
            hi[axis] = 13;
            c = minus(c, &block(lo, hi));
        }
        c
    };
    for (w, out) in [(1, false), (3, false), (4, false), (5, true), (7, true)] {
        // off centre, so that it must first be lined up with a window
        let b = ball([7, 5, 7]);
        let c = cage(w);
        assert!(b.is_disjoint(&c));
        let steps = comes_apart(&[&c, &b]);
        assert_eq!(steps.is_some(), out, "window {w}");
        if w == 5 {
            assert_eq!(multi(&steps.unwrap()), vec![(1, 3)], "two moves to line up, one out");
        }
    }
}

#[test]
fn nothing_leaves_an_enclosed_cavity() {
    let shell = minus(block([0; 3], [8; 3]), &block([1; 3], [7; 3]));
    let cube = block([2; 3], [4; 3]);
    assert!(comes_apart(&[&shell, &cube]).is_none());
    // Not through an opening one voxel too small either.
    let holed = minus(shell.clone(), &block([4, 4, 7], [5, 6, 8]));
    assert!(comes_apart(&[&holed, &cube]).is_none());
    let open = minus(shell, &block([4, 4, 7], [6, 6, 8]));
    assert_eq!(multi(&comes_apart(&[&open, &cube]).unwrap()), vec![(1, 3)]);
}

#[test]
fn an_l_shaped_channel_lets_a_part_out_that_fits_it() {
    // A channel of 4 × 4 voxels into a block from the side, then up.
    let body = |w: i64| {
        let b = minus(block([0, 0, 0], [20, 8, 16]), &block([4, 2, 4], [16, 6, 8]));
        minus(b, &block([16 - w, 2, 4], [16, 6, 16]))
    };
    let part = block([4, 2, 4], [8, 6, 8]);
    for (w, out) in [(3, false), (4, true), (5, true)] {
        let steps = comes_apart(&[&body(w), &part]);
        assert_eq!(steps.is_some(), out, "shaft {w} wide, part 4 wide");
        if let Some(steps) = steps {
            assert_eq!(multi(&steps), vec![(1, 2)], "sideways, then up");
            assert_eq!(steps[0].dir, 0, "it leaves upward");
        }
    }
    // One voxel too tall for the channel's bend.
    assert!(comes_apart(&[&minus(body(4), &block([4, 2, 8], [8, 6, 9])), &block([4, 2, 4], [8, 6, 9])]).is_none());
}

#[test]
fn a_part_under_a_lip_goes_sideways_and_up_and_the_rest_follows() {
    // An open tray with a lip over one side. The part under the lip needs
    // two moves; a cover over the opening has to leave first.
    let tray = minus(minus(block([0, 0, 0], [20, 10, 12]), &block([2, 2, 2], [18, 8, 10])), &block([10, 2, 10], [18, 8, 12]));
    let part = block([3, 3, 3], [8, 7, 7]);
    let cover = block([9, 1, 13], [20, 9, 14]);
    let steps = comes_apart(&[&tray, &part, &cover]).unwrap();
    let pos = |i: usize| steps.iter().position(|s| s.inst == i).unwrap();
    assert!(pos(2) < pos(1));
    assert_eq!(multi(&steps), vec![(1, 2)]);
}

#[test]
fn straight_exits_are_used_whenever_there_is_one() {
    // An open cup with a part inside: nothing needs a path.
    let cup = minus(block([0; 3], [10; 3]), &block([2, 2, 2], [8, 8, 10]));
    let steps = comes_apart(&[&cup, &block([3, 3, 3], [6, 6, 6])]).unwrap();
    assert!(multi(&steps).is_empty());
}

#[test]
fn a_cancelled_search_certifies_nothing() {
    let tray = minus(minus(block([0, 0, 0], [20, 10, 12]), &block([2, 2, 2], [18, 8, 10])), &block([10, 2, 10], [18, 8, 12]));
    let i = insts(&[&tray, &block([3, 3, 3], [8, 7, 7])], 1);
    let (steps, stuck) = removal_order(&i, Some(&AtomicBool::new(true)));
    assert!(steps.is_empty() && stuck.len() == 2);
}

// ---------------------------------------------------------- exhaustive search

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn range(&mut self, lo: i64, hi: i64) -> i64 {
        lo + (self.next() % (hi - lo + 1) as u64) as i64
    }
}

/// Can `a` reach the outside of `others` in steps of one voxel along the
/// axes? Every position is compared voxel by voxel.
fn gets_out(a: &Cells, others: &Cells) -> bool {
    let bounds = |c: &Cells| ([0, 1, 2].map(|k| c.iter().map(|v| v[k]).min().unwrap()), [0, 1, 2].map(|k| c.iter().map(|v| v[k]).max().unwrap()));
    let ((alo, ahi), (blo, bhi)) = (bounds(a), bounds(others));
    let mut seen = Cells::from([[0; 3]]);
    let mut queue = VecDeque::from([[0i64; 3]]);
    while let Some(d) = queue.pop_front() {
        if (0..3).any(|k| alo[k] + d[k] > bhi[k] || ahi[k] + d[k] < blo[k]) {
            return true;
        }
        for axis in 0..3 {
            for s in [-1, 1] {
                let mut n = d;
                n[axis] += s;
                if !seen.contains(&n) && !a.iter().any(|v| others.contains(&add(*v, n))) {
                    seen.insert(n);
                    queue.push_back(n);
                }
            }
        }
    }
    false
}

/// Exhaustive disassembly: does the whole heap come apart one by one?
fn falls_apart(parts: &[&Cells]) -> bool {
    let mut left: Vec<&Cells> = parts.to_vec();
    while left.len() > 1 {
        let out = (0..left.len()).find(|&i| {
            let others: Cells = left.iter().enumerate().filter(|(j, _)| *j != i).flat_map(|(_, c)| c.iter().copied()).collect();
            gets_out(left[i], &others)
        });
        match out {
            Some(i) => left.remove(i),
            None => return false,
        };
    }
    true
}

#[test]
fn verdicts_match_an_exhaustive_search_on_random_tiny_solids() {
    let mut r = Rng(0x1357_9bdf_2468_ace1);
    let (mut together, mut apart, mut by_path) = (0, 0, 0);
    for case in 0..700 {
        // A hollow box with random holes and ribs, a random blob inside, and
        // sometimes a second blob.
        let n = [r.range(6, 9), r.range(6, 9), r.range(6, 9)];
        let mut shell = minus(block([0; 3], n), &block([1; 3], n.map(|x| x - 1)));
        for _ in 0..r.range(1, 3) {
            let axis = r.range(0, 2) as usize;
            let lo = [0, 1, 2].map(|k| r.range(1, n[k] - 3));
            let mut hi = [0, 1, 2].map(|k| (lo[k] + r.range(1, 4)).min(n[k] - 1));
            let mut lo = lo;
            if r.range(0, 1) == 0 {
                (lo[axis], hi[axis]) = (0, 1);
            } else {
                (lo[axis], hi[axis]) = (n[axis] - 1, n[axis]);
            }
            shell = minus(shell, &block(lo, hi));
        }
        for _ in 0..r.range(0, 2) {
            let lo = [0, 1, 2].map(|k| r.range(0, n[k] - 2));
            shell.extend(block(lo, [0, 1, 2].map(|k| (lo[k] + r.range(1, 4)).min(n[k]))));
        }
        let mut parts = vec![shell];
        for _ in 0..r.range(1, 2) {
            let mut blob = Cells::new();
            let mut at = [0, 1, 2].map(|k| r.range(1, n[k] - 2));
            for _ in 0..r.range(1, 4) {
                blob.extend(block(at, add(at, [r.range(1, 2), r.range(1, 2), r.range(1, 2)])));
                at[r.range(0, 2) as usize] += 1;
            }
            if parts.iter().all(|p| p.is_disjoint(&blob)) {
                parts.push(blob);
            }
        }
        if parts.len() < 2 {
            continue;
        }
        let refs: Vec<&Cells> = parts.iter().collect();
        let want = falls_apart(&refs);
        let i = insts(&refs, 1);
        let (steps, stuck) = removal_order(&i, None);
        replay(&i, &steps);
        assert_eq!(stuck.is_empty(), want, "case {case}");
        if want {
            apart += 1;
            by_path += !multi(&steps).is_empty() as u32;
        } else {
            together += 1;
        }
    }
    eprintln!("{together} stay together, {apart} come apart, {by_path} of them only by several moves");
    assert!(together > 60 && by_path > 60, "{together} {apart} {by_path}");
}
