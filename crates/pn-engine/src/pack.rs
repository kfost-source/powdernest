//! The true-shape packer.
//!
//! Search runs on the packing grid: cubic cells of `k` print voxels. Each
//! part orientation is a conservative cell mask (every cell its solid
//! touches). A placement is found with two FFT correlations (after Cui et
//! al., SIGGRAPH 2023, §3.1): the mask against the keep-out grid gives every
//! collision-free position at once, and the mask against a distance field
//! scores how snugly each position fits; a cubic height term keeps the build
//! low. FFT output only proposes: the chosen position is confirmed with an
//! exact integer overlap test.
//!
//! Removability is built in. A part is only placed where it can leave in a
//! straight line along some axis past everything already placed, so the
//! reverse of the placement order is always a valid disassembly order.
//!
//! After a first largest-first construction, a large-neighbourhood search
//! repeatedly lifts out the parts that set the build height (plus anything
//! unplaced) and re-inserts them in a perturbed order. A round is kept only
//! if it improves the objective. The search stops when it stalls.

#[path = "multistep.rs"]
mod multistep;

use crate::bits::Bits3;
use crate::fft::{good_size, Fft3};
use crate::grid_choice::FloorGoal;
use crate::local::{Fields, Scan, Score, Shape};
use crate::pipeline::{Control, PackResult, Stage, StopReason};
use crate::prep::Prepared;
use crate::rule::{CoarseElement, LinearDiagonalRule, SpacingRule};
use crate::shapes::{rotated_extent, voxel_dims};
use pn_model::{Job, Layout, Params, Placement, UnplacedPart, UnplacedReason};
use rayon::prelude::*;
use rustfft::num_complex::Complex32;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicU32;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

#[cfg(test)]
mod direct_tests;

/// The packing grid: cell `c` covers print voxels
/// `origin + c·k .. origin + (c+1)·k` along each axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    pub k: i64,
    pub cell_nm: i64,
    /// First usable voxel (the wall margin).
    pub origin: i64,
    pub g: [usize; 3],
}

pub fn choose_geometry(params: &Params) -> Geometry {
    let grid = params.grid();
    let m = params.wall_margin_voxels as i64;
    let u = [grid.dims[0] as i64 - 2 * m, grid.dims[1] as i64 - 2 * m, grid.dims[2] as i64 - 2 * m];
    let target = params.tuning.packing_cells_target.max(1000) as f64;
    let total = u[0] as f64 * u[1] as f64 * u[2] as f64;
    let mut k = ((total / target).cbrt().ceil() as i64).max(1);
    k = k.min(u[0].min(u[1]).min(u[2]).max(1));
    while k > 1 && ((u[0] / (k - 1)) as f64 * (u[1] / (k - 1)) as f64 * (u[2] / (k - 1)) as f64) <= target {
        k -= 1;
    }
    // A cell size with only small prime factors gives the refinement stage
    // a gentle chain of nested levels (k/2, k/4, … 1).
    let kmax = u[0].min(u[1]).min(u[2]).max(1);
    k = (good_size(k as usize) as i64).min(kmax);
    if params.tuning.gap_aware_cells {
        // Among cell sizes up to 30% coarser, take the one whose keep-out
        // radius overshoots the gap least: ceil(gap / k) * k - gap.
        let gap = params.gap_linear_voxels.max(params.gap_diagonal_voxels) as i64;
        let waste = |k: i64| if gap == 0 { 0 } else { ((gap - 1) / k + 1) * k - gap };
        let mut best = k;
        let mut c = k;
        while c <= (k * 13 + 9) / 10 && c <= kmax {
            if good_size(c as usize) as i64 == c && waste(c) < waste(best) {
                best = c;
            }
            c += 1;
        }
        k = best;
    }
    Geometry { k, cell_nm: k * grid.voxel_nm, origin: m, g: [(u[0] / k).max(1) as usize, (u[1] / k).max(1) as usize, (u[2] / k).max(1) as usize] }
}

/// Memory the packing grids and FFT buffers need, in bytes.
pub fn estimate_grid_bytes(job: &Job, params: &Params) -> u64 {
    if use_direct(job, params) {
        let g = choose_geometry(&plan_direct(job, params)).g;
        // state (keep-out u16, occupancy) and search fields
        return ((g[0] * g[1] * g[2]) as f64 * (3.0 + Fields::BYTES_PER_CELL)) as u64;
    }
    let geo = choose_geometry(params);
    let n = (good_size(geo.g[0]) * good_size(geo.g[1]) * good_size(geo.g[2])) as u64;
    let threads = params.threads.unwrap_or(8) as u64;
    // state (keep-out u16, occupancy, two snapshots), grid spectra and
    // fields (4 × 4n), per-thread correlation buffers (16n), mask spectra cache
    n * (3 * 3 + 16) + threads * n * 16 + ((params.tuning.spectrum_cache_mb as u64) << 20)
}


/// One orientation of one part on the packing grid.
pub struct CPart {
    pub rot: u16,
    pub dims: [usize; 3],
    pub mask: Arc<Bits3>,
    pub ncells: u32,
    /// The mask dilated by the keep-out element, on a grid padded by `r`
    /// cells on every side.
    pub dil: Bits3,
    pub r: usize,
    /// Per axis: for every line of cells along that axis that the mask
    /// touches, (first perpendicular coordinate, second, lowest cell,
    /// highest cell). Perpendicular coordinates are (y,z), (x,z), (x,y).
    pub lines: [Vec<[u16; 4]>; 3],
    pub digest: u64,
    /// Prepared for the direct search, when the job uses it.
    pub shape: Option<crate::local::Shape>,
    /// Leading cells per direction, built when a multi-step exit is sought.
    lead: OnceLock<[Vec<[u16; 3]>; 6]>,
}

fn dilate(mask: &Bits3, elem: &CoarseElement) -> (Bits3, usize) {
    let r = elem.reach() as usize;
    let pd = [mask.dims[0] + 2 * r, mask.dims[1] + 2 * r, mask.dims[2] + 2 * r];
    let ri = r as isize;
    let mut pad = Bits3::new(pd);
    pad.or_from(mask, [ri, ri, ri]);
    let unit = |a: usize, d: isize| {
        let mut o = [0isize; 3];
        o[a] = d;
        o
    };
    match elem {
        CoarseElement::CubeCross { cube, cross } => {
            let mut out = pad.clone();
            for a in 0..3 {
                let tmp = out.clone();
                for d in 1..=*cube as isize {
                    out.or_from(&tmp, unit(a, d));
                    out.or_from(&tmp, unit(a, -d));
                }
            }
            for a in 0..3 {
                for d in (*cube as isize + 1)..=*cross as isize {
                    out.or_from(&pad, unit(a, d));
                    out.or_from(&pad, unit(a, -d));
                }
            }
            (out, r)
        }
        CoarseElement::Offsets(list) => {
            let mut out = Bits3::new(pd);
            for o in list {
                out.or_from(&pad, [o[0] as isize, o[1] as isize, o[2] as isize]);
            }
            (out, r)
        }
    }
}

impl CPart {
    fn new(rot: u16, mask: Arc<Bits3>, elem: &CoarseElement) -> CPart {
        let dims = mask.dims;
        let (dil, r) = dilate(&mask, elem);
        let mut lines: [Vec<[u16; 4]>; 3] = [Vec::new(), Vec::new(), Vec::new()];
        for axis in 0..3 {
            let (u, w) = match axis {
                0 => (1, 2),
                1 => (0, 2),
                _ => (0, 1),
            };
            let mut lo = vec![u16::MAX; dims[u] * dims[w]];
            let mut hi = vec![0u16; dims[u] * dims[w]];
            mask.for_each(|x, y, z| {
                let p = [x, y, z];
                let i = p[w] * dims[u] + p[u];
                lo[i] = lo[i].min(p[axis] as u16);
                hi[i] = hi[i].max(p[axis] as u16);
            });
            for c2 in 0..dims[w] {
                for c1 in 0..dims[u] {
                    let i = c2 * dims[u] + c1;
                    if lo[i] != u16::MAX {
                        lines[axis].push([c1 as u16, c2 as u16, lo[i], hi[i]]);
                    }
                }
            }
        }
        CPart { rot, dims, ncells: mask.count() as u32, digest: mask.digest(), mask, dil, r, lines, shape: None, lead: OnceLock::new() }
    }

