//! Removability by several straight moves.
//!
//! For parts that no single straight move takes out, this looks for a
//! collision-free path of axis-parallel moves that ends in one: a position
//! from which the part leaves in a straight line. The parts still present
//! are the obstacles. The packer has its own, differently built search; this
//! one never relies on it.
//!
//! # Why a path found here is real
//!
//! The search runs on a lattice of cubic cells of `m` print voxels, anchored
//! at the moving part's own corner. Every solid is represented by all cells
//! the closed solid touches. Let the part move from one lattice position to
//! the next along an axis, by one cell. At any moment in between, a point of
//! the solid that started in cell `c` lies in `c` or in the next cell along
//! the axis, so it lies in the union of the part's cells at the two
//! positions. If neither set of cells contains a cell of an obstacle, the
//! solid meets no obstacle during the move. A path is a chain of such moves.
//! The last, unbounded move is tested against the shadow of the obstacles,
//! which holds every cell that has an obstacle cell further along the way.
//!
//! Only the part's leading cells need to be compared: those with no cell of
//! the part next to them on the side it moves toward. From a free position,
//! every cell a one-cell move newly enters is entered by a leading cell. And
//! a cell that is not leading has the same obstacles ahead of it as the next
//! cell of the part, which is itself free.
//!
//! This holds for every `m`: larger cells only make solids look bigger, so a
//! coarse lattice can reject a removable part but never accept a trapped
//! one. A path may pass from one lattice to another at positions the two
//! share. A linked part has no collision-free path at all, so none is found.
//!
//! # Limits
//!
//! Paths that need a rotation, or two parts moving at once, are not found;
//! nor are paths too narrow for the finest lattice that fits the memory and
//! work limits below. Each of these is a rejection.

use crate::bitvol::BitVol;
use crate::removal::DIRS;
use crate::solid::{Level, Solid};
use crate::{Inst, Shape};
use rayon::prelude::*;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// A way out in several straight moves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Path {
    /// The part's translation, in print voxels, where it stands and at every
    /// change of direction. Consecutive points differ along one axis.
    pub points: Vec<[i64; 3]>,
    /// Index into `DIRS` of the straight move that leaves the build.
    pub exit: usize,
}

impl Path {
    /// Straight moves, the last one included.
    pub fn moves(&self) -> usize {
        self.points.len()
    }
}

/// Lattice sizes, in cells. They bound the memory of one search to a few
/// tens of megabytes.
#[derive(Clone, Copy)]
struct Limits {
    /// The lattice tried first, which covers the whole build.
    first: i64,
    /// Largest lattice that covers the whole build.
    build: i64,
    /// Largest window around the part on finer lattices.
    window: i64,
}

const LIMITS: Limits = Limits { first: 1 << 20, build: 1 << 25, window: 1 << 23 };
/// Rows of cells one search may compare. A count, not a time, so the
/// verdict does not depend on the machine.
const SEARCH_WORK: u64 = 2_000_000_000;
/// The same for all searches of one verification together.
const TOTAL_WORK: u64 = 20_000_000_000;

/// Some of the moving part's cells.
struct Mover {
    vol: BitVol,
    /// The non-empty rows as (y, z).
    rows: Vec<(i64, i64)>,
}

impl Mover {
    fn new(vol: BitVol) -> Mover {
        let mut rows = Vec::new();
        for z in 0..vol.nz {
            for y in 0..vol.ny {
                let r = vol.row_index(y, z);
                if vol.d[r..r + vol.wpr].iter().any(|w| *w != 0) {
                    rows.push((y as i64, z as i64));
                }
            }
        }
        Mover { vol, rows }
    }

    /// The cells with no cell of `vol` next to them along `DIRS[d]`.
    fn leading(vol: &BitVol, d: usize) -> Mover {
        let (axis, positive) = DIRS[d];
        let mut behind = BitVol::new(vol.nx, vol.ny, vol.nz);
        behind.shift_or(vol, axis, if positive { -1 } else { 1 });
        for (b, v) in behind.d.iter_mut().zip(&vol.d) {
            *b = v & !*b;
        }
        Mover::new(behind)
    }
}

/// Positions as one integer: 21 bits per axis.
fn key(p: [i64; 3]) -> u64 {
    p.iter().fold(0, |k, x| k << 21 | (x + (1 << 20)) as u64)
}

/// Spreads `key` values over the hash table.
#[derive(Default)]
struct Mix(u64);

