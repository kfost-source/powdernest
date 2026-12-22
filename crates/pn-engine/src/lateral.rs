//! Moves in any direction for refinement (`lateral_refine`, off by default).
//!
//! The Z slides of `refine.rs` stop at the first contact below a part and
//! never touch a part that leaves sideways. This stage runs after them on the
//! first, coarsest refinement level (typically half a packing cell), where
//! the whole volume still fits a small bit grid; if it does not, on the
//! packing cells before the first slide. It
//!
//! 1. lifts the parts that set the build height and places them again
//!    anywhere under a lower ceiling, in any orientation, while that works;
//! 2. offers each part, from the top down, a lower place elsewhere;
//! 3. lets parts drop to the lowest position within a few cells sideways;
//! 4. for a fixed number of rounds lifts the highest parts together with a
//!    random neighbourhood, places them again under the present height and
//!    keeps the result if it is better.
//!
//! **Spacing.** A part only ever lands where its complete cell mask misses
//! the keep-out cells of every other part. That is a test of the destination,
//! so the way there does not matter, and a part inside another is caught too
//! (testing the surface alone would miss it). All positions are multiples of
//! the level's cell size, so the conservative argument of `rule.rs` holds and
//! the finer levels start from a valid layout.
//!
//! **Removability.** The layout is a placement order and an escape direction
//! per part, such that each part clears all *earlier* parts on its way out;
//! the reverse order is then a disassembly. Taking a part out of the order
//! only removes obstacles, so the certificates of the rest stand. Putting it
//! at slot `s` with direction `d` changes only pairs that involve it: it must
//! clear every part before `s`, and every part from `s` on must clear it in
//! its own recorded direction. `Scene::certificate` finds the parts whose way
//! out it would block (they must come before it) and those that block it
//! (they must come after), and accepts exactly when a slot separates the two
//! groups. "In the way" is decided on cells, which contain the solid, and the
//! cells of finer levels lie inside those of coarser ones, so a certificate
//! stays true at print resolution. The Z slides that follow need only this
//! invariant and the order, which is why `refine.rs` compares ranks.
//!
//! **Determinism.** Integer arithmetic only; parallel searches reduce by a
//! total order; the amount of work is set by constants, never by timing.
//!
//! **Memory.** `level_fits` decides by arithmetic, before anything is
//! allocated, whether a level's grid stays under `MAX_GRID_CELLS`.

use crate::bits::Bits3;
use crate::rule::CoarseElement;
use crate::vox::Solid;
use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::Arc;

/// A part shape on cells of `m` voxels, in its own lattice.
pub struct Body {
    pub mask: Bits3,
    pub dims: [i64; 3],
    /// Per axis, for every line of cells along it: lowest and highest
    /// occupied cell (`EMPTY` when the line misses the part). Perpendicular
    /// coordinates are (y,z), (x,z), (x,y), the first running fastest.
    pub lines: [Vec<(i16, i16)>; 3],
}

const EMPTY: (i16, i16) = (i16::MAX, i16::MIN);

/// Largest whole-volume grid (cells) this stage may allocate. Levels that
/// would need more are refined by Z slides alone, which work on tiles.
pub const MAX_GRID_CELLS: i64 = 1 << 28;
/// Budget for the shapes of the placed parts at one level, and again for
/// the cached orientations.
pub const SHAPE_BYTES: u64 = 128 << 20;
/// What the stage may add to a run's memory: the placed shapes, the cached
/// orientations and one part's worth still in use when the cache is cleared,
/// and three grids: the keep-out grid and room for the working copies of
/// local dilations.
pub const MEMORY_BYTES: u64 = 3 * SHAPE_BYTES + 3 * (MAX_GRID_CELLS as u64 / 8);
/// Layers of the keep-out grid built at a time.
const SLAB: i64 = 64;
/// Sideways and downward range of one local drop, in cells.
const REACH: i64 = 4;
const DEPTH: i64 = 8;
/// Free positions of one orientation tested for a way out before giving up.
const MAX_CERTIFICATES: usize = 400;
/// Typical number of neighbours lifted with the highest parts in a round.
const NEIGHBOURS: u64 = 12;
/// Parts, from the top down, that are offered a new place elsewhere.
const MAX_RELOCATIONS: usize = 400;
/// Surface cells kept per orientation for the quick test.
const MAX_SKIN: usize = 4096;

/// Upper bound of the memory of one `Body` with its surface sample.
pub fn body_bytes(d: [i64; 3]) -> u64 {
    let d = d.map(|v| v as u64);
    d[0].div_ceil(64) * 8 * d[1] * d[2] + 4 * (d[0] * d[1] + d[0] * d[2] + d[1] * d[2]) + 6 * MAX_SKIN as u64 + 256
}