    fn leading(&self) -> &[Vec<[u16; 3]>; 6] {
        self.lead.get_or_init(|| multistep::leading_cells(&self.mask))
    }
}

#[derive(Clone)]
struct Placed {
    inst: u32,
    cp: Arc<CPart>,
    q: [u16; 3],
    /// Escape direction found when the part was placed, or
    /// `multistep::MULTI` when it needs the several moves in `way`.
    esc: u8,
    way: Option<Arc<multistep::Way>>,
}

#[derive(Clone)]
struct State {
    g: [usize; 3],
    /// Number of placed parts whose keep-out zone covers each cell.
    keep: Vec<u16>,
    occ: Vec<u8>,
    /// Highest / lowest occupied cell on every line along each axis
    /// (-1 / i16::MAX when the line is empty).
    lmax: [Vec<i16>; 3],
    lmin: [Vec<i16>; 3],
    placed: Vec<Placed>,
    /// Fields of the direct search, built when first needed.
    fields: Option<Box<crate::local::Fields>>,
}

impl State {
    fn new(g: [usize; 3]) -> State {
        let n = g[0] * g[1] * g[2];
        let ln = [g[1] * g[2], g[0] * g[2], g[0] * g[1]];
        State {
            g,
            keep: vec![0; n],
            occ: vec![0; n],
            lmax: [vec![-1; ln[0]], vec![-1; ln[1]], vec![-1; ln[2]]],
            lmin: [vec![i16::MAX; ln[0]], vec![i16::MAX; ln[1]], vec![i16::MAX; ln[2]]],
            placed: Vec::new(),
            fields: None,
        }
    }

    /// Back to an empty grid, keeping the memory.
    fn clear(&mut self) {
        self.keep.fill(0);
        self.occ.fill(0);
        self.lmax.iter_mut().for_each(|l| l.fill(-1));
        self.lmin.iter_mut().for_each(|l| l.fill(i16::MAX));
        self.placed.clear();
        self.fields = None;
    }

    #[inline]
    fn idx(&self, x: usize, y: usize, z: usize) -> usize {
        (z * self.g[1] + y) * self.g[0] + x
    }

    /// Index of the line along `axis` through perpendicular coordinates
    /// (c1, c2), and the stride between consecutive cells on it.
    #[inline]
    fn line(&self, axis: usize, c1: usize, c2: usize) -> usize {
        match axis {
            0 => c2 * self.g[1] + c1, // (y, z)
            1 => c2 * self.g[0] + c1, // (x, z)
            _ => c2 * self.g[0] + c1, // (x, y)
        }
    }

    fn height(&self) -> usize {
        self.placed.iter().map(|p| p.q[2] as usize + p.cp.dims[2]).max().unwrap_or(0)
    }

    fn keep_update(&mut self, cp: &CPart, q: [u16; 3], add: bool) {
        let r = cp.r as isize;
        let g = self.g;
        let (qx, qy, qz) = (q[0] as isize - r, q[1] as isize - r, q[2] as isize - r);
        let keep = &mut self.keep;
        cp.dil.for_each(|x, y, z| {
            let (gx, gy, gz) = (qx + x as isize, qy + y as isize, qz + z as isize);
            if gx >= 0 && gy >= 0 && gz >= 0 && (gx as usize) < g[0] && (gy as usize) < g[1] && (gz as usize) < g[2] {
                let i = (gz as usize * g[1] + gy as usize) * g[0] + gx as usize;
                if add {
                    keep[i] += 1;
                } else {
                    keep[i] -= 1;
                }
            }
        });
    }

    fn place(&mut self, inst: u32, cp: &Arc<CPart>, q: [u16; 3], esc: u8) {
        self.keep_update(cp, q, true);
        let g = self.g;
        let occ = &mut self.occ;
        cp.mask.for_each(|x, y, z| {
            occ[((q[2] as usize + z) * g[1] + q[1] as usize + y) * g[0] + q[0] as usize + x] = 1;
        });
        for axis in 0..3 {
            let (u, w) = match axis {
                0 => (1, 2),
                1 => (0, 2),
                _ => (0, 1),
            };
            for l in &cp.lines[axis] {
                let li = self.line(axis, q[u] as usize + l[0] as usize, q[w] as usize + l[1] as usize);
                self.lmax[axis][li] = self.lmax[axis][li].max((q[axis] + l[3]) as i16);
                self.lmin[axis][li] = self.lmin[axis][li].min((q[axis] + l[2]) as i16);
            }
        }
        if let Some(f) = &mut self.fields {
            f.add(&cp.mask, &cp.dil, cp.r, q);
        }
        self.placed.push(Placed { inst, cp: cp.clone(), q, esc, way: None });
    }

    fn place_exit(&mut self, inst: u32, cp: &Arc<CPart>, q: [u16; 3], exit: Exit) {
        match exit {
            Exit::Straight(esc) => self.place(inst, cp, q, esc),
            Exit::Multi(way) => {
                self.place(inst, cp, q, multistep::MULTI);
                self.placed.last_mut().unwrap().way = Some(Arc::new(way));
            }
        }
    }

    /// Remove the placed part at position `pi` in the placement list.
    fn remove(&mut self, pi: usize) -> Placed {
        self.fields = None;
        let p = self.placed.remove(pi);
        self.keep_update(&p.cp, p.q, false);
        let g = self.g;
        let q = p.q;
        {
            let occ = &mut self.occ;
            p.cp.mask.for_each(|x, y, z| {
                occ[((q[2] as usize + z) * g[1] + q[1] as usize + y) * g[0] + q[0] as usize + x] = 0;
            });
        }
        for axis in 0..3 {
            let (u, w) = match axis {
                0 => (1, 2),
                1 => (0, 2),
                _ => (0, 1),
            };
            let stride = match axis {
                0 => 1,
                1 => g[0],
                _ => g[0] * g[1],
            };
            for l in &p.cp.lines[axis] {
                let (c1, c2) = (q[u] as usize + l[0] as usize, q[w] as usize + l[1] as usize);
                let li = self.line(axis, c1, c2);
                let mut pos = [0usize; 3];
                pos[u] = c1;
                pos[w] = c2;
                let base = self.idx(pos[0], pos[1], pos[2]);
                let (mut mx, mut mn) = (-1i16, i16::MAX);
                for t in 0..g[axis] {
                    if self.occ[base + t * stride] != 0 {
                        mx = t as i16;
                        if mn == i16::MAX {
                            mn = t as i16;
                        }
                    }
                }
                self.lmax[axis][li] = mx;
                self.lmin[axis][li] = mn;
            }
        }
        p
    }

    /// Exact: the mask at `q` touches no keep-out cell.
    fn free_exact(&self, cp: &CPart, q: [u16; 3]) -> bool {
        let g = self.g;
        if q[0] as usize + cp.dims[0] > g[0] || q[1] as usize + cp.dims[1] > g[1] || q[2] as usize + cp.dims[2] > g[2] {
            return false;
        }
        let mut ok = true;
        let keep = &self.keep;
        cp.mask.for_each(|x, y, z| {
            if keep[((q[2] as usize + z) * g[1] + q[1] as usize + y) * g[0] + q[0] as usize + x] != 0 {
                ok = false;
            }
        });
        ok
    }

    /// Can the part at `q` leave in a straight line along some axis without
    /// crossing a cell of any placed part? Returns the direction index
    /// (+Z, +X, -X, +Y, -Y, -Z) if so.
    fn escape(&self, cp: &CPart, q: [u16; 3]) -> Option<u8> {
        const DIRS: [(usize, bool); 6] = [(2, true), (0, true), (0, false), (1, true), (1, false), (2, false)];
        'dir: for (di, &(axis, positive)) in DIRS.iter().enumerate() {
            let (u, w) = match axis {
                0 => (1, 2),
                1 => (0, 2),
                _ => (0, 1),
            };
            for l in &cp.lines[axis] {
                let li = self.line(axis, q[u] as usize + l[0] as usize, q[w] as usize + l[1] as usize);
                if positive {
                    // nothing occupied beyond the part's lowest cell on this line
                    if self.lmax[axis][li] >= (q[axis] + l[2]) as i16 {
                        continue 'dir;
                    }
                } else if self.lmin[axis][li] <= (q[axis] + l[3]) as i16 {
                    continue 'dir;
                }
            }
            return Some(di as u8);
        }
        None
    }
}

/// A packing state to come back to.
enum Snapshot {
    Copy(State),
    /// The placement list alone; the grids are rebuilt from it. For the
    /// direct search, whose parts are small and whose grid may be large.
    List(Vec<Placed>),
}