impl Hasher for Mix {
    fn write(&mut self, _: &[u8]) {
        unreachable!("only u64 keys are hashed")
    }
    fn write_u64(&mut self, k: u64) {
        let h = k.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        self.0 = h ^ (h >> 32);
    }
    fn finish(&self) -> u64 {
        self.0
    }
}

/// The obstacles on one lattice.
struct Lattice {
    m: i64,
    /// Region covered, in cells relative to the part's start.
    lo: [i64; 3],
    occ: BitVol,
    /// Per direction, the cells with an obstacle at or beyond them. Only if
    /// the region covers the whole build.
    shadows: Option<Vec<BitVol>>,
    /// All cells of the part, and the leading ones per direction.
    mover: Mover,
    leading: Vec<Mover>,
    /// Allowed positions (inclusive), in cells relative to the start.
    from: [i64; 3],
    to: [i64; 3],
    /// Visited position -> number of moves taken to reach it.
    seen: HashMap<u64, u32, BuildHasherDefault<Mix>>,
}

#[derive(Clone, Copy)]
struct Node {
    level: usize,
    p: [i64; 3],
    parent: u32,
    moves: u32,
}

/// 64 bits of row (y, z) starting at X = `off`; bits outside are zero.
#[inline]
fn fetch(v: &BitVol, row: usize, off: i64) -> u64 {
    let get = |i: i64| if i < 0 || i as usize >= v.wpr { 0 } else { v.d[row + i as usize] };
    let (w, s) = (off.div_euclid(64), off.rem_euclid(64) as u32);
    if s == 0 {
        get(w)
    } else {
        get(w) >> s | get(w + 1) << (64 - s)
    }
}

impl Lattice {
    /// Do the part's cells at position `p` meet an obstacle cell? With a
    /// direction, `p` was reached from the free position one cell before it.
    fn blocked(&self, p: [i64; 3], from: Option<usize>, work: &mut u64) -> bool {
        let mover = from.map_or(&self.mover, |d| &self.leading[d]);
        let a = &mover.vol;
        let ox = p[0] - self.lo[0];
        for &(ry, rz) in &mover.rows {
            let (y, z) = (ry + p[1] - self.lo[1], rz + p[2] - self.lo[2]);
            if y < 0 || z < 0 || y >= self.occ.ny as i64 || z >= self.occ.nz as i64 {
                continue;
            }
            *work += 1;
            let (ra, ro) = (a.row_index(ry as usize, rz as usize), self.occ.row_index(y as usize, z as usize));
            if (0..a.wpr).any(|i| a.d[ra + i] != 0 && a.d[ra + i] & fetch(&self.occ, ro, ox + i as i64 * 64) != 0) {
                return true;
            }
        }
        false
    }

    /// Does the part meet an obstacle when it leaves from the free position
    /// `p` along `DIRS[d]`?
    fn exit_blocked(&self, p: [i64; 3], d: usize, work: &mut u64) -> bool {
        let Some(shadows) = &self.shadows else { return true };
        let s = &shadows[d];
        let (axis, positive) = DIRS[d];
        let mover = &self.leading[d];
        let a = &mover.vol;
        let ox = p[0] - self.lo[0];
        let n = [s.nx as i64, s.ny as i64, s.nz as i64];
        // A cell short of the region still has the whole region ahead of it:
        // it is compared at the region's near side.
        let near = |c: i64, k: usize| if axis != k { c } else if positive { c.max(0) } else { c.min(n[k] - 1) };
        for &(ry, rz) in &mover.rows {
            let (y, z) = (near(ry + p[1] - self.lo[1], 1), near(rz + p[2] - self.lo[2], 2));
            if y < 0 || z < 0 || y >= n[1] || z >= n[2] {
                continue;
            }
            *work += 1;
            let (ra, rs) = (a.row_index(ry as usize, rz as usize), s.row_index(y as usize, z as usize));
            for i in 0..a.wpr {
                let w = a.d[ra + i];
                if w == 0 {
                    continue;
                }
                let off = ox + i as i64 * 64;
                if w & fetch(s, rs, off) != 0 {
                    return true;
                }
                if axis == 0 {
                    let (first, last) = (off + w.trailing_zeros() as i64, off + 63 - w.leading_zeros() as i64);
                    if positive && first < 0 && s.get(0, y as usize, z as usize) || !positive && last >= n[0] && s.get(s.nx - 1, y as usize, z as usize) {
                        return true;
                    }
                }
            }
        }
        false
    }
}

type MaskKey = (usize, i64, [i64; 3]);