/// May this stage run on cells of `m` voxels? Decided by arithmetic before
/// anything is allocated. `shapes` are the distinct placed shapes, in voxels.
pub fn level_fits(m: i64, usable: [i64; 3], height: i64, shapes: &[[i64; 3]]) -> bool {
    let up = |v: i64| (v + m - 1) / m;
    let g = [up(usable[0]), up(usable[1]), up(height)];
    let shape_bytes: u64 = shapes.iter().map(|d| body_bytes(d.map(up))).sum();
    // the row padding of the bit grid counts too; lines are stored as i16
    g.iter().all(|v| *v < i16::MAX as i64) && (g[0] + 63) / 64 * 64 * g[1] * g[2] <= MAX_GRID_CELLS && shape_bytes <= SHAPE_BYTES
}

fn perp(axis: usize) -> (usize, usize) {
    match axis {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    }
}

impl Body {
    pub fn new(solid: &Solid, hull: bool, cell_nm: i64) -> Body {
        let dims = solid.dims(cell_nm);
        Body::from_mask(solid.voxelize_as(hull, cell_nm, [0, 0, 0], [dims[0] as usize, dims[1] as usize, dims[2] as usize]))
    }

    fn from_mask(mask: Bits3) -> Body {
        let dims = mask.dims.map(|d| d as i64);
        let mut lines = [0usize, 1, 2].map(|a| {
            let (u, w) = perp(a);
            vec![EMPTY; (dims[u] * dims[w]) as usize]
        });
        let (dx, dy) = (dims[0] as usize, dims[1] as usize);
        for z in 0..dims[2] as usize {
            for y in 0..dy {
                let r = mask.row(y, z);
                let (mut lo, mut hi) = (i16::MAX, i16::MIN);
                for i in 0..mask.wpr {
                    let mut w = mask.d[r + i];
                    if w == 0 {
                        continue;
                    }
                    lo = lo.min((i * 64) as i16 + w.trailing_zeros() as i16);
                    hi = (i * 64) as i16 + 63 - w.leading_zeros() as i16;
                    while w != 0 {
                        let x = i * 64 + w.trailing_zeros() as usize;
                        w &= w - 1;
                        let e = &mut lines[1][z * dx + x];
                        *e = (e.0.min(y as i16), e.1.max(y as i16));
                        let e = &mut lines[2][y * dx + x];
                        *e = (e.0.min(z as i16), e.1.max(z as i16));
                    }
                }
                lines[0][z * dy + y] = (lo, hi);
            }
        }
        Body { mask, dims, lines }
    }
}

/// Along `axis`, with `a` at cell `pa` and `b` at cell `pb`: (some line has a
/// cell of `b` beyond a cell of `a`, some line has a cell of `a` beyond one
/// of `b`).
pub fn beyond(a: &Body, pa: [i64; 3], b: &Body, pb: [i64; 3], axis: usize) -> (bool, bool) {
    let (u, w) = perp(axis);
    let (u0, u1) = (pa[u].max(pb[u]), (pa[u] + a.dims[u]).min(pb[u] + b.dims[u]));
    let (w0, w1) = (pa[w].max(pb[w]), (pa[w] + a.dims[w]).min(pb[w] + b.dims[w]));
    if u0 >= u1 || w0 >= w1 {
        return (false, false);
    }
    let shift = pb[axis] - pa[axis];
    let (mut up, mut down) = (false, false);
    for cw in w0..w1 {
        let ra = ((cw - pa[w]) * a.dims[u] + u0 - pa[u]) as usize;
        let rb = ((cw - pb[w]) * b.dims[u] + u0 - pb[u]) as usize;
        let len = (u1 - u0) as usize;
        for (x, y) in a.lines[axis][ra..ra + len].iter().zip(&b.lines[axis][rb..rb + len]) {
            if x.0 == i16::MAX || y.0 == i16::MAX {
                continue;
            }
            up |= y.1 as i64 + shift >= x.0 as i64;
            down |= x.1 as i64 >= y.0 as i64 + shift;
        }
        if up && down {
            break;
        }
    }
    (up, down)
}

/// Rank of a part that is not in the layout at present.
pub const ABSENT: usize = usize::MAX;

/// Position, slot in the placement order, escape direction.
pub type Spot = ([i64; 3], usize, u8);

const DIRS: [(usize, bool); 6] = [(2, true), (0, true), (0, false), (1, true), (1, false), (2, false)];

#[derive(Clone)]
pub struct Item {
    pub part: u32,
    pub rot: u16,
    pub body: Arc<Body>,
    /// Position in cells above the wall margin.
    pub p: [i64; 3],
    pub esc: u8,
    /// Size in print voxels (for containment).
    pub vox: [i64; 3],
    /// Occupied cells, a measure of size.
    pub cells: u64,
}