impl Snapshot {
    fn take(st: &mut State, direct: bool) -> Snapshot {
        // The search fields are of no use afterwards: lifting parts discards
        // them.
        st.fields = None;
        if direct {
            Snapshot::List(st.placed.clone())
        } else {
            Snapshot::Copy(st.clone())
        }
    }

    fn restore(self, st: &mut State) {
        match self {
            Snapshot::Copy(s) => *st = s,
            Snapshot::List(list) => {
                st.clear();
                for p in list {
                    st.place(p.inst, &p.cp, p.q, p.esc);
                }
            }
        }
    }
}

struct Bufs {
    a: Vec<f32>,
    b: Vec<f32>,
    work: Vec<Complex32>,
    tmp: Vec<Complex32>,
}

type SpecCache = (usize, HashMap<(u64, [usize; 3]), Arc<Vec<Complex32>>>);

struct Ctx {
    geo: Geometry,
    /// Placements may not rise above this many cells.
    zcap: usize,
    plans: Mutex<HashMap<[usize; 3], Arc<Fft3>>>,
    mask_specs: Mutex<SpecCache>,
    bufs: Mutex<Vec<Bufs>>,
    /// Weight of the cubic height term, in units of mean distance cells.
    p_height: f32,
    /// Penalty per cell of build-height growth.
    w_growth: f32,
    dmax: u8,
    keep_per_orientation: usize,
    /// 0 = proximity for every orientation.
    proximity_orientations: usize,
    spectrum_cache_bytes: usize,
    /// Set when the job uses the direct search: the longest X extent of any
    /// mask.
    direct: Option<usize>,
    /// Most straight moves a part may need to leave (1 = straight exits only).
    max_moves: u32,
}

impl Ctx {
    /// Height term of the score for a part whose top is at layer `top`.
    fn zterm(&self, gz: usize, htop: usize, top: usize) -> f32 {
        let hf = top as f32 / gz as f32;
        self.p_height * hf * hf * hf + self.w_growth * (top as f32 - htop as f32).max(0.0)
    }

    fn plan(&self, n: [usize; 3]) -> Arc<Fft3> {
        let mut m = self.plans.lock().unwrap();
        if m.len() > 12 {
            m.clear();
        }
        m.entry(n).or_insert_with(|| Arc::new(Fft3::new(n))).clone()
    }

    fn take_bufs(&self) -> Bufs {
        self.bufs.lock().unwrap().pop().unwrap_or(Bufs { a: Vec::new(), b: Vec::new(), work: Vec::new(), tmp: Vec::new() })
    }

    fn give_bufs(&self, b: Bufs) {
        self.bufs.lock().unwrap().push(b);
    }

    fn mask_spec(&self, cp: &CPart, fft: &Fft3, bufs: &mut Bufs) -> Arc<Vec<Complex32>> {
        let key = (cp.digest, fft.n);
        if let Some(s) = self.mask_specs.lock().unwrap().1.get(&key) {
            return s.clone();
        }
        let n = fft.n;
        bufs.a.clear();
        bufs.a.resize(fft.real_len(), 0.0);
        let a = &mut bufs.a;
        cp.mask.for_each(|x, y, z| a[(z * n[1] + y) * n[0] + x] = 1.0);
        let mut spec = vec![Complex32::default(); fft.spec_len()];
        fft.forward(&bufs.a, &mut spec, &mut bufs.tmp);
        let spec = Arc::new(spec);
        let bytes = spec.len() * 8;
        let mut c = self.mask_specs.lock().unwrap();
        if c.0 + bytes > self.spectrum_cache_bytes {
            c.1.clear();
            c.0 = 0;
        }
        if bytes <= self.spectrum_cache_bytes && c.1.insert(key, spec.clone()).is_none() {
            c.0 += bytes;
        }
        spec
    }
}