/// Whole-part masks, shared by the searches of one verification. The key
/// holds the shape's address, so each entry keeps its shape alive.
#[derive(Default)]
struct Masks(Mutex<HashMap<MaskKey, (Arc<Shape>, Arc<BitVol>)>>);

/// A shape's solid moved by `phase` voxels, so that its cells of `m` voxels
/// are those of another part's lattice, and its extent in those cells.
fn phased(shape: &Shape, m: i64, phase: [i64; 3]) -> (Solid, Level) {
    let mut s = Solid { v: shape.solid.v.clone(), t: shape.solid.t.clone(), ext: shape.solid.ext };
    for a in 0..3 {
        s.v.iter_mut().for_each(|v| v[a] += phase[a] * shape.voxel_nm);
        s.ext[a] += phase[a] * shape.voxel_nm;
    }
    let level = Level::new(&s, shape.voxel_nm, m);
    (s, level)
}

impl Masks {
    fn whole(&self, shape: &Arc<Shape>, m: i64, phase: [i64; 3]) -> Arc<BitVol> {
        let key = (Arc::as_ptr(shape) as usize, m, phase);
        if let Some(v) = self.0.lock().unwrap().get(&key) {
            return v.1.clone();
        }
        let (s, l) = phased(shape, m, phase);
        let v = Arc::new(l.extract(&s, [0; 3], [l.dims[0] as usize, l.dims[1] as usize, l.dims[2] as usize]));
        let mut map = self.0.lock().unwrap();
        if map.len() >= 4096 {
            map.clear();
        }
        map.insert(key, (shape.clone(), v.clone()));
        v
    }
}

fn ceil_div(a: i64, b: i64) -> i64 {
    -(-a).div_euclid(b)
}

fn cells(lo: [i64; 3], hi: [i64; 3]) -> i64 {
    (0..3).fold(1i64, |n, k| n.saturating_mul((hi[k] - lo[k]).max(0)))
}

/// The box of present parts in cells of `m` voxels of part `me`'s lattice.
fn build_box(insts: &[Inst], present: &[bool], me: usize, m: i64) -> ([i64; 3], [i64; 3]) {
    let t = insts[me].t;
    let (mut lo, mut hi) = ([i64::MAX; 3], [i64::MIN; 3]);
    for (j, o) in insts.iter().enumerate() {
        if present[j] {
            for k in 0..3 {
                lo[k] = lo[k].min((o.lo()[k] - t[k]).div_euclid(m));
                hi[k] = hi[k].max(ceil_div(o.hi()[k] - t[k], m));
            }
        }
    }
    (lo, hi)
}