/// The layout on one lattice level.
pub struct Scene<'a> {
    pub items: Vec<Item>,
    /// Item indices in placement order, and its inverse.
    pub order: Vec<usize>,
    pub rank: Vec<usize>,
    pub m: i64,
    /// Usable volume in print voxels.
    pub usable: [i64; 3],
    pub elem: &'a CoarseElement,
    /// Keep-out cells of every present part.
    pub keep: Bits3,
}

/// Item states and placement order, to go back to.
type Saved = (Vec<Item>, Vec<usize>, Vec<usize>);

impl Scene<'_> {
    fn overlaps(&self, x: &Body, pa: [i64; 3], b: usize, axis: usize) -> bool {
        let (u, w) = perp(axis);
        let y = &self.items[b];
        pa[u] < y.p[u] + y.body.dims[u] && y.p[u] < pa[u] + x.dims[u] && pa[w] < y.p[w] + y.body.dims[w] && y.p[w] < pa[w] + x.dims[w]
    }

    /// Slot in the placement order and escape direction for item `a` at `pa`
    /// that keep every part removable, if there are any.
    pub fn certificate(&self, a: usize, pa: [i64; 3]) -> Option<(usize, u8)> {
        self.certificate_of(&self.items[a], a, pa)
    }

    fn certificate_of(&self, ia: &Item, a: usize, pa: [i64; 3]) -> Option<(usize, u8)> {
        // `a` must come after every part whose way out it blocks.
        // Slots count positions in the order without `a`.
        let slot_of = |b: usize| self.rank[b] - usize::from(self.rank[b] > self.rank[a]);
        let mut first = 0usize;
        for (b, ib) in self.items.iter().enumerate() {
            if b == a || self.rank[b] == ABSENT || slot_of(b) < first {
                continue;
            }
            let (axis, positive) = DIRS[ib.esc as usize];
            if !self.overlaps(&ia.body, pa, b, axis) {
                continue;
            }
            let (up, down) = beyond(&ia.body, pa, &ib.body, ib.p, axis);
            if if positive { down } else { up } {
                first = slot_of(b) + 1;
            }
        }
        // ... and before every part that blocks its own.
        let own = self.rank[a];
        let try_dir = |d: u8| -> Option<usize> {
            let (axis, positive) = DIRS[d as usize];
            let mut last = self.order.len() - usize::from(own != ABSENT);
            for (b, ib) in self.items.iter().enumerate() {
                if b == a || self.rank[b] == ABSENT || slot_of(b) >= last || !self.overlaps(&ia.body, pa, b, axis) {
                    continue;
                }
                let (up, down) = beyond(&ia.body, pa, &ib.body, ib.p, axis);
                if if positive { up } else { down } {
                    last = slot_of(b);
                    if last < first {
                        return None;
                    }
                }
            }
            Some(own.clamp(first, last))
        };
        if let Some(s) = try_dir(ia.esc) {
            return Some((s, ia.esc));
        }
        (0..6u8).filter(|d| *d != ia.esc).find_map(|d| try_dir(d).map(|s| (s, d)))
    }

    /// Take a part out of the layout for the time being.
    pub fn lift(&mut self, a: usize) {
        if self.rank[a] != ABSENT {
            self.order.remove(self.rank[a]);
            self.rank[a] = ABSENT;
            self.renumber();
            self.refresh(self.items[a].p, self.items[a].body.dims);
        }
    }

    /// Put a lifted part back into the layout.
    pub fn put(&mut self, a: usize, (q, slot, esc): Spot) {
        self.items[a].p = q;
        self.items[a].esc = esc;
        self.order.insert(slot, a);
        self.renumber();
        self.refresh(q, self.items[a].body.dims);
    }

    /// Fill the keep-out grid, a slab at a time so that the working copies
    /// of the dilation stay small.
    pub fn build_keep(&mut self) {
        let g = self.keep.dims.map(|d| d as i64);
        for z in (0..g[2]).step_by(SLAB as usize) {
            self.refresh([0, 0, z], [g[0], g[1], SLAB]);
        }
    }

    /// Recompute the keep-out grid around a box of cells.
    fn refresh(&mut self, p: [i64; 3], dims: [i64; 3]) {
        let r = self.elem.reach();
        let g = self.keep.dims.map(|d| d as i64);
        let mut lo = [0, 1, 2].map(|k| (p[k] - r).clamp(0, g[k]));
        let mut hi = [0, 1, 2].map(|k| (p[k] + dims[k] + r).clamp(0, g[k]));
        lo[0] = lo[0] / 64 * 64;
        hi[0] = ((hi[0] + 63) / 64 * 64).min(g[0]);
        if (0..3).any(|k| lo[k] >= hi[k]) {
            return;
        }
        let part = self.keepout(ABSENT, lo, [0, 1, 2].map(|k| hi[k] - lo[k]));
        let (w0, w1) = (lo[0] as usize / 64, (hi[0] as usize).div_ceil(64));
        for z in lo[2]..hi[2] {
            for y in lo[1]..hi[1] {
                let row = self.keep.row(y as usize, z as usize);
                self.keep.d[row + w0..row + w1].fill(0);
            }
        }
        // Cells `part` holds beyond the box are true keep-out cells too.
        self.keep.or_from(&part, lo.map(|l| (l - r) as isize));
    }

    fn renumber(&mut self) {
        for (i, &x) in self.order.iter().enumerate() {
            self.rank[x] = i;
        }
    }

    /// Keep-out cells of every other part over the box `lo .. lo + dims`.
    pub fn keepout(&self, a: usize, lo: [i64; 3], dims: [i64; 3]) -> Bits3 {
        let r = self.elem.reach();
        let olo = [lo[0] - r, lo[1] - r, lo[2] - r];
        let od = [dims[0] + 2 * r, dims[1] + 2 * r, dims[2] + 2 * r];
        let mut occ = Bits3::new([od[0] as usize, od[1] as usize, od[2] as usize]);
        for (b, ib) in self.items.iter().enumerate() {
            if b == a || self.rank[b] == ABSENT || (0..3).any(|k| ib.p[k] >= olo[k] + od[k] || ib.p[k] + ib.body.dims[k] <= olo[k]) {
                continue;
            }
            occ.or_from(&ib.body.mask, [(ib.p[0] - olo[0]) as isize, (ib.p[1] - olo[1]) as isize, (ib.p[2] - olo[2]) as isize]);
        }
        crate::refine::dilate_elem(&occ, self.elem)
    }

    /// Highest cell position that keeps item `a` inside the volume.
    pub fn max_pos(&self, a: usize) -> [i64; 3] {
        [0, 1, 2].map(|k| (self.usable[k] - self.items[a].vox[k]) / self.m)
    }

    /// The lowest certified position of `a` within `reach` cells sideways
    /// and strictly below its present one; nearest first on a tie.
    pub fn lowest(&self, a: usize, reach: i64, depth: i64) -> Option<Spot> {
        let ia = &self.items[a];
        let mx = self.max_pos(a);
        let p = ia.p;
        let lo = [(p[0] - reach).max(0), (p[1] - reach).max(0), (p[2] - depth).max(0)];
        let hi = [(p[0] + reach).min(mx[0]), (p[1] + reach).min(mx[1]), p[2] - 1];
        if hi[2] < lo[2] {
            return None;
        }
        let mut lateral: Vec<(i64, i64, i64)> = Vec::new();
        for y in lo[1]..=hi[1] {
            for x in lo[0]..=hi[0] {
                lateral.push(((x - p[0]).pow(2) + (y - p[1]).pow(2), y, x));
            }
        }
        lateral.sort_unstable();
        let d = ia.body.dims;
        let keep = self.keepout(a, lo, [hi[0] - lo[0] + d[0], hi[1] - lo[1] + d[1], hi[2] - lo[2] + d[2]]);
        let r = self.elem.reach();
        let nz = (hi[2] - lo[2] + 1) as usize;
        (0..nz * lateral.len()).into_par_iter().with_min_len(16).find_map_first(|i| {
            let z = lo[2] + (i / lateral.len()) as i64;
            let (_, y, x) = lateral[i % lateral.len()];
            if ia.body.mask.and_any_offset(&keep, [(x - lo[0] + r) as isize, (y - lo[1] + r) as isize, (z - lo[2] + r) as isize]) {
                return None;
            }
            let q = [x, y, z];
            self.certificate(a, q).map(|(s, e)| (q, s, e))
        })
    }

    pub fn relocate(&mut self, a: usize, to: Spot) {
        self.lift(a);
        self.put(a, to);
    }

    fn save(&self) -> Saved {
        (self.items.clone(), self.order.clone(), self.rank.clone())
    }

    fn restore(&mut self, l: &Saved) {
        let mut boxes = Vec::new();
        for (a, new) in l.0.iter().enumerate() {
            let old = &self.items[a];
            if old.p != new.p || old.rot != new.rot || (self.rank[a] == ABSENT) != (l.2[a] == ABSENT) {
                boxes.push((old.p, old.body.dims));
                boxes.push((new.p, new.body.dims));
            }
        }
        (self.items, self.order, self.rank) = l.clone();
        for (p, d) in boxes {
            self.refresh(p, d);
        }
    }

    pub fn top(&self, a: usize) -> i64 {
        self.items[a].p[2] * self.m + self.items[a].vox[2]
    }

    pub fn height(&self) -> i64 {
        self.order.iter().map(|&a| self.top(a)).max().unwrap_or(0)
    }
}