fn hash01(mut x: u64) -> f32 {
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^= x >> 31;
    (x >> 40) as f32 / (1u64 << 24) as f32
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// L1 distance to the nearest occupied cell, wall or floor, capped, on the
/// slab `z < zs`.
fn distance_field(st: &State, zs: usize, dmax: u8) -> Vec<u8> {
    let g = st.g;
    let mut d = vec![0u8; g[0] * g[1] * zs];
    let cap = dmax as usize;
    for z in 0..zs {
        for y in 0..g[1] {
            let row = (z * g[1] + y) * g[0];
            let wy = (y + 1).min(g[1] - y).min(z + 1).min(cap);
            for x in 0..g[0] {
                d[row + x] = if st.occ[row + x] != 0 { 0 } else { (x + 1).min(g[0] - x).min(wy) as u8 };
            }
        }
    }
    let (sx, sy, sz) = (1usize, g[0], g[0] * g[1]);
    for z in 0..zs {
        for y in 0..g[1] {
            let row = (z * g[1] + y) * g[0];
            for x in 0..g[0] {
                let i = row + x;
                let mut v = d[i];
                if x > 0 {
                    v = v.min(d[i - sx].saturating_add(1));
                }
                if y > 0 {
                    v = v.min(d[i - sy].saturating_add(1));
                }
                if z > 0 {
                    v = v.min(d[i - sz].saturating_add(1));
                }
                d[i] = v;
            }
        }
    }
    for z in (0..zs).rev() {
        for y in (0..g[1]).rev() {
            let row = (z * g[1] + y) * g[0];
            for x in (0..g[0]).rev() {
                let i = row + x;
                let mut v = d[i];
                if x + 1 < g[0] {
                    v = v.min(d[i + sx].saturating_add(1));
                }
                if y + 1 < g[1] {
                    v = v.min(d[i + sy].saturating_add(1));
                }
                if z + 1 < zs {
                    v = v.min(d[i + sz].saturating_add(1));
                }
                d[i] = v;
            }
        }
    }
    d
}

/// How a part leaves the build from where it is placed.
enum Exit {
    Straight(u8),
    Multi(multistep::Way),
}

enum Found {
    At(usize, [u16; 3], Exit),
    NoSpace,
    NotRemovable,
}

/// Candidate placements, best first: (score, orientation index, grid index,
/// escape direction).
struct Candidates {
    list: Vec<(f32, usize, u32, u8)>,
    /// Some free position was rejected because the part could not leave it.
    trapped: bool,
    /// With multi-step exits: the best such position in each block the size
    /// of the part, best first (score, orientation index, grid index).
    trapped_sites: Vec<(f32, usize, u32)>,
}

/// The scored positions of one orientation: the best with a straight exit,
/// whether any had none, and the best of those per block.
type Scored = (Vec<(f32, usize, u32, u8)>, bool, Vec<(f32, usize, u32)>);

/// Find the best position and orientation for a part among `cands`.
/// `noise` = (seed, amplitude) perturbs the scores to diversify the search.
fn find_place(st: &State, cands: &[Arc<CPart>], ctx: &Ctx, noise: Option<(u64, f32)>) -> Found {
    let c = candidates(st, cands, ctx, noise, ctx.keep_per_orientation, true);
    let g = st.g;
    let mut straight = None;
    for (s, ci, gi, esc) in c.list {
        let gi = gi as usize;
        let q = [(gi % g[0]) as u16, ((gi / g[0]) % g[1]) as u16, (gi / (g[0] * g[1])) as u16];
        if st.free_exact(&cands[ci], q) {
            straight = Some((s, Found::At(ci, q, Exit::Straight(esc))));
            break;
        }
    }
    // Positions that score better but have no straight exit: is there one in
    // a few moves?
    let bound = straight.as_ref().map_or(f32::INFINITY, |s| s.0);
    let mut dead: HashMap<usize, HashSet<[u16; 3]>> = HashMap::new();
    let mut searches = 0;
    for (s, ci, gi) in c.trapped_sites {
        if s >= bound || searches == multistep::MAX_SEARCHES {
            break;
        }
        let gi = gi as usize;
        let q = [(gi % g[0]) as u16, ((gi / g[0]) % g[1]) as u16, (gi / (g[0] * g[1])) as u16];
        let dead = dead.entry(ci).or_default();
        if dead.contains(&q) || !st.free_exact(&cands[ci], q) {
            continue;
        }
        searches += 1;
        if let Some(way) = multistep::search(st, &cands[ci], q, ctx.max_moves, dead) {
            return Found::At(ci, q, Exit::Multi(way));
        }
    }
    if let Some((_, found)) = straight {
        return found;
    }
    if c.trapped {
        Found::NotRemovable
    } else {
        Found::NoSpace
    }
}

/// Place a run of instances of the same part. With `max_batch > 1` several
/// copies are placed from one evaluation of the placement maps: candidates
/// are taken best first and each is re-checked exactly against the parts
/// placed since the maps were computed.
#[allow(clippy::too_many_arguments)]
fn place_batch(st: &mut State, insts: &[u32], cands: &[Arc<CPart>], ctx: &Ctx, noise: Option<(u64, f32)>, max_batch: usize, reasons: &mut HashMap<u32, UnplacedReason>, stop: &dyn Fn() -> bool) -> usize {
    let g = st.g;
    let mut next = 0usize;
    let mut scans: Vec<Scan> = Vec::new();
    while next < insts.len() {
        if stop() {
            break;
        }
        if let Some(max_dim) = ctx.direct {
            match find_direct(st, cands, ctx, noise, max_dim, &mut scans) {
                Found::At(ci, q, exit) => st.place_exit(insts[next], &cands[ci], q, exit),
                found => {
                    // no copy of this part can be placed any more
                    let reason = if matches!(found, Found::NotRemovable) { UnplacedReason::NotRemovable } else { UnplacedReason::NoSpace };
                    for &i in &insts[next..] {
                        reasons.insert(i, reason);
                    }
                    return insts.len();
                }
            }
            next += 1;
            continue;
        }
        let m = (insts.len() - next).min(max_batch.max(1));
        if m == 1 {
            match find_place(st, cands, ctx, noise) {
                Found::At(ci, q, exit) => st.place_exit(insts[next], &cands[ci], q, exit),
                Found::NoSpace => {
                    reasons.insert(insts[next], UnplacedReason::NoSpace);
                }
                Found::NotRemovable => {
                    reasons.insert(insts[next], UnplacedReason::NotRemovable);
                }
            }
            next += 1;
            continue;
        }
        let keep = (ctx.keep_per_orientation * 2 * m).min(1024);
        let c = candidates(st, cands, ctx, noise, keep, false);
        let mut placed_now = 0usize;
        let mut trapped = false;
        let mut searches = 0;
        let mut dead: HashMap<usize, HashSet<[u16; 3]>> = HashMap::new();
        for (_, ci, gi, _) in c.list {
            if placed_now == m {
                break;
            }
            let gi = gi as usize;
            let q = [(gi % g[0]) as u16, ((gi / g[0]) % g[1]) as u16, (gi / (g[0] * g[1])) as u16];
            let cp = &cands[ci];
            if !st.free_exact(cp, q) {
                continue;
            }
            let exit = match st.escape(cp, q) {
                Some(esc) => Exit::Straight(esc),
                None => {
                    trapped = true;
                    let dead = dead.entry(ci).or_default();
                    if ctx.max_moves < 2 || searches == multistep::MAX_SEARCHES || dead.contains(&q) {
                        continue;
                    }
                    searches += 1;
                    match multistep::search(st, cp, q, ctx.max_moves, dead) {
                        Some(way) => Exit::Multi(way),
                        None => continue,
                    }
                }
            };
            st.place_exit(insts[next], cp, q, exit);
            next += 1;
            placed_now += 1;
        }
        if placed_now == 0 {
            // None of the batch candidates could be used. Fall back to the
            // careful single placement, which searches every free position.
            match find_place(st, cands, ctx, noise) {
                Found::At(ci, q, exit) => {
                    st.place_exit(insts[next], &cands[ci], q, exit);
                    next += 1;
                }
                found => {
                    let reason = if matches!(found, Found::NotRemovable) || trapped { UnplacedReason::NotRemovable } else { UnplacedReason::NoSpace };
                    for &i in &insts[next..] {
                        reasons.insert(i, reason);
                    }
                    next = insts.len();
                }
            }
        }
    }
    next
}

/// Cells within this L1 distance of a part are certain to be keep-out.
fn clear_radius(elem: &CoarseElement) -> usize {
    match elem {
        CoarseElement::CubeCross { cube, .. } => *cube as usize,
        CoarseElement::Offsets(_) => 0,
    }
}

/// `find_place` by direct search (see `local.rs`): the best position and
/// orientation over the whole grid. `scans` starts empty and is handed on
/// from copy to copy while nothing but copies is placed.
fn find_direct(st: &mut State, cands: &[Arc<CPart>], ctx: &Ctx, noise: Option<(u64, f32)>, max_dim: usize, scans: &mut Vec<Scan>) -> Found {
    if st.fields.is_none() {
        st.fields = Some(Box::new(Fields::build(st.g, &st.keep, &st.occ, ctx.dmax, max_dim)));
    }
    let (st, g, htop) = (&*st, st.g, st.height());
    let fields = st.fields.as_ref().unwrap();
    let zterm = |top: usize| ctx.zterm(g[2], htop, top);
    let shared = AtomicU32::new(f32::INFINITY.to_bits());
    scans.resize_with(cands.len(), Scan::default);
    let per: Vec<Option<(f32, usize, u8)>> = cands
        .par_iter()
        .zip(scans.par_iter_mut())
        .enumerate()
        .with_max_len(1)
        .map(|(ci, (cp, scan))| {
            let sh = cp.shape.as_ref()?;
            let extra = |gi: usize| noise.map_or(0.0, |(seed, amp)| amp * hash01(seed ^ ((ci as u64) << 40) ^ gi as u64));
            let score = Score { zterm: &zterm, noise: if noise.is_some() { Some(&extra) } else { None }, top: ctx.zcap };
            fields.best(sh, &score, &shared, scan, &|q| if st.free_exact(cp, q) { st.escape(cp, q) } else { None })
        })
        .collect();
    let best = per.iter().enumerate().filter_map(|(ci, p)| p.map(|(s, gi, esc)| (s, ci, gi, esc))).min_by(|l, r| l.0.total_cmp(&r.0).then(l.1.cmp(&r.1)));
    match best {
        Some((_, ci, gi, esc)) => Found::At(ci, [(gi % g[0]) as u16, ((gi / g[0]) % g[1]) as u16, (gi / (g[0] * g[1])) as u16], Exit::Straight(esc)),
        None if scans.iter().any(|s| s.trapped) => Found::NotRemovable,
        None => Found::NoSpace,
    }
}

fn candidates(st: &State, cands: &[Arc<CPart>], ctx: &Ctx, noise: Option<(u64, f32)>, keep_n: usize, check_escape: bool) -> Candidates {
    let g = st.g;
    let htop = st.height();
    let fitting: Vec<usize> = (0..cands.len()).filter(|&i| (0..3).all(|a| cands[i].dims[a] <= g[a])).collect();
    if fitting.is_empty() {
        return Candidates { list: Vec::new(), trapped: false, trapped_sites: Vec::new() };
    }
    let r = cands[fitting[0]].r;
    let pzmax = fitting.iter().map(|&i| cands[i].dims[2]).max().unwrap();
    let zs = (htop + r + 1 + pzmax).min(ctx.zcap);
    let nf = [good_size(g[0]), good_size(g[1]), good_size(zs)];
    let fft = ctx.plan(nf);

    // Grid fields on the slab and their spectra.
    let mut kind = vec![0f32; fft.real_len()];
    let mut phi = vec![0f32; fft.real_len()];
    let dist = distance_field(st, zs, ctx.dmax);
    for z in 0..zs {
        for y in 0..g[1] {
            let src = (z * g[1] + y) * g[0];
            let dst = (z * nf[1] + y) * nf[0];
            for x in 0..g[0] {
                kind[dst + x] = if st.keep[src + x] != 0 { 1.0 } else { 0.0 };
                phi[dst + x] = dist[src + x] as f32;
            }
        }
    }
    let mut fk = vec![Complex32::default(); fft.spec_len()];
    let mut fd = vec![Complex32::default(); fft.spec_len()];
    rayon::join(|| fft.forward(&kind, &mut fk, &mut Vec::new()), || fft.forward(&phi, &mut fd, &mut Vec::new()));
    drop(kind);
    drop(phi);

    let zterm = |top: usize| -> f32 {
        ctx.zterm(g[2], htop, top)
    };
    // Pass 1: the collision map of one orientation, as a bitmap of free
    // positions and the best height term any of them reaches.
    let collide = |ci: usize, bufs: &mut Bufs| -> Option<(f32, Vec<u64>)> {
        let cp = &cands[ci];
        let p = cp.dims;
        if p[2] > zs {
            return None;
        }
        let fm = ctx.mask_spec(cp, &fft, bufs);
        bufs.a.clear();
        bufs.a.resize(fft.real_len(), 0.0);
        let Bufs { a, work, tmp, .. } = bufs;
        fft.correlate(&fm, &fk, work, tmp, a);
        let (xr, yr, zr) = (g[0] - p[0], g[1] - p[1], zs - p[2]);
        let mut free = vec![0u64; (g[0] * g[1] * zs).div_ceil(64)];
        let mut lowest: Option<usize> = None;
        for z in 0..=zr {
            for y in 0..=yr {
                let row = (z * nf[1] + y) * nf[0];
                let base = (z * g[1] + y) * g[0];
                for x in 0..=xr {
                    if a[row + x] < 0.5 {
                        free[(base + x) / 64] |= 1 << ((base + x) % 64);
                        if lowest.is_none() {
                            lowest = Some(z);
                        }
                    }
                }
            }
        }
        lowest.map(|z| (zterm(z + p[2]), free))
    };
    // Pass 2: score the free positions of one orientation by proximity and
    // height, keeping the best few it can be removed from.
    let score = |ci: usize, free: &[u64], bufs: &mut Bufs| -> Scored {
        let cp = &cands[ci];
        let p = cp.dims;
        let fm = ctx.mask_spec(cp, &fft, bufs);
        bufs.b.clear();
        bufs.b.resize(fft.real_len(), 0.0);
        let Bufs { b, work, tmp, .. } = bufs;
        fft.correlate(&fm, &fd, work, tmp, b);
        let (xr, yr, zr) = (g[0] - p[0], g[1] - p[1], zs - p[2]);
        let inv_cells = 1.0 / cp.ncells.max(1) as f32;
        let mut best: Vec<(f32, usize, u32, u8)> = Vec::new();
        let mut trapped = false;
        let mut worst = f32::INFINITY;
        // Best position without a straight exit in each block (multi-step
        // exits only; filled on the first such position).
        let tb = [p[0].max(4), p[1].max(4), p[2].max(4)];
        let nt = [xr / tb[0] + 1, yr / tb[1] + 1, zr / tb[2] + 1];
        let mut sites: Vec<(f32, u32)> = Vec::new();
        if !check_escape {
            // Batch mode: the candidates will serve several copies, so they
            // must be distinct sites, not neighbouring shifts of one site.
            // Keep the best position in each block the size of the part.
            let bs = [p[0].max(4), p[1].max(4), p[2].max(4)];
            let nb = [xr / bs[0] + 1, yr / bs[1] + 1, zr / bs[2] + 1];
            let mut site: Vec<(f32, u32)> = vec![(f32::INFINITY, 0); nb[0] * nb[1] * nb[2]];
            for z in 0..=zr {
                let zt = zterm(z + p[2]);
                for y in 0..=yr {
                    let row = (z * nf[1] + y) * nf[0];
                    let base = (z * g[1] + y) * g[0];
                    let brow = ((z / bs[2]) * nb[1] + y / bs[1]) * nb[0];
                    for x in 0..=xr {
                        let gi = base + x;
                        if free[gi / 64] >> (gi % 64) & 1 == 0 {
                            continue;
                        }
                        let mut s = b[row + x] * inv_cells + zt;
                        if let Some((seed, amp)) = noise {
                            s += amp * hash01(seed ^ ((ci as u64) << 40) ^ gi as u64);
                        }
                        let e = &mut site[brow + x / bs[0]];
                        if s < e.0 {
                            *e = (s, gi as u32);
                        }
                    }
                }
            }
            best = site.into_iter().filter(|e| e.0.is_finite()).map(|e| (e.0, ci, e.1, u8::MAX)).collect();
            best.sort_by(|l, r| l.0.total_cmp(&r.0).then(l.2.cmp(&r.2)));
            best.truncate(keep_n);
            return (best, false, Vec::new());
        }
        for z in 0..=zr {
            let zt = zterm(z + p[2]);
            for y in 0..=yr {
                let row = (z * nf[1] + y) * nf[0];
                let base = (z * g[1] + y) * g[0];
                for x in 0..=xr {
                    let gi = base + x;
                    if free[gi / 64] >> (gi % 64) & 1 == 0 {
                        continue;
                    }
                    let mut s = b[row + x] * inv_cells + zt;
                    if let Some((seed, amp)) = noise {
                        s += amp * hash01(seed ^ ((ci as u64) << 40) ^ gi as u64);
                    }
                    if best.len() < keep_n || s < worst {
                        // Only positions the part can later be removed from
                        // are candidates. (A batch checks this later, when
                        // it takes a candidate.)
                        let esc = if check_escape {
                            match st.escape(cp, [x as u16, y as u16, z as u16]) {
                                Some(e) => e,
                                None => {
                                    trapped = true;
                                    if ctx.max_moves > 1 {
                                        if sites.is_empty() {
                                            sites = vec![(f32::INFINITY, 0); nt[0] * nt[1] * nt[2]];
                                        }
                                        let e = &mut sites[((z / tb[2]) * nt[1] + y / tb[1]) * nt[0] + x / tb[0]];
                                        if s < e.0 {
                                            *e = (s, gi as u32);
                                        }
                                    }
                                    continue;
                                }
                            }
                        } else {
                            u8::MAX
                        };
                        best.push((s, ci, gi as u32, esc));
                        if best.len() >= 2 * keep_n {
                            best.sort_by(|l, r| l.0.total_cmp(&r.0).then(l.2.cmp(&r.2)));
                            best.truncate(keep_n);
                            worst = best.last().unwrap().0;
                        }
                    }
                }
            }
        }
        best.sort_by(|l, r| l.0.total_cmp(&r.0).then(l.2.cmp(&r.2)));
        best.truncate(keep_n);
        let mut sites: Vec<(f32, usize, u32)> = sites.into_iter().filter(|e| e.0.is_finite()).map(|(s, gi)| (s, ci, gi)).collect();
        sites.sort_by(|l, r| l.0.total_cmp(&r.0).then(l.2.cmp(&r.2)));
        sites.truncate(4 * multistep::MAX_SEARCHES);
        (best, trapped, sites)
    };
    let limit = ctx.proximity_orientations;
    let per: Vec<Scored> = if limit == 0 || fitting.len() <= limit {
        fitting
            .par_iter()
            .map(|&ci| {
                let mut bufs = ctx.take_bufs();
                let out = match collide(ci, &mut bufs) {
                    Some((_, free)) => score(ci, &free, &mut bufs),
                    None => (Vec::new(), false, Vec::new()),
                };
                ctx.give_bufs(bufs);
                out
            })
            .collect()
    } else {
        let mut maps: Vec<(f32, usize, Vec<u64>)> = fitting
            .par_iter()
            .filter_map(|&ci| {
                let mut bufs = ctx.take_bufs();
                let out = collide(ci, &mut bufs).map(|(z, free)| (z, ci, free));
                ctx.give_bufs(bufs);
                out
            })
            .collect();
        maps.sort_by(|l, r| l.0.total_cmp(&r.0).then(l.1.cmp(&r.1)));
        maps.truncate(limit);
        maps.par_iter()
            .map(|(_, ci, free)| {
                let mut bufs = ctx.take_bufs();
                let out = score(*ci, free, &mut bufs);
                ctx.give_bufs(bufs);
                out
            })
            .collect()
    };

    let trapped = per.iter().any(|p| p.1);
    let mut trapped_sites: Vec<(f32, usize, u32)> = per.iter().flat_map(|p| p.2.iter().copied()).collect();
    trapped_sites.sort_by(|l, r| l.0.total_cmp(&r.0).then(l.1.cmp(&r.1)).then(l.2.cmp(&r.2)));
    let mut list: Vec<(f32, usize, u32, u8)> = per.into_iter().flat_map(|p| p.0).collect();
    list.sort_by(|l, r| l.0.total_cmp(&r.0).then(l.1.cmp(&r.1)).then(l.2.cmp(&r.2)));
    Candidates { list, trapped, trapped_sites }
}

/// The objective, in the order of the brief (decision 3 for the third term).
#[derive(Clone, Debug, PartialEq)]
struct Objective {
    /// Placed volume per priority level, highest priority first.
    placed: Vec<(i32, f64)>,
    height: usize,
    mean_height: f64,
}

impl Objective {
    fn of(st: &State, prep: &Prepared) -> Objective {
        let mut by: Vec<(i32, f64)> = Vec::new();
        let (mut vol, mut weighted) = (0.0, 0.0);
        for p in &st.placed {
            let part = prep.instances[p.inst as usize].0 as usize;
            let v = prep.volume_mm3[part];
            let pr = prep.job.parts[part].priority;
            match by.iter_mut().find(|e| e.0 == pr) {
                Some(e) => e.1 += v,
                None => by.push((pr, v)),
            }
            vol += v;
            weighted += v * (p.q[2] as f64 + p.cp.dims[2] as f64 / 2.0);
        }
        by.sort_by(|a, b| b.0.cmp(&a.0));
        Objective { placed: by, height: st.height(), mean_height: if vol > 0.0 { weighted / vol } else { 0.0 } }
    }

    fn better_than(&self, o: &Objective) -> bool {
        let mut prios: Vec<i32> = self.placed.iter().chain(o.placed.iter()).map(|e| e.0).collect();
        prios.sort_by(|a, b| b.cmp(a));
        prios.dedup();
        for pr in prios {
            let a = self.placed.iter().find(|e| e.0 == pr).map(|e| e.1).unwrap_or(0.0);
            let b = o.placed.iter().find(|e| e.0 == pr).map(|e| e.1).unwrap_or(0.0);
            if (a - b).abs() > 1e-9 * a.abs().max(b.abs()).max(1.0) {
                return a > b;
            }
        }
        if self.height != o.height {
            return self.height < o.height;
        }
        self.mean_height < o.mean_height - 1e-9
    }
}

/// Nominal cost of one placement evaluation (every orientation of one
/// part), in seconds per packing cell, as measured on the reference
/// workstation. It is a constant so that the work plan is deterministic.
const NOMINAL_SECONDS_PER_CELL: f64 = 4.0e-8;

/// Decide, before any work, how many packing cells to use and which parts
/// to place in batches so that construction fits in about 60% of the time
/// budget: first batch every part, then halve the cell budget.
fn plan_work(prep: &Prepared) -> Params {
    let mut p = prep.params.clone();
    if !p.tuning.fit_work_to_budget {
        return p;
    }
    let limit = p.time_budget_s * 0.6;
    let min_extent = *prep.grid.dims.iter().min().unwrap() as f32;
    let batch = p.tuning.batch_copies.max(1) as f64;
    let cost = |p: &Params| -> f64 {
        let geo = choose_geometry(p);
        let cells = (geo.g[0] * geo.g[1] * geo.g[2]) as f64;
        let mut evals = 0.0;
        for (i, part) in prep.job.parts.iter().enumerate() {
            let Some(f) = prep.fits[i].first() else { continue };
            let small = (*f.1.iter().max().unwrap() as f32) <= p.tuning.batch_max_size * min_extent;
            let q = part.quantity as f64;
            let share = (prep.fits[i].len().min(24) as f64 / 24.0).max(1.0 / 24.0);
            evals += share * if small { (q / batch).ceil() } else { q };
        }
        evals * cells * NOMINAL_SECONDS_PER_CELL
    };
    if cost(&p) > limit && p.tuning.batch_max_size < 1.0 {
        p.tuning.batch_max_size = 1.0;
    }
    while cost(&p) > limit && p.tuning.packing_cells_target > 250_000 {
        p.tuning.packing_cells_target /= 2;
    }
    p
}

/// Is this a job of many small parts, for which the direct search is used?
fn use_direct(job: &Job, params: &Params) -> bool {
    let t = &params.tuning;
    // The direct search looks for straight exits only.
    let multi_step = t.multi_step_removal && t.multi_step_moves > 1;
    t.local_update && !multi_step && (t.local_all_jobs || many_small_parts(job, params))
}

/// Is this a job of many parts that are all small against the build? Such
/// jobs gain from a much finer packing grid.
fn many_small_parts(job: &Job, params: &Params) -> bool {
    if job.instance_count() < params.tuning.local_min_parts as usize {
        return false;
    }
    let grid = params.grid();
    let limit = params.tuning.local_max_size as f64 * *grid.dims.iter().min().unwrap() as f64;
    job.parts.iter().all(|p| {
        let d = voxel_dims(rotated_extent(&p.mesh, 0), grid.voxel_nm);
        *d.iter().max().unwrap() as f64 <= limit
    })
}

/// Nominal cost of the direct search in seconds, like
/// `NOMINAL_SECONDS_PER_CELL` a constant so that the plan is deterministic:
/// scanning the grid once per part and orientation, per cell, and placing
/// one copy, per cell of the space around it.
const DIRECT_SECONDS_PER_SCANNED_CELL: f64 = 1.3e-11;
const DIRECT_SECONDS_PER_LOCAL_CELL: f64 = 5.0e-9;
/// Largest packing grid of the direct search, in cells (about 1 GB).
const DIRECT_MAX_CELLS: f64 = 1.28e8;
/// Cells smaller than the gap divided by this bring no lower builds: a cell
/// is then a few percent of the pitch of the smallest parts.
const DIRECT_CELLS_PER_GAP: i64 = 10;

/// The work plan for the direct search: a finer packing grid, as far as the
/// time budget allows. The distance field keeps its reach in millimetres.
fn plan_direct(job: &Job, params: &Params) -> Params {
    let mut p = params.clone();
    let plain = params.tuning.packing_cells_target;
    let k_plain = choose_geometry(params).k;
    let set = |p: &mut Params, target: u64| {
        p.tuning.packing_cells_target = target;
        let k = choose_geometry(p).k;
        p.tuning.distance_cap = ((params.tuning.distance_cap as i64 * k_plain + k / 2) / k).clamp(1, 255) as u8;
        k
    };
    let gap = params.gap_linear_voxels.max(params.gap_diagonal_voxels) as i64;
    let k_min = ((gap + DIRECT_CELLS_PER_GAP - 1) / DIRECT_CELLS_PER_GAP).max(1);
    let usable: f64 = params.grid().dims.iter().map(|d| (*d as i64 - 2 * params.wall_margin_voxels as i64) as f64 / k_min as f64).product();
    let finer = if many_small_parts(job, params) { params.tuning.local_cells } else { params.tuning.local_other_cells };
    let mut target = ((plain as f64 * finer as f64).min(DIRECT_MAX_CELLS).min(usable) as u64).max(plain);
    let mut k = set(&mut p, target);
    if !params.tuning.fit_work_to_budget {
        return p;
    }
    let voxel_nm = params.grid().voxel_nm;
    let sizes: Vec<([i32; 3], u32)> = job.parts.iter().map(|q| (voxel_dims(rotated_extent(&q.mesh, 0), voxel_nm), q.quantity)).collect();
    let cost = |p: &Params, k: i64| -> f64 {
        let g = choose_geometry(p).g;
        let cells = (g[0] * g[1] * g[2]) as f64;
        let around = 2.0 * p.tuning.distance_cap as f64;
        sizes
            .iter()
            .map(|(d, n)| {
                let local: f64 = d.iter().map(|e| *e as f64 / k as f64 + around).product();
                24.0 * cells * DIRECT_SECONDS_PER_SCANNED_CELL + *n as f64 * local * DIRECT_SECONDS_PER_LOCAL_CELL
            })
            .sum()
    };
    while cost(&p, k) > params.time_budget_s * 0.6 && target > 250_000 {
        target /= 2;
        k = set(&mut p, target);
    }
    p
}

pub fn run(prep: &Prepared, ctl: &Control) -> PackResult {
    let planned = if use_direct(prep.job, &prep.params) { plan_direct(prep.job, &prep.params) } else { plan_work(prep) };
    if planned.tuning.adaptive_grid {
        return crate::grid_choice::run(prep, ctl, &planned);
    }
    run_planned(prep, ctl, &planned, None)
}

/// Pack on the grid `params` ask for. With a `goal` (a height no complete
/// layout can beat) the search ends as soon as every part is placed and no
/// packing cell above it is used.
pub fn run_planned(prep: &Prepared, ctl: &Control, params: &Params, goal: Option<FloorGoal>) -> PackResult {
    let t_pack = Instant::now();
    let direct = use_direct(prep.job, params);
    let geo = choose_geometry(params);
    let rule = LinearDiagonalRule { gap_linear: params.gap_linear_voxels as i64, gap_diagonal: params.gap_diagonal_voxels as i64 };
    let elem = rule.coarse_element(geo.k);
    let goal_cells = goal.map(|g| ((g.height - geo.origin + geo.k - 1) / geo.k) as usize);
    let only_floor = goal.filter(|g| g.or_nothing).map(|g| g.height - geo.origin);
    ctl.report(Stage::Prepare, 0.02, "Voxelizing parts on the packing grid", 0, 0.0, 0.0, 0);

    // Orientation masks for every part, deduplicated by content.
    let cands: Vec<Vec<Arc<CPart>>> = prep
        .job
        .parts
        .par_iter()
        .enumerate()
        .map(|(pi, part)| {
            let mut out: Vec<Arc<CPart>> = Vec::new();
            for &(rot, size) in &prep.fits[pi] {
                if only_floor.is_some_and(|h| size[2] as i64 > h) {
                    continue;
                }
                let mask = prep.cache.grid_as(part, rot, geo.cell_nm, !params.nest_in_concavities);
                if (0..3).any(|a| mask.dims[a] > geo.g[a]) {
                    continue;
                }
                let digest = mask.digest();
                if out.iter().any(|c| c.digest == digest) {
                    continue;
                }
                let mut cp = CPart::new(rot, mask, &elem);
                if direct {
                    cp.shape = Some(Shape::new(&cp.mask, clear_radius(&elem), params.tuning.distance_cap.max(1)));
                }
                out.push(Arc::new(cp));
            }
            out
        })
        .collect();

    let ctx = Ctx {
        geo,
        plans: Mutex::new(HashMap::new()),
        mask_specs: Mutex::new((0, HashMap::new())),
        bufs: Mutex::new(Vec::new()),
        zcap: if only_floor.is_some() { goal_cells.unwrap_or(geo.g[2]).min(geo.g[2]) } else { geo.g[2] },
        p_height: params.tuning.height_weight * geo.g[2] as f32,
        w_growth: params.tuning.growth_weight,
        dmax: params.tuning.distance_cap.max(1),
        keep_per_orientation: params.tuning.candidates.max(1) as usize,
        proximity_orientations: params.tuning.proximity_orientations as usize,
        spectrum_cache_bytes: (params.tuning.spectrum_cache_mb as usize) << 20,
        direct: direct.then(|| cands.iter().flatten().map(|c| c.dims[0]).max().unwrap_or(0)),
        max_moves: if params.tuning.multi_step_removal { params.tuning.multi_step_moves.max(1) } else { 1 },
    };

    // Largest first, within priority.
    let mut order: Vec<u32> = (0..prep.instances.len() as u32).filter(|&i| !prep.fits[prep.instances[i as usize].0 as usize].is_empty()).collect();
    let key = |i: u32| {
        let (part, copy) = prep.instances[i as usize];
        let d = prep.fits[part as usize][0].1;
        (-(prep.job.parts[part as usize].priority as i64), -(d[0] as i64 * d[1] as i64 * d[2] as i64), part, copy)
    };
    order.sort_by_key(|&i| key(i));

    let total = order.len().max(1);
    let live = |st: &State| -> (usize, f64, f64) {
        let h_vox = if st.placed.is_empty() { 0 } else { geo.origin + st.height() as i64 * geo.k };
        let h_mm = prep.grid.vox_to_mm(h_vox);
        let vol: f64 = st.placed.iter().map(|p| prep.volume_mm3[prep.instances[p.inst as usize].0 as usize]).sum();
        let bv = params.build_volume_mm;
        (st.placed.len(), h_mm, if h_mm > 0.0 { vol / (bv[0] * bv[1] * h_mm) } else { 0.0 })
    };
    // The improvement search may use its share of the budget. Construction
    // serves the first objective (place every part), so it may run on to
    // 85% of the budget, leaving the rest for refinement.
    let search_deadline = params.time_budget_s * params.tuning.search_time_share.clamp(0.05, 0.85) as f64;
    let construct_deadline = params.time_budget_s * 0.85;
    let mut stop = StopReason::SinglePass;
    let mut rounds = 0u32;
    let max_batch = if direct { usize::MAX } else { params.tuning.batch_copies.max(1) as usize };
    let part_of = |i: u32| prep.instances[i as usize].0 as usize;
    // Large parts decide the shape of the build, so each copy gets its own
    // evaluation; small parts are placed several copies at a time.
    let min_extent = *prep.grid.dims.iter().min().unwrap() as f32;
    let batch_for: Vec<usize> = (0..prep.job.parts.len())
        .map(|p| match prep.fits[p].first() {
            Some(f) if (*f.1.iter().max().unwrap() as f32) <= params.tuning.batch_max_size * min_extent || direct => max_batch,
            _ => 1,
        })
        .collect();

    // ---- construction ------------------------------------------------------
    // Places the instances in the given order on an empty grid. Returns the
    // state, the reasons for anything unplaced, and whether it was cut off.
    let construct = |order: &[u32], noise: Option<(u64, f32)>, deadline: f64, report: Option<(f32, f32, &str, u32)>| -> (State, HashMap<u32, UnplacedReason>, bool) {
        let mut st = State::new(geo.g);
        let mut reasons: HashMap<u32, UnplacedReason> = HashMap::new();
        let mut n = 0usize;
        while n < order.len() {
            if ctl.cancelled() || ctl.elapsed() > deadline {
                for &rest in &order[n..] {
                    reasons.insert(rest, UnplacedReason::NotAttempted);
                }
                return (st, reasons, true);
            }
            // a run of copies of the same part
            let part = part_of(order[n]);
            let mut end = n + 1;
            while end < order.len() && end - n < batch_for[part] && part_of(order[end]) == part {
                end += 1;
            }
            let stopper = || ctl.cancelled() || ctl.elapsed() > deadline;
            let done = place_batch(&mut st, &order[n..end], &cands[part], &ctx, noise, batch_for[part], &mut reasons, &stopper);
            if done == 0 && !stopper() {
                n += 1; // defensive: place_batch always advances unless stopped
            }
            n += done;
            if only_floor.is_some() && !reasons.is_empty() {
                for &rest in &order[n..] {
                    reasons.insert(rest, UnplacedReason::NotAttempted);
                }
                return (st, reasons, true);
            }
            if let Some((f0, f1, msg, round)) = report {
                let (placed, h, dens) = live(&st);
                ctl.report(Stage::Pack, f0 + (f1 - f0) * n as f32 / total as f32, msg, placed, h, dens, round);
            }
        }
        (st, reasons, false)
    };
    let (mut st, mut reasons, interrupted) = construct(&order, None, construct_deadline, Some(if only_floor.is_some() { (0.02, 0.05, "Trying a coarse packing grid", 0) } else { (0.05, 0.5, "Placing parts", 0) }));
    if interrupted {
        stop = if ctl.cancelled() { StopReason::Cancelled } else { StopReason::TimeBudget };
    }
    rounds += 1;

    // Every part is placed and the build is no taller, in packing cells,
    // than the goal: the search has nothing left to lower.
    let at_floor = |st: &State| goal_cells.is_some_and(|c| st.placed.len() == order.len() && st.height() <= c);

    // ---- search by restarts ------------------------------------------------------
    // Rebuild the whole layout with the part order and the scores perturbed,
    // and keep the result if it is better. Stops when it stalls.
    if !interrupted && params.tuning.search && params.tuning.restart_search && only_floor.is_none() && order.len() > 1 {
        let mut best = Objective::of(&st, prep);
        let mut stall = 0u32;
        let mut round = 0u32;
        loop {
            if at_floor(&st) {
                stop = StopReason::HeightFloor;
                break;
            }
            if stall >= params.tuning.stall_rounds {
                stop = StopReason::Converged;
                break;
            }
            if let Some(max) = params.tuning.max_rounds {
                if rounds >= max {
                    stop = StopReason::RoundLimit;
                    break;
                }
            }
            if ctl.cancelled() {
                stop = StopReason::Cancelled;
                break;
            }
            if ctl.elapsed() > search_deadline {
                stop = StopReason::TimeBudget;
                break;
            }
            round += 1;
            let mut rng = Rng(params.seed ^ (round as u64).wrapping_mul(0xa076_1d64_78bd_642f));
            // one size factor per part, so copies stay together
            let factor: Vec<f64> = (0..prep.job.parts.len()).map(|_| 0.45 + 1.1 * rng.unit()).collect();
            let mut order2 = order.clone();
            order2.sort_by(|&a, &b| {
                let ka = |i: u32| {
                    let (part, copy) = prep.instances[i as usize];
                    let d = prep.fits[part as usize][0].1;
                    (-(prep.job.parts[part as usize].priority as i64), -(d[0] as f64 * d[1] as f64 * d[2] as f64) * factor[part as usize], part, copy)
                };
                let (x, y) = (ka(a), ka(b));
                x.0.cmp(&y.0).then(x.1.total_cmp(&y.1)).then(x.2.cmp(&y.2)).then(x.3.cmp(&y.3))
            });
            let noise = Some((rng.next(), params.tuning.noise));
            let (st2, reasons2, cut) = construct(&order2, noise, search_deadline, None);
            if cut {
                continue; // the loop head records why the search stops
            }
            rounds += 1;
            let obj = Objective::of(&st2, prep);
            if obj.better_than(&best) {
                best = obj;
                st = st2;
                reasons = reasons2;
                stall = 0;
            } else {
                stall += 1;
            }
            let (placed, hmm, dens) = live(&st);
            ctl.report(Stage::Pack, 0.5 + 0.2 * (stall as f32 / params.tuning.stall_rounds.max(1) as f32), "Trying other part orders", placed, hmm, dens, rounds);
        }
    }

    // ---- large-neighbourhood search ------------------------------------------
    if !interrupted && params.tuning.search && !params.tuning.restart_search && order.len() > 1 {
        let mut best = Objective::of(&st, prep);
        let mut stall = 0u32;
        let mut round = 0u32;
        loop {
            if at_floor(&st) {
                stop = StopReason::HeightFloor;
                break;
            }
            if stall >= params.tuning.stall_rounds {
                stop = StopReason::Converged;
                break;
            }
            if let Some(max) = params.tuning.max_rounds {
                if rounds >= max {
                    stop = StopReason::RoundLimit;
                    break;
                }
            }
            if ctl.cancelled() {
                stop = StopReason::Cancelled;
                break;
            }
            if ctl.elapsed() > search_deadline {
                stop = StopReason::TimeBudget;
                break;
            }
            round += 1;
            let mut rng = Rng(params.seed ^ (round as u64).wrapping_mul(0xa076_1d64_78bd_642f));
            let snapshot = Snapshot::take(&mut st, direct);
            let snapshot_reasons = reasons.clone();
            let h = st.height();
            let (b0, b1) = (params.tuning.lift_band_min as f64, params.tuning.lift_band_max.max(params.tuning.lift_band_min) as f64);
            let band = ((b0 + (b1 - b0) * rng.unit()) * h as f64).ceil().max(1.0) as usize;
            let limit = ((st.placed.len() as f64 * params.tuning.lift_limit as f64).ceil() as usize).max(3);
            let mut lifted: Vec<u32> = Vec::new();
            let mut pi = st.placed.len();
            while pi > 0 {
                pi -= 1;
                let top = st.placed[pi].q[2] as usize + st.placed[pi].cp.dims[2];
                if top + band > h && lifted.len() < limit {
                    lifted.push(st.remove(pi).inst);
                }
            }
            lifted.extend(reasons.iter().filter(|(_, r)| **r != UnplacedReason::NotAttempted).map(|(i, _)| *i));
            lifted.sort_unstable();
            lifted.dedup();
            for i in &lifted {
                reasons.remove(i);
            }
            // Re-insert largest first, with the sizes perturbed.
            let mut keyed: Vec<(i64, f64, u32)> = lifted
                .iter()
                .map(|&i| {
                    let part = prep.instances[i as usize].0 as usize;
                    let d = prep.fits[part][0].1;
                    let vol = d[0] as f64 * d[1] as f64 * d[2] as f64;
                    (-(prep.job.parts[part].priority as i64), -vol * (0.5 + rng.unit()), i)
                })
                .collect();
            keyed.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
            let noise = Some((rng.next(), params.tuning.noise));
            let mut aborted = false;
            let list: Vec<u32> = keyed.iter().map(|k| k.2).collect();
            let mut i = 0usize;
            // Parts the direct search found no place for in this round. It
            // looks at every position, and re-insertion only fills the grid,
            // so their other copies need not be tried again.
            let mut hopeless: HashMap<usize, UnplacedReason> = HashMap::new();
            while i < list.len() {
                if ctl.cancelled() || ctl.elapsed() > search_deadline {
                    aborted = true;
                    break;
                }
                let part = part_of(list[i]);
                if let Some(reason) = hopeless.get(&part) {
                    reasons.insert(list[i], *reason);
                    i += 1;
                    continue;
                }
                let mut end = i + 1;
                while end < list.len() && end - i < batch_for[part] && part_of(list[end]) == part {
                    end += 1;
                }
                let stopper = || ctl.cancelled() || ctl.elapsed() > search_deadline;
                let done = place_batch(&mut st, &list[i..end], &cands[part], &ctx, noise, batch_for[part], &mut reasons, &stopper);
                if done < end - i {
                    aborted = true;
                    break;
                }
                if direct {
                    if let Some(reason) = reasons.get(&list[end - 1]) {
                        hopeless.insert(part, *reason);
                    }
                }
                i = end;
            }
            if aborted {
                snapshot.restore(&mut st);
                reasons = snapshot_reasons;
                continue; // the loop head records why we stop
            }
            rounds += 1;
            let obj = Objective::of(&st, prep);
            if obj.better_than(&best) {
                best = obj;
                stall = 0;
            } else {
                snapshot.restore(&mut st);
                reasons = snapshot_reasons;
                stall += 1;
            }
            let (placed, hmm, dens) = live(&st);
            ctl.report(Stage::Pack, 0.5 + 0.2 * (stall as f32 / params.tuning.stall_rounds.max(1) as f32), "Improving the layout", placed, hmm, dens, rounds);
        }
    }
    let pack_seconds = t_pack.elapsed().as_secs_f64();

    // ---- refinement and conversion to print voxels -----------------------------
    let t_refine = Instant::now();
    let limits = multistep::drop_limits(&st.placed, geo.g);
    let items: Vec<crate::refine::RItem> = st
        .placed
        .iter()
        .zip(limits)
        .map(|(p, limit)| {
            let (part, copy) = prep.instances[p.inst as usize];
            crate::refine::RItem {
                placement: Placement {
                    part,
                    copy,
                    rotation: p.cp.rot,
                    translation: [
                        (geo.origin + p.q[0] as i64 * geo.k) as i32,
                        (geo.origin + p.q[1] as i64 * geo.k) as i32,
                        (geo.origin + p.q[2] as i64 * geo.k) as i32,
                    ],
                },
                escape: p.esc,
                floor: geo.origin + limit.map_or(0, |cells| (p.q[2] as i64 - cells as i64) * geo.k),
            }
        })
        .collect();
    let placements: Vec<Placement> = if params.tuning.refine && !ctl.cancelled() && !(only_floor.is_some() && interrupted) {
        crate::refine::run(prep, &ctx.geo, items, ctl, params.time_budget_s * 0.95).0
    } else {
        items.into_iter().map(|i| i.placement).collect()
    };
    let refine_seconds = t_refine.elapsed().as_secs_f64();

    let mut layout = Layout { placements, unplaced: Vec::new() };
    let mut un: Vec<(u32, UnplacedReason)> = reasons.into_iter().collect();
    un.sort_by_key(|e| e.0);
    for (inst, reason) in un {
        let (part, copy) = prep.instances[inst as usize];
        let detail = match reason {
            UnplacedReason::NoSpace => "no free position was found for it".to_string(),
            UnplacedReason::NotRemovable => "every free position would trap it behind other parts".to_string(),
            UnplacedReason::NotAttempted => "the run stopped before it was tried".to_string(),
            UnplacedReason::TooLarge => "it does not fit the build volume".to_string(),
        };
        layout.unplaced.push(UnplacedPart { part, copy, reason, detail });
    }
    // Parts that fit the volume but not the packing grid.
    for (i, &(part, copy)) in prep.instances.iter().enumerate() {
        let _ = i;
        if !prep.fits[part as usize].is_empty() && cands[part as usize].is_empty() && !layout.unplaced.iter().any(|u| u.part == part && u.copy == copy) {
            layout.unplaced.push(UnplacedPart {
                part,
                copy,
                reason: UnplacedReason::NoSpace,
                detail: "it only just fits the build volume and cannot be placed on the packing grid; reduce the wall margin or the packing cell size".into(),
            });
        }
    }
    PackResult { layout, rounds, stop_reason: stop, pack_seconds, refine_seconds, grid: None }
}