/// Set up the lattice of `m`-voxel cells around part `me`: over the whole
/// build if that is small enough, else over a window around the part.
/// `None` if the part itself is too large for a useful window.
fn lattice(insts: &[Inst], present: &[bool], me: usize, m: i64, limits: &Limits, masks: &Masks) -> Option<Lattice> {
    let a = &insts[me];
    let dims = a.shape.solid.dims(a.shape.voxel_nm * m);
    let (mut lo, mut hi) = build_box(insts, present, me, m);
    let whole = cells(lo, hi) <= limits.build;
    let (mut from, mut to) = ([0i64; 3], [0i64; 3]);
    if whole {
        for k in 0..3 {
            // from just outside on one side to just outside on the other
            from[k] = lo[k] - dims[k];
            to[k] = hi[k];
        }
    } else {
        let mut h = 0i64;
        while (0..3).fold(1i64, |n, k| n.saturating_mul(dims[k] + 2 * (h + 8))) <= limits.window {
            h += 8;
        }
        if h == 0 {
            return None;
        }
        for k in 0..3 {
            from[k] = -h;
            to[k] = h;
            // Cells the part can reach. The rest of the window is empty.
            lo[k] = lo[k].max(-h);
            hi[k] = hi[k].min(dims[k] + h);
        }
    }
    let n = [(hi[0] - lo[0]) as usize, (hi[1] - lo[1]) as usize, (hi[2] - lo[2]) as usize];
    let mut occ = BitVol::new(n[0], n[1], n[2]);
    for (j, o) in insts.iter().enumerate() {
        if !present[j] || j == me {
            continue;
        }
        let rel = [o.t[0] - a.t[0], o.t[1] - a.t[1], o.t[2] - a.t[2]];
        let c = rel.map(|r| r.div_euclid(m));
        let phase = rel.map(|r| r.rem_euclid(m));
        // Its cells that lie in the region, as a box in its own cells.
        let (mut l, mut h) = ([0i64; 3], [0i64; 3]);
        for k in 0..3 {
            l[k] = (lo[k] - c[k]).max(0);
            h[k] = (hi[k] - c[k]).min(ceil_div(phase[k] + o.dims[k], m));
        }
        if (0..3).any(|k| h[k] <= l[k]) {
            continue;
        }
        let (v, l) = if whole {
            (masks.whole(&o.shape, m, phase), [0; 3])
        } else {
            let (s, level) = phased(&o.shape, m, phase);
            (Arc::new(level.extract(&s, l, [(h[0] - l[0]) as usize, (h[1] - l[1]) as usize, (h[2] - l[2]) as usize])), l)
        };
        let at = [c[0] + l[0] - lo[0], c[1] + l[1] - lo[1], c[2] + l[2] - lo[2]];
        for z in 0..v.nz {
            for y in 0..v.ny {
                let r = v.row_index(y, z);
                for i in 0..v.wpr {
                    if v.d[r + i] != 0 {
                        occ.or_word((at[1] + y as i64) as usize, (at[2] + z as i64) as usize, at[0] + i as i64 * 64, v.d[r + i]);
                    }
                }
            }
        }
    }
    let shadows = whole.then(|| DIRS.iter().map(|&(axis, positive)| occ.shadow(axis, positive, false)).collect());
    let vol = if whole {
        (*masks.whole(&a.shape, m, [0; 3])).clone()
    } else {
        let (s, level) = phased(&a.shape, m, [0; 3]);
        level.extract(&s, [0; 3], [dims[0] as usize, dims[1] as usize, dims[2] as usize])
    };
    let leading = (0..DIRS.len()).map(|d| Mover::leading(&vol, d)).collect();
    Some(Lattice { m, lo, occ, shadows, mover: Mover::new(vol), leading, from, to, seen: HashMap::default() })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Any way out; visits every reachable position once.
    Flood,
    /// The way with the fewest straight moves, up to a limit. (Across
    /// several lattices, few moves but not provably the fewest.)
    FewestMoves(u32),
}

struct Search<'a> {
    levels: Vec<Lattice>,
    nodes: Vec<Node>,
    /// Per level, nodes waiting to be expanded.
    queue: Vec<std::collections::VecDeque<u32>>,
    mode: Mode,
    work: u64,
    cancel: Option<&'a AtomicBool>,
}

impl Search<'_> {
    fn stop(&self) -> bool {
        self.work > SEARCH_WORK || self.cancel.map(|c| c.load(Ordering::Relaxed)).unwrap_or(false)
    }

    /// Record a collision-free position. Returns the exit if it has one.
    fn visit(&mut self, level: usize, p: [i64; 3], parent: u32, moves: u32) -> Option<(u32, usize)> {
        let id = self.nodes.len() as u32;
        self.nodes.push(Node { level, p, parent, moves });
        self.levels[level].seen.insert(key(p), moves);
        self.queue[level].push_back(id);
        for d in 0..DIRS.len() {
            if !self.levels[level].exit_blocked(p, d, &mut self.work) {
                return Some((id, d));
            }
        }
        // The same position on a coarser lattice, where moves are longer.
        let m = self.levels[level].m;
        for c in 0..level {
            let l = &self.levels[c];
            if (0..3).any(|k| p[k] * m % l.m != 0) {
                continue;
            }
            let q = p.map(|x| x * m / l.m);
            if (0..3).any(|k| q[k] < l.from[k] || q[k] > l.to[k]) || l.seen.contains_key(&key(q)) || l.blocked(q, None, &mut self.work) {
                continue;
            }
            return self.visit(c, q, id, moves);
        }
        None
    }

    /// Explore everything reachable from the part's position on the newest
    /// lattice, moving over to coarser ones where possible.
    fn run(&mut self) -> Option<(u32, usize)> {
        let level = self.levels.len() - 1;
        if self.levels[level].blocked([0; 3], None, &mut self.work) {
            return None; // the cells are too coarse to tell the parts apart
        }
        if !self.levels[level].seen.contains_key(&key([0; 3])) {
            let hit = self.visit(level, [0; 3], u32::MAX, 0);
            if hit.is_some() {
                return hit;
            }
        }
        while let Some(li) = (0..self.queue.len()).find(|&q| !self.queue[q].is_empty()) {
            if self.stop() {
                return None;
            }
            let id = self.queue[li].pop_front().unwrap();
            let node = self.nodes[id as usize];
            if matches!(self.mode, Mode::FewestMoves(max) if node.moves + 1 >= max) {
                continue; // no move left but the one that leaves
            }
            let flood = self.mode == Mode::Flood;
            for (d, (axis, positive)) in DIRS.into_iter().enumerate() {
                let mut p = node.p;
                loop {
                    p[axis] += if positive { 1 } else { -1 };
                    let l = &self.levels[li];
                    if p[axis] < l.from[axis] || p[axis] > l.to[axis] {
                        break;
                    }
                    match l.seen.get(&key(p)) {
                        // Reached earlier in fewer moves: the slide goes on
                        // from there.
                        Some(&k) if flood || k <= node.moves => break,
                        Some(_) => continue,
                        None => {}
                    }
                    if l.blocked(p, Some(d), &mut self.work) {
                        break;
                    }
                    let hit = self.visit(li, p, id, node.moves + 1);
                    if hit.is_some() {
                        return hit;
                    }
                    if flood {
                        break; // the neighbour continues from here itself
                    }
                }
            }
        }
        None
    }

    fn path(&self, (id, exit): (u32, usize), t: [i64; 3]) -> Path {
        let mut points: Vec<[i64; 3]> = Vec::new();
        let mut at = id;
        while at != u32::MAX {
            let n = self.nodes[at as usize];
            let m = self.levels[n.level].m;
            let p = [t[0] + n.p[0] * m, t[1] + n.p[1] * m, t[2] + n.p[2] * m];
            if points.last() != Some(&p) {
                points.push(p);
            }
            at = n.parent;
        }
        points.reverse();
        // Join moves that continue in the same direction.
        let dir = |a: [i64; 3], b: [i64; 3]| [(b[0] - a[0]).signum(), (b[1] - a[1]).signum(), (b[2] - a[2]).signum()];
        let mut out: Vec<[i64; 3]> = Vec::new();
        for p in points {
            let n = out.len();
            if n >= 2 && dir(out[n - 2], out[n - 1]) == dir(out[n - 1], p) {
                out[n - 1] = p;
            } else {
                out.push(p);
            }
        }
        Path { points: out, exit }
    }
}