pub struct Bodies {
    map: HashMap<(u32, u16), Arc<Body>>,
}

impl Bodies {
    /// Shapes of all the (part, rotation) pairs at one cell size.
    pub fn build(keys: &[((u32, u16), Arc<Solid>)], hull: bool, cell_nm: i64) -> Bodies {
        let mut uniq: Vec<&((u32, u16), Arc<Solid>)> = keys.iter().collect();
        uniq.sort_by_key(|k| k.0);
        uniq.dedup_by_key(|k| k.0);
        Bodies { map: uniq.par_iter().map(|(k, s)| (*k, Arc::new(Body::new(s, hull, cell_nm)))).collect() }
    }
    pub fn get(&self, k: (u32, u16)) -> Arc<Body> {
        self.map[&k].clone()
    }
}

/// Visit the parts bottom up and move each to its lowest certified position
/// nearby.
fn settle_all(sc: &mut Scene, stop: &dyn Fn() -> bool) -> usize {
    let mut moves = 0;
    let mut order: Vec<usize> = (0..sc.items.len()).collect();
    order.sort_by_key(|&i| (sc.items[i].p[2], i));
    for a in order {
        if stop() {
            break;
        }
        for _ in 0..16 {
            match sc.lowest(a, REACH, DEPTH) {
                Some(to) => {
                    sc.relocate(a, to);
                    moves += 1;
                }
                None => break,
            }
        }
    }
    moves
}