fn gcd(a: i64, b: i64) -> i64 {
    if b == 0 {
        a.abs()
    } else {
        gcd(b, a % b)
    }
}

/// Cell sizes to try for part `me`. First one that covers the whole build
/// cheaply. Then sizes that divide the distances between parts: solids
/// placed on a common lattice are seen without rounding on it, which
/// matters in tight channels. Those two groups are the first list; the
/// second is successive halvings, down to one print voxel.
fn cell_sizes(insts: &[Inst], present: &[bool], stuck: &[usize], me: usize, limits: &Limits) -> (Vec<i64>, Vec<i64>) {
    let count = |m: i64| {
        let (lo, hi) = build_box(insts, present, me, m);
        cells(lo, hi)
    };
    let mut first = 1i64;
    while count(first) > limits.first {
        first *= 2;
    }
    let mut g = 0i64;
    let t = insts[me].t;
    for (j, o) in insts.iter().enumerate() {
        if present[j] {
            g = gcd(g, o.t[0] - t[0]);
            g = gcd(g, o.t[1] - t[1]);
        }
    }
    for &j in stuck {
        g = gcd(g, insts[j].t[2] - t[2]);
    }
    let mut a = vec![first];
    if g > 0 {
        let mut shared: Vec<i64> = (1..).take_while(|d| d * d <= g).filter(|d| g % d == 0).flat_map(|d| [d, g / d]).filter(|&m| m != first && count(m) <= limits.build && count(m) >= limits.first / 32).collect();
        shared.sort_unstable_by(|x, y| y.cmp(x));
        shared.dedup();
        shared.truncate(12);
        a.extend(shared);
    }
    let mut b = Vec::new();
    let mut m = first / 2;
    while m >= 1 {
        if !a.contains(&m) {
            b.push(m);
        }
        m /= 2;
    }
    (a, b)
}

struct Outcome {
    path: Option<Path>,
    work: u64,
    /// Every position the part can reach was seen; there is no way out.
    proven: bool,
}

/// Search for a way out for part `me` with the other present parts as
/// obstacles, on lattices of the given cell sizes in turn. With `linked` the
/// sizes run from coarse to fine and a finer search hands over to the
/// coarser ones; without, each is searched on its own.
#[allow(clippy::too_many_arguments)]
fn find(insts: &[Inst], present: &[bool], me: usize, sizes: &[i64], linked: bool, mode: Mode, limits: &Limits, masks: &Masks, cancel: Option<&AtomicBool>) -> Outcome {
    let mut s = Search { levels: Vec::new(), nodes: Vec::new(), queue: Vec::new(), mode, work: 0, cancel };
    let mut proven = false;
    for &m in sizes {
        if !linked {
            s.levels.clear();
            s.nodes.clear();
            s.queue.clear();
        }
        let Some(l) = lattice(insts, present, me, m, limits, masks) else { break };
        s.work += (l.occ.d.len() * 8) as u64;
        s.levels.push(l);
        s.queue.push(Default::default());
        if let Some(hit) = s.run() {
            return Outcome { path: Some(s.path(hit, insts[me].t)), work: s.work, proven };
        }
        if s.stop() {
            break;
        }
        // One-voxel cells are exact: nothing finer is left to try.
        proven |= m == 1 && matches!(mode, Mode::Flood) && s.levels.last().unwrap().shadows.is_some();
    }
    Outcome { path: None, work: s.work, proven }
}

/// A part known to have a way out.
struct Way {
    path: Path,
    /// Cell size `path` was found with, or `None` if it took several.
    cell: Option<i64>,
    /// The number of moves known not to be enough. `None` once `path` is one
    /// with the fewest moves.
    too_few: Option<u32>,
}

/// Searches for the parts left over by the straight-line test.
#[derive(Default)]
pub struct Finder {
    /// Taking parts out only removes obstacles, so a way stays valid until
    /// it is used.
    ways: HashMap<usize, Way>,
    masks: Masks,
    work: u64,
}

impl Finder {
    /// One part among the `present` ones that can leave in several straight
    /// moves: of the parts for which a way was found, the one needing the
    /// fewest moves, and of those the smallest (it is the part inside that
    /// moves, not the one around it).
    pub fn next(&mut self, insts: &[Inst], present: &[bool], cancel: Option<&AtomicBool>) -> Option<(usize, Path)> {
        let stuck: Vec<usize> = (0..insts.len()).filter(|i| present[*i]).collect();
        // Which parts can get out at all? Ways found earlier are used up
        // before anything is searched again.
        if self.ways.is_empty() {
            self.flood(insts, present, &stuck, cancel);
        }
        // Of those, the one with the shortest way: few moves for every part
        // before more moves for any.
        let mut pick = None;
        for max_moves in [2, 3, 4, u32::MAX] {
            let mut todo: Vec<usize> = self.ways.iter().filter(|(_, w)| w.too_few.is_some_and(|n| n < max_moves)).map(|(i, _)| *i).collect();
            todo.sort_unstable();
            let found: Vec<(usize, Outcome)> = todo.par_iter().map(|&i| (i, self.shorten(insts, present, &stuck, i, &self.ways[&i], max_moves, cancel))).collect();
            for (i, o) in found {
                self.work += o.work;
                let w = self.ways.get_mut(&i).unwrap();
                w.too_few = match o.path {
                    Some(p) => {
                        w.path = p;
                        None
                    }
                    // Out of work: the flood's own path has to do.
                    None if max_moves == u32::MAX => None,
                    None => Some(max_moves),
                };
            }
            let size = |i: usize| insts[i].dims.iter().product::<i64>();
            pick = self.ways.iter().filter(|(_, w)| w.too_few.is_none() && w.path.moves() <= max_moves as usize).map(|(i, w)| (w.path.moves(), size(*i), *i)).min();
            if pick.is_some() || cancel.map(|c| c.load(Ordering::Relaxed)).unwrap_or(false) {
                break;
            }
        }
        let (moves, _, i) = pick?;
        let way = self.ways.remove(&i).unwrap();
        // Parts that left since it was found may have opened a shorter one.
        let shorter = if moves > 2 { self.shorten(insts, present, &stuck, i, &way, moves as u32 - 1, cancel).path } else { None };
        Some((i, shorter.unwrap_or(way.path)))
    }