/// Run the whole stage on one level. `floor` is a height no layout can go
/// below. `stop` is asked between moves; every layout in between is valid.
pub fn improve(sc: &mut Scene, floor: i64, rounds: u32, seed: u64, poses: &mut Poses, stop: &dyn Fn() -> bool) {
    lower_top(sc, floor, poses, stop);
    relocate_all(sc, poses, stop);
    settle_all(sc, stop);
    rebuild(sc, floor, rounds, seed, poses, stop);
    if lower_top(sc, floor, poses, stop) > 0 || rounds > 0 {
        settle_all(sc, stop);
    }
}

/// One orientation a part may be placed in.
pub struct Pose {
    pub rot: u16,
    pub vox: [i64; 3],
    pub body: Arc<Body>,
    /// A sample of the surface cells in a fixed scattered order, so that
    /// most blocked positions are ruled out by the first few.
    pub skin: Vec<[u16; 3]>,
}

impl Pose {
    pub fn new(rot: u16, vox: [i64; 3], body: Arc<Body>) -> Pose {
        let b = &body.mask;
        let mut skin = Vec::new();
        let get = |x: isize, y: isize, z: isize| x >= 0 && y >= 0 && z >= 0 && (x as usize) < b.dims[0] && (y as usize) < b.dims[1] && (z as usize) < b.dims[2] && b.get(x as usize, y as usize, z as usize);
        b.for_each(|x, y, z| {
            let (i, j, k) = (x as isize, y as isize, z as isize);
            if !(get(i - 1, j, k) && get(i + 1, j, k) && get(i, j - 1, k) && get(i, j + 1, k) && get(i, j, k - 1) && get(i, j, k + 1)) {
                skin.push([x as u16, y as u16, z as u16]);
            }
        });
        let mut s = 0x9e37_79b9_7f4a_7c15u64;
        for i in (1..skin.len()).rev() {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            skin.swap(i, (s % (i as u64 + 1)) as usize);
        }
        skin.truncate(MAX_SKIN);
        skin.shrink_to_fit();
        Pose { rot, vox, body, skin }
    }
}

/// The free, certified position of `a` in one pose with the lowest centre,
/// with its top no higher than `cap` voxels.
fn best_in_pose(sc: &Scene, a: usize, pose: &Pose, cap: i64) -> Option<Spot> {
    let m = sc.m;
    let mx = [(sc.usable[0] - pose.vox[0]) / m, (sc.usable[1] - pose.vox[1]) / m, (cap - pose.vox[2]).div_euclid(m)];
    if mx.iter().any(|v| *v < 0) {
        return None;
    }
    let keep = &sc.keep;
    let mut probe = sc.items[a].clone();
    probe.body = pose.body.clone();
    let mut certs = 0;
    for z in 0..=mx[2] {
        for y in 0..=mx[1] {
            let mut x0 = 0;
            while x0 <= mx[0] {
                let n = (mx[0] - x0 + 1).min(64);
                let mut free = if n == 64 { u64::MAX } else { (1u64 << n) - 1 };
                for c in &pose.skin {
                    let r = keep.row(y as usize + c[1] as usize, z as usize + c[2] as usize);
                    let b = x0 as usize + c[0] as usize;
                    let (w, sh) = (b / 64, b % 64);
                    let mut v = keep.d[r + w] >> sh;
                    if sh != 0 && w + 1 < keep.wpr {
                        v |= keep.d[r + w + 1] << (64 - sh);
                    }
                    free &= !v;
                    if free == 0 {
                        break;
                    }
                }
                while free != 0 {
                    let x = x0 + free.trailing_zeros() as i64;
                    free &= free - 1;
                    if pose.body.mask.and_any_offset(keep, [x as isize, y as isize, z as isize]) {
                        continue;
                    }
                    certs += 1;
                    if certs > MAX_CERTIFICATES {
                        return None;
                    }
                    let q = [x, y, z];
                    if let Some((s, e)) = sc.certificate_of(&probe, a, q) {
                        return Some((q, s, e));
                    }
                }
                x0 += 64;
            }
        }
    }
    None
}