    /// Fill `ways`, one cell size after the other for all parts together,
    /// until some part has one.
    fn flood(&mut self, insts: &[Inst], present: &[bool], stuck: &[usize], cancel: Option<&AtomicBool>) {
        let mut open: Vec<(usize, Vec<i64>, Vec<i64>)> = stuck
            .iter()
            .map(|&i| {
                let (coarse, finer) = cell_sizes(insts, present, stuck, i, &LIMITS);
                (i, coarse, finer)
            })
            .collect();
        let rounds = open.iter().map(|o| o.1.len()).max().unwrap_or(0);
        for n in 0..=rounds {
            // Last, all sizes together, down to a single voxel where the
            // part is small enough.
            let last = n == rounds;
            let found: Vec<(usize, Option<i64>, Outcome)> = open
                .par_iter()
                .filter_map(|(i, coarse, finer)| {
                    let mut sizes: Vec<i64> = if last { coarse.iter().chain(finer).copied().collect() } else { vec![*coarse.get(n)?] };
                    sizes.sort_unstable_by(|x, y| y.cmp(x));
                    let cell = (!last).then(|| sizes[0]);
                    Some((*i, cell, find(insts, present, *i, &sizes, last, Mode::Flood, &LIMITS, &self.masks, cancel)))
                })
                .collect();
            for (i, cell, o) in found {
                self.work += o.work;
                if o.proven {
                    open.retain(|x| x.0 != i);
                }
                if let Some(path) = o.path {
                    self.ways.insert(i, Way { path, cell, too_few: Some(1) });
                }
            }
            if !self.ways.is_empty() || self.work >= TOTAL_WORK || cancel.map(|c| c.load(Ordering::Relaxed)).unwrap_or(false) {
                return;
            }
        }
    }

    /// Look for a way of at most `max_moves` moves, on cells no finer than
    /// those that gave the known one.
    #[allow(clippy::too_many_arguments)]
    fn shorten(&self, insts: &[Inst], present: &[bool], stuck: &[usize], i: usize, way: &Way, max_moves: u32, cancel: Option<&AtomicBool>) -> Outcome {
        let (mut sizes, finer) = cell_sizes(insts, present, stuck, i, &LIMITS);
        match way.cell {
            Some(m) => {
                sizes.retain(|s| *s > m);
                sizes.push(m);
            }
            None => sizes.extend(finer),
        }
        sizes.sort_unstable_by(|x, y| y.cmp(x));
        find(insts, present, i, &sizes, way.cell.is_none(), Mode::FewestMoves(max_moves), &LIMITS, &self.masks, cancel)
    }