/// The best position of `a` over all poses: lowest centre (doubled, in
/// voxels, and below `centre`), top at or under `cap`.
fn best_anywhere(sc: &Scene, a: usize, poses: &[Pose], cap: i64, centre: i64, noise: Option<u64>) -> Option<(usize, Spot)> {
    let found = poses.par_iter().enumerate().filter_map(|(i, p)| {
        let to = best_in_pose(sc, a, p, cap.min((centre - 1 + p.vox[2]).div_euclid(2)))?;
        // Noise handicaps each orientation by up to a fifth.
        let handicap = noise.map_or(0, |n| (mix(n ^ i as u64) % 200) as i64);
        Some(((2 * to.0[2] * sc.m + p.vox[2]) * (1000 + handicap), i, to))
    });
    found.min_by_key(|e| (e.0, e.1)).map(|e| (e.1, e.2))
}

type Poses<'a> = dyn FnMut(u32) -> Arc<Vec<Pose>> + 'a;

fn adopt(sc: &mut Scene, a: usize, pose: &Pose, to: Spot) {
    let it = &mut sc.items[a];
    it.rot = pose.rot;
    it.vox = pose.vox;
    it.body = pose.body.clone();
    sc.relocate(a, to);
}

/// Put the absent part `a` at its lowest position anywhere under `cap`.
fn insert(sc: &mut Scene, a: usize, cap: i64, noise: Option<u64>, poses: &mut Poses) -> bool {
    let ps = poses(sc.items[a].part);
    match best_anywhere(sc, a, &ps, cap, i64::MAX / 4, noise) {
        Some((i, to)) => {
            adopt(sc, a, &ps[i], to);
            true
        }
        None => false,
    }
}

/// Lift the parts that reach above a lowered ceiling and place them again,
/// anywhere below it and in any orientation. Repeats while that succeeds.
fn lower_top(sc: &mut Scene, floor: i64, poses: &mut Poses, stop: &dyn Fn() -> bool) -> usize {
    let mut done = 0;
    loop {
        let h = sc.height();
        if h <= floor || stop() {
            return done;
        }
        let cap = h - 1;
        let mut lifted: Vec<usize> = sc.order.iter().copied().filter(|&a| sc.top(a) > cap).collect();
        let saved = sc.save();
        for &a in &lifted {
            sc.lift(a);
        }
        lifted.sort_by_key(|&a| (std::cmp::Reverse(sc.items[a].cells), a));
        if !lifted.iter().all(|&a| insert(sc, a, cap, None, poses)) {
            sc.restore(&saved);
            return done;
        }
        done += 1;
    }
}

/// Visit the parts from the top down and move each to the free position,
/// anywhere and in any orientation, that lowers its centre most.
fn relocate_all(sc: &mut Scene, poses: &mut Poses, stop: &dyn Fn() -> bool) -> usize {
    let mut order: Vec<usize> = (0..sc.items.len()).collect();
    order.sort_by_key(|&a| (-sc.top(a), a));
    let mut n = 0;
    let cap = sc.height();
    for a in order.into_iter().take(MAX_RELOCATIONS) {
        if stop() {
            break;
        }
        let ps = poses(sc.items[a].part);
        let it = &sc.items[a];
        let centre = 2 * it.p[2] * sc.m + it.vox[2];
        let back = (it.p, sc.rank[a], it.esc);
        sc.lift(a);
        match best_anywhere(sc, a, &ps, cap, centre, None) {
            Some((i, to)) => {
                adopt(sc, a, &ps[i], to);
                n += 1;
            }
            None => sc.put(a, back),
        }
    }
    n
}