    /// Forget a part that left in a straight line.
    pub fn gone(&mut self, i: usize) {
        self.ways.remove(&i);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pn_model::Mesh;
    use std::collections::HashSet;

    type Cells = HashSet<[i64; 3]>;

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

    /// A box mesh of the given size in voxels of 100 µm.
    fn add_box(m: &mut Mesh, lo: [i64; 3], hi: [i64; 3]) {
        let b = m.vertices.len() as u32;
        for c in 0..8 {
            m.vertices.push([0, 1, 2].map(|k| (if c >> k & 1 == 1 { hi[k] } else { lo[k] } * 100_000) as i32));
        }
        for t in [[0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4], [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5]] {
            m.triangles.push(t.map(|i| i + b));
        }
    }

    /// A part made of boxes given in voxels, placed where they say.
    fn part(boxes: &[([i64; 3], [i64; 3])]) -> Inst {
        let mut m = Mesh { vertices: vec![], triangles: vec![] };
        let mut t = [i64::MAX; 3];
        for (lo, hi) in boxes {
            for k in 0..3 {
                t[k] = t[k].min(lo[k]);
            }
            add_box(&mut m, *lo, *hi);
        }
        let shape = Arc::new(Shape::new(&m, 0, 100_000));
        let dims = shape.solid.dims(100_000);
        Inst { part: 0, copy: 0, shape, t, dims }
    }

    fn voxels(i: &Inst) -> Vec<[i64; 3]> {
        let mut out = Vec::new();
        i.cells(1, [0; 3], i.dims.map(|d| d as usize)).for_each_set(|x, y, z| out.push([x as i64, y as i64, z as i64]));
        out
    }

    /// Walk a path one voxel at a time at print resolution.
    fn replay(insts: &[Inst], me: usize, path: &Path) {
        let mine = voxels(&insts[me]);
        let mut other = Cells::new();
        let (mut lo, mut hi) = ([i64::MAX; 3], [i64::MIN; 3]);
        for (j, o) in insts.iter().enumerate().filter(|(j, _)| *j != me) {
            let _ = j;
            other.extend(voxels(o).iter().map(|v| [0, 1, 2].map(|k| v[k] + o.t[k])));
            for k in 0..3 {
                lo[k] = lo[k].min(o.lo()[k]);
                hi[k] = hi[k].max(o.hi()[k]);
            }
        }
        let clear = |p: [i64; 3]| !mine.iter().any(|v| other.contains(&[0, 1, 2].map(|k| v[k] + p[k])));
        let mut p = path.points[0];
        assert_eq!(p, insts[me].t);
        assert!(clear(p));
        for q in &path.points[1..] {
            assert_eq!((0..3).filter(|&k| p[k] != q[k]).count(), 1, "a move follows one axis: {path:?}");
            while p != *q {
                for k in 0..3 {
                    p[k] += (q[k] - p[k]).signum();
                }
                assert!(clear(p), "collision at {p:?} on {path:?}");
            }
        }
        let (axis, positive) = DIRS[path.exit];
        while p[axis] < hi[axis] && p[axis] + insts[me].dims[axis] > lo[axis] {
            p[axis] += if positive { 1 } else { -1 };
            assert!(clear(p), "collision at {p:?} leaving on {path:?}");
        }
    }

    /// A box with a slab of a lip over most of its opening, off the coarse
    /// lattice, and a block inside that must go sideways and then up.
    fn random_scene(r: &mut Rng) -> Vec<Inst> {
        let s = [r.range(20, 34), r.range(20, 34), r.range(14, 26)];
        let w = r.range(1, 3);
        let mut b = vec![
            ([0, 0, 0], [s[0], s[1], w]),
            ([0, 0, 0], [w, s[1], s[2]]),
            ([s[0] - w, 0, 0], [s[0], s[1], s[2]]),
            ([0, 0, 0], [s[0], w, s[2]]),
            ([0, s[1] - w, 0], [s[0], s[1], s[2]]),
        ];
        // Leave a slot open in the lid, sometimes too narrow.
        let a = r.range(w, s[0] - w - 4);
        let e = (a + r.range(3, 14)).min(s[0]);
        b.push(([0, 0, s[2] - w], [a, s[1], s[2]]));
        if e < s[0] {
            b.push(([e, 0, s[2] - w], [s[0], s[1], s[2]]));
        }
        if r.range(0, 1) == 1 {
            // a shelf half way up
            let z = r.range(s[2] / 2, s[2] - w - 1);
            let x = r.range(w, s[0] - w);
            b.push(([0, 0, z], [x, s[1], z + 1]));
        }
        let d = [r.range(3, 9), r.range(3, 9), r.range(2, 6)];
        let p = [0, 1, 2].map(|k| r.range(w, (s[k] - w - d[k]).max(w)));
        let shift = [0, 1, 2].map(|_| r.range(0, 50));
        let at = |(lo, hi): &([i64; 3], [i64; 3])| ([0, 1, 2].map(|k| lo[k] + shift[k]), [0, 1, 2].map(|k| hi[k] + shift[k]));
        let inner = (p, [0, 1, 2].map(|k| p[k] + d[k]));
        vec![part(&b.iter().map(at).collect::<Vec<_>>()), part(&[at(&inner)])]
    }

    #[test]
    fn paths_on_every_kind_of_lattice_replay_without_collision() {
        let mut r = Rng(0x9e37_79b9_0000_0011);
        let masks = Masks::default();
        let wide = LIMITS;
        // Forces windows on everything finer than 4 voxels.
        let tight = Limits { first: 1 << 9, build: 1 << 10, window: 40 * 40 * 40 };
        let mut found = [0usize; 6];
        for _ in 0..60 {
            let insts = random_scene(&mut r);
            let overlap = crate::spacing::pair_hits(&insts[0], &insts[1], crate::spacing::Element { overlap: true, lin: 0, diag: 0 });
            if overlap {
                continue;
            }
            let runs: [(&[i64], bool, &Limits); 6] = [(&[1], false, &wide), (&[2], false, &wide), (&[3], false, &wide), (&[5], false, &wide), (&[8, 4, 2, 1], true, &tight), (&[6, 2, 1], true, &tight)];
            let mut exact = false;
            for (n, (sizes, linked, limits)) in runs.into_iter().enumerate() {
                let p = find(&insts, &[true, true], 1, sizes, linked, if n % 2 == 0 { Mode::Flood } else { Mode::FewestMoves(u32::MAX) }, limits, &masks, None).path;
                if let Some(p) = &p {
                    replay(&insts, 1, p);
                    found[n] += 1;
                }
                if n == 0 {
                    exact = p.is_some();
                }
                assert!(exact || p.is_none(), "coarse cells {sizes:?} accepted what one-voxel cells reject");
            }
        }
        assert!(found[0] > 15 && found[0] < 50, "{found:?}");
        assert!(found[1] > 5 && found[2] > 2 && found[4] > 10 && found[5] > 10, "{found:?}");
    }
}