fn mix(mut x: u64) -> u64 {
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// (height, cell-weighted sum of centres)
fn score(sc: &Scene) -> (i64, i128) {
    (sc.height(), sc.items.iter().map(|i| i.cells as i128 * (2 * i.p[2] * sc.m + i.vox[2]) as i128).sum())
}

/// Lift the highest parts together with a random neighbourhood and place
/// them again under a ceiling just below the present height.
fn rebuild(sc: &mut Scene, floor: i64, rounds: u32, seed: u64, poses: &mut Poses, stop: &dyn Fn() -> bool) -> usize {
    let mut best = score(sc);
    let mut n = 0;
    let mut seed = mix(seed ^ 0x5851_f42d_4c95_7f2d);
    for it in 0..rounds {
        if best.0 <= floor || stop() {
            break;
        }
        let mut rnd = || {
            seed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
            mix(seed)
        };
        let saved = sc.save();
        let h = best.0;
        // Two rounds in three must lower the build; the third may settle
        // for a lower mean height, which loosens the layout for the others.
        let cap = if it % 3 < 2 { h - 1 } else { h };
        let top: Vec<usize> = sc.order.iter().copied().filter(|&a| sc.top(a) >= h).collect();
        let crit = &sc.items[top[(rnd() % top.len() as u64) as usize]];
        let c = if rnd() % 2 == 0 {
            [0, 1].map(|k| 2 * crit.p[k] + crit.body.dims[k])
        } else {
            [0, 1].map(|k| (rnd() % (2 * sc.keep.dims[k] as u64)) as i64)
        };
        let mut near: Vec<(i64, usize)> = (0..sc.items.len())
            .filter(|a| !top.contains(a))
            .map(|a| {
                let i = &sc.items[a];
                let d = [0, 1].map(|k| ((2 * i.p[k] + i.body.dims[k] - c[k]).abs() - i.body.dims[k]).max(0));
                ((d[0] * d[0] + d[1] * d[1]) * (50 + (rnd() % 100) as i64), a)
            })
            .collect();
        near.sort_unstable();
        let take = (NEIGHBOURS / 2 + rnd() % NEIGHBOURS) as usize;
        let mut out: Vec<usize> = top.iter().copied().chain(near.iter().take(take).map(|e| e.1)).collect();
        for &a in &out {
            sc.lift(a);
        }
        let mut key: HashMap<usize, u64> = HashMap::new();
        for &a in &out {
            key.insert(a, sc.items[a].cells * (60 + rnd() % 80));
        }
        out.sort_by_key(|a| (std::cmp::Reverse(key[a]), *a));
        let ok = out.iter().all(|&a| insert(sc, a, cap, Some(rnd()), poses));
        if ok {
            let now = score(sc);
            if now < best {
                best = now;
                n += 1;
                continue;
            }
        }
        sc.restore(&saved);
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The stage once built whole-volume grids on every level, down to
    /// single print voxels, and ran a reference-sized job out of memory.
    #[test]
    fn no_level_may_allocate_a_print_resolution_grid() {
        let big = [[1300, 1300, 1300]; 50];
        for m in [1, 3, 5] {
            assert!(!level_fits(m, [6000; 3], 1650, &big), "300 mm at 50 µm, cells of {m}");
        }
        assert!(level_fits(15, [6000; 3], 1650, &big));
        for m in [1, 5, 25] {
            assert!(!level_fits(m, [30000; 3], 20000, &big), "300 mm at 10 µm, cells of {m}");
        }
        const { assert!(MEMORY_BYTES <= 640 << 20) };
    }

    /// Boxes, a cup, an angle and a closed ring, a few cells across.
    fn shapes() -> Vec<Bits3> {
        let make = |d: [usize; 3], f: &dyn Fn(usize, usize, usize) -> bool| {
            let mut b = Bits3::new(d);
            for z in 0..d[2] {
                for y in 0..d[1] {
                    for x in 0..d[0] {
                        if f(x, y, z) {
                            b.set(x, y, z);
                        }
                    }
                }
            }
            b
        };
        vec![
            make([3, 3, 3], &|_, _, _| true),
            make([7, 4, 2], &|_, _, _| true),
            make([9, 9, 7], &|x, y, z| z == 0 || x == 0 || y == 0 || x == 8 || y == 8),
            make([9, 3, 8], &|x, _, z| x < 2 || z < 2),
            make([10, 10, 2], &|x, y, _| !(2..8).contains(&x) || !(2..8).contains(&y)),
            make([2, 2, 9], &|_, _, _| true),
        ]
    }

    /// The six axis-order turns of a mask: enough different poses.
    fn poses_of(b: &Bits3) -> Vec<Pose> {
        [[0, 1, 2], [1, 0, 2], [0, 2, 1], [2, 1, 0], [1, 2, 0], [2, 0, 1]]
            .iter()
            .enumerate()
            .map(|(r, o)| {
                let mut t = Bits3::new(o.map(|a| b.dims[a]));
                b.for_each(|x, y, z| {
                    let p = [x, y, z];
                    t.set(p[o[0]], p[o[1]], p[o[2]]);
                });
                let body = Arc::new(Body::from_mask(t));
                Pose::new(r as u16, body.dims, body)
            })
            .collect()
    }

    fn cells(i: &Item) -> Vec<[i64; 3]> {
        i.body.mask.cells().iter().map(|c| [0, 1, 2].map(|k| c[k] as i64 + i.p[k])).collect()
    }

    /// Checked cell by cell, without any of the module's own tests.
    fn check(sc: &Scene, stage: &str) {
        let all: Vec<Vec<[i64; 3]>> = sc.items.iter().map(cells).collect();
        assert_eq!(sc.order.len(), sc.items.len(), "{stage}: a part went missing");
        for (r, &a) in sc.order.iter().enumerate() {
            assert_eq!(sc.rank[a], r);
            assert!(all[a].iter().all(|c| (0..3).all(|k| c[k] >= 0 && c[k] < sc.usable[k])), "{stage}: part {a} is outside");
            let (axis, positive) = DIRS[sc.items[a].esc as usize];
            for &b in &sc.order[..r] {
                for p in &all[a] {
                    for q in &all[b] {
                        assert!(!sc.elem.contains([0, 1, 2].map(|k| p[k] - q[k])), "{stage}: parts {a} and {b} are too close");
                        let ahead = (0..3).all(|k| k == axis || p[k] == q[k]) && if positive { q[axis] > p[axis] } else { q[axis] < p[axis] };
                        assert!(!ahead, "{stage}: part {b} blocks the way out of part {a}");
                    }
                }
            }
        }
        let mut occ = Bits3::new(sc.keep.dims);
        all.iter().flatten().for_each(|c| occ.set(c[0] as usize, c[1] as usize, c[2] as usize));
        assert!(sc.keep == crate::refine::dilate_elem(&occ, sc.elem), "{stage}: the keep-out grid is stale");
    }

    #[test]
    fn every_stage_keeps_spacing_and_the_way_out_of_every_part() {
        let shapes = shapes();
        let (mut sideways, mut lowered) = (0, 0);
        for seed in 0..12u64 {
            let elem = [CoarseElement::CubeCross { cube: 1, cross: 1 }, CoarseElement::CubeCross { cube: 0, cross: 2 }, CoarseElement::CubeCross { cube: 0, cross: 0 }][seed as usize % 3].clone();
            let lib: Vec<Arc<Vec<Pose>>> = shapes.iter().map(|s| Arc::new(poses_of(s))).collect();
            let mut poses = |p: u32| lib[p as usize].clone();
            let n = 26usize;
            let items: Vec<Item> = (0..n)
                .map(|i| {
                    let part = (mix(seed * 100 + i as u64 + 1) % lib.len() as u64) as u32;
                    let b = lib[part as usize][0].body.clone();
                    Item { part, rot: 0, p: [0; 3], esc: 0, vox: b.dims, cells: b.mask.count(), body: b }
                })
                .collect();
            let usable = [24, 22, 60];
            let mut sc = Scene { items: vec![], order: vec![], rank: vec![], m: 1, usable, elem: &elem, keep: Bits3::new(usable.map(|u| u as usize)) };
            // A loose start: random certified positions. A part that finds
            // none in a fixed number of tries is left out.
            for (i, it) in items.into_iter().enumerate() {
                let a = sc.items.len();
                sc.items.push(it);
                sc.rank.push(ABSENT);
                let mx = sc.max_pos(a);
                let spot = (0..2000u64).find_map(|t| {
                    let r = (seed * 977 + i as u64) * 1_000_003 + 3 * t;
                    let q = [0, 1, 2].map(|k| (mix(r + k as u64 + 1) % (mx[k] as u64 + 1)) as i64);
                    let free = !sc.items[a].body.mask.and_any_offset(&sc.keep, q.map(|v| v as isize));
                    free.then(|| sc.certificate(a, q).map(|(s, e)| (q, s, e))).flatten()
                });
                match spot {
                    Some(to) => sc.put(a, to),
                    None => {
                        sc.items.pop();
                        sc.rank.pop();
                    }
                }
            }
            assert!(sc.items.len() > n / 2);
            check(&sc, "start");
            sc.build_keep();
            check(&sc, "build the grid");
            let h0 = sc.height();
            settle_all(&mut sc, &|| false);
            check(&sc, "settle");
            assert!(sc.height() <= h0);
            let h1 = sc.height();
            relocate_all(&mut sc, &mut poses, &|| false);
            check(&sc, "relocate");
            assert!(sc.height() <= h1);
            lower_top(&mut sc, 0, &mut poses, &|| false);
            check(&sc, "lower the top");
            rebuild(&mut sc, 0, 12, seed, &mut poses, &|| false);
            check(&sc, "rebuild");
            assert!(sc.height() <= h1);
            lowered += (sc.height() < h1) as usize;
            sideways += sc.items.iter().filter(|i| i.esc != 0).count();
        }
        // The cases must exercise what they are meant to.
        assert!(sideways > 0, "no part ever needed a sideways way out");
        assert!(lowered > 6, "the later stages hardly ever lowered the build");
    }
}
