//! The verifier's own exact voxelizer.
//!
//! Definition (decision 5): cell (i,j,k) of size `c` is the open cube
//! `(i·c,(i+1)·c) × (j·c,(j+1)·c) × (k·c,(k+1)·c)`. It is occupied if the
//! closed solid intersects it, which holds exactly when either
//!   (a) some triangle of the mesh intersects the open cube, or
//!   (b) the cube's centre is inside the solid (non-zero winding number).
//!
//! Everything is integer arithmetic on the 1 nm lattice (i128 products), so
//! there is no tolerance. The method is deliberately plain: a generic
//! triangle / open-box separating-axis test driven by octree descent, and a
//! ray cast along +Z with a symbolic-perturbation tie rule for (b). The
//! packer has its own, differently structured voxelizer; the test suite
//! checks that the two agree bit for bit.

use crate::bitvol::BitVol;
use pn_model::Mesh;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Cells per brick edge.
pub const B: i64 = 64;
const WORDS: usize = 4096;

/// Global count of cached bit bricks and its limit (32 KiB each).
static CACHED_BRICKS: AtomicUsize = AtomicUsize::new(0);
static BRICK_LIMIT: AtomicUsize = AtomicUsize::new(8192);
/// Global count of cached column-crossing tables (up to ~0.3 MiB each).
static CACHED_COLS: AtomicUsize = AtomicUsize::new(0);
const COLS_LIMIT: usize = 768;
/// Triangles are binned on coarse cells of this many bricks per edge; the
/// triangles of a single brick are found from its coarse cell on demand.
/// (Binning every brick of every part at print resolution cost gigabytes on
/// the Stress scenario.)
const CB: i64 = 4;

/// Set the brick cache budget in MiB (shared by all shapes).
pub fn set_brick_cache_mb(mb: usize) {
    BRICK_LIMIT.store((mb * 32).max(64), Ordering::Relaxed);
}

/// A rotated part in its canonical frame: bounding-box minimum at the origin.
pub struct Solid {
    pub v: Vec<[i64; 3]>,
    pub t: Vec<[u32; 3]>,
    pub ext: [i64; 3],
}

impl Solid {
    /// Apply rotation `rot` to the mesh and normalise the bounding-box
    /// minimum to the origin. Written independently of
    /// `pn_model::rotate_canonical`; the two must agree exactly.
    pub fn from_mesh(mesh: &Mesh, rot: u16) -> Solid {
        let m = pn_model::rotation_matrix(rot);
        let integral = m.iter().flatten().all(|e| *e == e.round());
        let mut v: Vec<[i64; 3]> = Vec::with_capacity(mesh.vertices.len());
        for p in &mesh.vertices {
            let mut q = [0i64; 3];
            for r in 0..3 {
                q[r] = if integral {
                    m[r][0] as i64 * p[0] as i64 + m[r][1] as i64 * p[1] as i64 + m[r][2] as i64 * p[2] as i64
                } else {
                    (m[r][0] * p[0] as f64 + m[r][1] * p[1] as f64 + m[r][2] * p[2] as f64).round() as i64
                };
            }
            v.push(q);
        }
        let mut lo = [i64::MAX; 3];
        let mut hi = [i64::MIN; 3];
        for q in &v {
            for a in 0..3 {
                lo[a] = lo[a].min(q[a]);
                hi[a] = hi[a].max(q[a]);
            }
        }
        if v.is_empty() {
            lo = [0; 3];
            hi = [0; 3];
        }
        for q in v.iter_mut() {
            for a in 0..3 {
                q[a] -= lo[a];
            }
        }
        Solid { v, t: mesh.triangles.clone(), ext: [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]] }
    }

    #[inline]
    fn tri(&self, i: u32) -> [[i64; 3]; 3] {
        let t = self.t[i as usize];
        [self.v[t[0] as usize], self.v[t[1] as usize], self.v[t[2] as usize]]
    }

    /// Number of cells of size `cell` the solid spans along each axis.
    pub fn dims(&self, cell: i64) -> [i64; 3] {
        let mut d = [1i64; 3];
        for a in 0..3 {
            d[a] = ((self.ext[a] + cell - 1) / cell).max(1);
        }
        d
    }
}

/// Exact test: does the closed triangle intersect the open axis-aligned cube
/// with minimum corner `bmin` and edge `size`?
pub fn tri_open_box(tri: &[[i64; 3]; 3], bmin: [i64; 3], size: i64) -> bool {
    // Work relative to the box minimum corner.
    let mut p = [[0i128; 3]; 3];
    for i in 0..3 {
        for a in 0..3 {
            p[i][a] = (tri[i][a] - bmin[a]) as i128;
        }
    }
    let s = size as i128;
    // 1. box face normals
    for a in 0..3 {
        let lo = p[0][a].min(p[1][a]).min(p[2][a]);
        let hi = p[0][a].max(p[1][a]).max(p[2][a]);
        if !(lo < s && hi > 0) {
            return false;
        }
    }
    // 2. triangle plane
    let e1 = [p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]];
    let e2 = [p[2][0] - p[0][0], p[2][1] - p[0][1], p[2][2] - p[0][2]];
    let n = [
        e1[1] * e2[2] - e1[2] * e2[1],
        e1[2] * e2[0] - e1[0] * e2[2],
        e1[0] * e2[1] - e1[1] * e2[0],
    ];
    if n == [0, 0, 0] {
        // Zero-area triangle: all of its points lie on edges of its
        // neighbours, which are tested in their own right.
        return false;
    }
    let d0 = -(n[0] * p[0][0] + n[1] * p[0][1] + n[2] * p[0][2]);
    let mut mn = d0;
    let mut mx = d0;
    for a in 0..3 {
        let t = n[a] * s;
        if t < 0 {
            mn += t;
        } else {
            mx += t;
        }
    }
    if !(mn < 0 && mx > 0) {
        return false;
    }
    // 3. the nine edge cross products, as three 2D triangle/square tests
    for k in 0..3 {
        if n[k] == 0 {
            continue; // these axes are parallel to the plane normal: redundant
        }
        let (u, w) = ((k + 1) % 3, (k + 2) % 3);
        let sg: i128 = if n[k] > 0 { 1 } else { -1 };
        for e in 0..3 {
            let a = p[e];
            let b = p[(e + 1) % 3];
            let du = b[u] - a[u];
            let dw = b[w] - a[w];
            // E(pt) = du*(pt_w - a_w) - dw*(pt_u - a_u), made positive inside
            let ca = -sg * dw;
            let cb = sg * du;
            let cc = sg * (dw * a[u] - du * a[w]);
            let mut m = cc;
            if ca > 0 {
                m += ca * s;
            }
            if cb > 0 {
                m += cb * s;
            }
            if m <= 0 {
                return false;
            }
        }
    }
    true
}

pub enum Brick {
    Empty,
    Full,
    Bits(Box<[u64; WORDS]>),
}

/// Per brick column (bx, by): for each of the 64×64 cell columns, the
/// surface crossings of the vertical line through the cell centres.
struct Cols {
    start: Vec<u32>,
    /// (number of cell centres strictly below the crossing, orientation)
    ent: Vec<(i64, i8)>,
}

impl Cols {
    #[inline]
    fn col(&self, c: usize) -> &[(i64, i8)] {
        &self.ent[self.start[c] as usize..self.start[c + 1] as usize]
    }
}

/// One solid voxelized with cells of `m` print voxels.
pub struct Level {
    pub m: i64,
    pub cell: i64,
    pub dims: [i64; 3],
    bd: [i64; 3],
    /// Coarse-cell grid dimensions.
    cd: [i64; 3],
    /// Coarse cell -> triangles that intersect its open box.
    bins: HashMap<u64, Vec<u32>>,
    xy: HashMap<u64, Vec<u32>>,
    bricks: Mutex<HashMap<u64, Arc<Brick>>>,
    cols: Mutex<HashMap<u64, Arc<Cols>>>,
}

fn floor_div(a: i64, b: i64) -> i64 {
    a.div_euclid(b)
}

/// Index range of size-`s` open intervals `(i·s,(i+1)·s)` that meet the
/// closed interval `[lo, hi]`.
fn open_range(lo: i64, hi: i64, s: i64) -> (i64, i64) {
    // i·s < hi  and  (i+1)·s > lo
    let first = floor_div(lo, s);
    let last = -floor_div(-hi, s) - 1; // ceil(hi/s) - 1
    (first, last)
}

impl Drop for Level {
    /// Give this level's share of the cache limits back.
    #[allow(deprecated)] // `fetch_update` has a new name in the newest Rust only
    fn drop(&mut self) {
        let give_back = |count: &AtomicUsize, n: usize| {
            let _ = count.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |c| Some(c.saturating_sub(n)));
        };
        if let Ok(map) = self.bricks.get_mut() {
            give_back(&CACHED_BRICKS, map.values().filter(|v| matches!(***v, Brick::Bits(_))).count());
        }
        if let Ok(map) = self.cols.get_mut() {
            give_back(&CACHED_COLS, map.len());
        }
    }
}

impl Level {
    pub fn new(solid: &Solid, voxel_nm: i64, m: i64) -> Level {
        let cell = voxel_nm * m;
        let dims = solid.dims(cell);
        let bd = [(dims[0] + B - 1) / B, (dims[1] + B - 1) / B, (dims[2] + B - 1) / B];
        let bs = cell * B;
        let mut bins: HashMap<u64, Vec<u32>> = HashMap::new();
        let mut xy: HashMap<u64, Vec<u32>> = HashMap::new();
        let mut stack: Vec<([i64; 3], i64)> = Vec::new();
        // coarse-cell grid for triangle binning
        let cd = [(bd[0] + CB - 1) / CB, (bd[1] + CB - 1) / CB, (bd[2] + CB - 1) / CB];
        let mut root = 1i64;
        while root < cd[0].max(cd[1]).max(cd[2]) {
            root *= 2;
        }
        for ti in 0..solid.t.len() as u32 {
            let tri = solid.tri(ti);
            let mut lo = [i64::MAX; 3];
            let mut hi = [i64::MIN; 3];
            for p in &tri {
                for a in 0..3 {
                    lo[a] = lo[a].min(p[a]);
                    hi[a] = hi[a].max(p[a]);
                }
            }
            // XY footprints for the ray cast (closed overlap, conservative).
            let nz = (tri[1][0] - tri[0][0]) as i128 * (tri[2][1] - tri[0][1]) as i128
                - (tri[1][1] - tri[0][1]) as i128 * (tri[2][0] - tri[0][0]) as i128;
            if nz != 0 {
                let x0 = floor_div(lo[0], bs).max(0);
                let x1 = floor_div(hi[0], bs).min(bd[0] - 1);
                let y0 = floor_div(lo[1], bs).max(0);
                let y1 = floor_div(hi[1], bs).min(bd[1] - 1);
                for by in y0..=y1 {
                    for bx in x0..=x1 {
                        xy.entry((by * bd[0] + bx) as u64).or_default().push(ti);
                    }
                }
            }
            // Coarse cells (CB bricks per edge) whose open box the triangle
            // intersects.
            let cs = bs * CB;
            let mut r0 = [0i64; 3];
            let mut r1 = [0i64; 3];
            let mut count: i64 = 1;
            let mut empty = false;
            for a in 0..3 {
                let (f, l) = open_range(lo[a], hi[a], cs);
                r0[a] = f.max(0);
                r1[a] = l.min(cd[a] - 1);
                if r1[a] < r0[a] {
                    empty = true;
                }
                count = count.saturating_mul((r1[a] - r0[a] + 1).max(0));
            }
            if empty {
                continue;
            }
            if count <= 64 {
                for cz in r0[2]..=r1[2] {
                    for cy in r0[1]..=r1[1] {
                        for cx in r0[0]..=r1[0] {
                            if tri_open_box(&tri, [cx * cs, cy * cs, cz * cs], cs) {
                                bins.entry(((cz * cd[1] + cy) * cd[0] + cx) as u64).or_default().push(ti);
                            }
                        }
                    }
                }
            } else {
                stack.clear();
                stack.push(([0, 0, 0], root));
                while let Some((o, size)) = stack.pop() {
                    if (0..3).any(|a| o[a] > r1[a] || o[a] + size - 1 < r0[a]) {
                        continue;
                    }
                    if !tri_open_box(&tri, [o[0] * cs, o[1] * cs, o[2] * cs], size * cs) {
                        continue;
                    }
                    if size == 1 {
                        bins.entry(((o[2] * cd[1] + o[1]) * cd[0] + o[0]) as u64).or_default().push(ti);
                    } else {
                        let h = size / 2;
                        for c in 0..8 {
                            stack.push(([o[0] + (c & 1) * h, o[1] + ((c >> 1) & 1) * h, o[2] + ((c >> 2) & 1) * h], h));
                        }
                    }
                }
            }
        }
        Level { m, cell, dims, bd, cd, bins, xy, bricks: Mutex::new(HashMap::new()), cols: Mutex::new(HashMap::new()) }
    }

    fn cols_for(&self, solid: &Solid, bx: i64, by: i64) -> Arc<Cols> {
        let key = (by * self.bd[0] + bx) as u64;
        if let Some(c) = self.cols.lock().unwrap().get(&key) {
            return c.clone();
        }
        let c = Arc::new(self.build_cols(solid, bx, by));
        let mut map = self.cols.lock().unwrap();
        if CACHED_COLS.load(Ordering::Relaxed) >= COLS_LIMIT {
            let n = map.len();
            map.clear();
            CACHED_COLS.fetch_sub(n.min(CACHED_COLS.load(Ordering::Relaxed)), Ordering::Relaxed);
        }
        if map.insert(key, c.clone()).is_none() {
            CACHED_COLS.fetch_add(1, Ordering::Relaxed);
        }
        c
    }

    /// Ray cast along +Z through every cell centre of brick column (bx, by).
    /// Coordinates are doubled so that centres are integers.
    fn build_cols(&self, solid: &Solid, bx: i64, by: i64) -> Cols {
        let n = (B * B) as usize;
        let mut counts = vec![0u32; n + 1];
        let mut raw: Vec<(u32, i64, i8)> = Vec::new();
        let c = self.cell as i128;
        if let Some(list) = self.xy.get(&((by * self.bd[0] + bx) as u64)) {
            for &ti in list {
                let t = solid.tri(ti);
                let a = [2 * t[0][0] as i128, 2 * t[0][1] as i128, 2 * t[0][2] as i128];
                let mut b = [2 * t[1][0] as i128, 2 * t[1][1] as i128, 2 * t[1][2] as i128];
                let mut d = [2 * t[2][0] as i128, 2 * t[2][1] as i128, 2 * t[2][2] as i128];
                let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
                let e2 = [d[0] - a[0], d[1] - a[1], d[2] - a[2]];
                let nx = e1[1] * e2[2] - e1[2] * e2[1];
                let ny = e1[2] * e2[0] - e1[0] * e2[2];
                let nz = e1[0] * e2[1] - e1[1] * e2[0];
                if nz == 0 {
                    continue;
                }
                let sign: i8 = if nz > 0 { 1 } else { -1 };
                if nz < 0 {
                    std::mem::swap(&mut b, &mut d); // counter-clockwise in XY
                }
                let minx = a[0].min(b[0]).min(d[0]);
                let maxx = a[0].max(b[0]).max(d[0]);
                let miny = a[1].min(b[1]).min(d[1]);
                let maxy = a[1].max(b[1]).max(d[1]);
                // cell i has doubled centre (2i+1)·c
                let i0 = ((minx.div_euclid(2 * c)) as i64 - 1).max(bx * B);
                let i1 = ((maxx.div_euclid(2 * c)) as i64 + 1).min(bx * B + B - 1);
                let j0 = ((miny.div_euclid(2 * c)) as i64 - 1).max(by * B);
                let j1 = ((maxy.div_euclid(2 * c)) as i64 + 1).min(by * B + B - 1);
                let edges = [(a, b), (b, d), (d, a)];
                // plane: z·nz = a.z·nz − nx(x−a.x) − ny(y−a.y), denominator made positive
                let (dn, sgn) = if nz > 0 { (nz, 1i128) } else { (-nz, -1i128) };
                for j in j0..=j1 {
                    let cy = (2 * j as i128 + 1) * c;
                    for i in i0..=i1 {
                        let cx = (2 * i as i128 + 1) * c;
                        let mut inside = true;
                        for (p, q) in &edges {
                            let dx = q[0] - p[0];
                            let dy = q[1] - p[1];
                            let e = dx * (cy - p[1]) - dy * (cx - p[0]);
                            if !(e > 0 || (e == 0 && (dy < 0 || (dy == 0 && dx > 0)))) {
                                inside = false;
                                break;
                            }
                        }
                        if !inside {
                            continue;
                        }
                        let num = sgn * (a[2] * nz - nx * (cx - a[0]) - ny * (cy - a[1]));
                        // centres k with (2k+1)·c·dn < num
                        let q = (num - c * dn + 2 * c * dn - 1).div_euclid(2 * c * dn);
                        let cnt = q.max(0) as i64;
                        let col = ((j - by * B) * B + (i - bx * B)) as u32;
                        raw.push((col, cnt, sign));
                        counts[col as usize + 1] += 1;
                    }
                }
            }
        }
        for i in 0..n {
            counts[i + 1] += counts[i];
        }
        let mut ent = vec![(0i64, 0i8); raw.len()];
        let mut next = counts.clone();
        for (col, cnt, sign) in raw {
            let p = next[col as usize] as usize;
            ent[p] = (cnt, sign);
            next[col as usize] += 1;
        }
        Cols { start: counts, ent }
    }

    /// The brick at brick coordinates `b` (must be inside the brick grid).
    pub fn brick(&self, solid: &Solid, b: [i64; 3]) -> Arc<Brick> {
        let key = ((b[2] * self.bd[1] + b[1]) * self.bd[0] + b[0]) as u64;
        if let Some(br) = self.bricks.lock().unwrap().get(&key) {
            return br.clone();
        }
        let br = Arc::new(self.make_brick(solid, b, key));
        let is_bits = matches!(*br, Brick::Bits(_));
        let mut map = self.bricks.lock().unwrap();
        if is_bits && CACHED_BRICKS.load(Ordering::Relaxed) >= BRICK_LIMIT.load(Ordering::Relaxed) {
            let dropped = map.values().filter(|v| matches!(***v, Brick::Bits(_))).count();
            map.clear();
            CACHED_BRICKS.fetch_sub(dropped.min(CACHED_BRICKS.load(Ordering::Relaxed)), Ordering::Relaxed);
        }
        if map.insert(key, br.clone()).is_none() && is_bits {
            CACHED_BRICKS.fetch_add(1, Ordering::Relaxed);
        }
        br
    }

    fn make_brick(&self, solid: &Solid, b: [i64; 3], key: u64) -> Brick {
        let cols = self.cols_for(solid, b[0], b[1]);
        let z0 = b[2] * B;
        let _ = key;
        // The triangles of this brick: those of its coarse cell that
        // intersect the brick's own open box.
        let bs = self.cell * B;
        let ckey = (((b[2] / CB) * self.cd[1] + b[1] / CB) * self.cd[0] + b[0] / CB) as u64;
        let tris: Option<Vec<u32>> = self.bins.get(&ckey).map(|l| l.iter().copied().filter(|&ti| tri_open_box(&solid.tri(ti), [b[0] * bs, b[1] * bs, b[2] * bs], bs)).collect::<Vec<u32>>()).filter(|v| !v.is_empty());
        if tris.is_none() {
            let w: i32 = cols.col(0).iter().filter(|e| e.0 > z0).map(|e| e.1 as i32).sum();
            return if w != 0 { Brick::Full } else { Brick::Empty };
        }
        let mut bits: Box<[u64; WORDS]> = vec![0u64; WORDS].into_boxed_slice().try_into().unwrap();
        // (b) centres inside the solid
        let mut diff = [0i32; 65];
        for c in 0..(B * B) as usize {
            let ents = cols.col(c);
            if ents.is_empty() {
                continue;
            }
            diff.iter_mut().for_each(|d| *d = 0);
            let mut any = false;
            for &(cnt, sign) in ents {
                let lim = (cnt - z0).clamp(0, B) as usize;
                if lim > 0 {
                    diff[0] += sign as i32;
                    diff[lim] -= sign as i32;
                    any = true;
                }
            }
            if !any {
                continue;
            }
            let (x, y) = (c % B as usize, c / B as usize);
            let mut w = 0i32;
            for k in 0..B as usize {
                w += diff[k];
                if w != 0 {
                    bits[k * B as usize + y] |= 1u64 << x;
                }
            }
        }
        // (a) cells a triangle passes through: octree descent to single cells
        let origin = [b[0] * B, b[1] * B, b[2] * B];
        let mut stack: Vec<([i64; 3], i64)> = Vec::with_capacity(64);
        for &ti in tris.as_ref().unwrap() {
            let tri = solid.tri(ti);
            stack.clear();
            stack.push((origin, B));
            while let Some((o, size)) = stack.pop() {
                if !tri_open_box(&tri, [o[0] * self.cell, o[1] * self.cell, o[2] * self.cell], size * self.cell) {
                    continue;
                }
                if size == 1 {
                    let (x, y, z) = ((o[0] - origin[0]) as usize, (o[1] - origin[1]) as usize, (o[2] - origin[2]) as usize);
                    bits[z * B as usize + y] |= 1u64 << x;
                } else {
                    let h = size / 2;
                    for c in 0..8 {
                        stack.push(([o[0] + (c & 1) * h, o[1] + ((c >> 1) & 1) * h, o[2] + ((c >> 2) & 1) * h], h));
                    }
                }
            }
        }
        if bits.iter().all(|w| *w == 0) {
            Brick::Empty
        } else if bits.iter().all(|w| *w == u64::MAX) {
            Brick::Full
        } else {
            Brick::Bits(bits)
        }
    }

    /// Occupancy of the cell box starting at `origin` (level cells, part
    /// frame) with the given dimensions. Cells outside the solid's own grid
    /// are empty.
    pub fn extract(&self, solid: &Solid, origin: [i64; 3], dims: [usize; 3]) -> BitVol {
        let mut out = BitVol::new(dims[0], dims[1], dims[2]);
        if dims.iter().any(|d| *d == 0) {
            return out;
        }
        let lo = [origin[0].max(0), origin[1].max(0), origin[2].max(0)];
        let hi = [
            (origin[0] + dims[0] as i64).min(self.dims[0]),
            (origin[1] + dims[1] as i64).min(self.dims[1]),
            (origin[2] + dims[2] as i64).min(self.dims[2]),
        ];
        if (0..3).any(|a| hi[a] <= lo[a]) {
            return out;
        }
        for bz in lo[2] / B..=(hi[2] - 1) / B {
            for by in lo[1] / B..=(hi[1] - 1) / B {
                for bx in lo[0] / B..=(hi[0] - 1) / B {
                    let br = self.brick(solid, [bx, by, bz]);
                    if matches!(*br, Brick::Empty) {
                        continue;
                    }
                    let z_lo = lo[2].max(bz * B);
                    let z_hi = hi[2].min(bz * B + B);
                    let y_lo = lo[1].max(by * B);
                    let y_hi = hi[1].min(by * B + B);
                    // X clip inside the brick
                    let x_lo = lo[0].max(bx * B) - bx * B;
                    let x_hi = hi[0].min(bx * B + B) - bx * B;
                    let xmask = if x_hi - x_lo == 64 { u64::MAX } else { ((1u64 << (x_hi - x_lo)) - 1) << x_lo };
                    let off = bx * B - origin[0];
                    for z in z_lo..z_hi {
                        for y in y_lo..y_hi {
                            let w = match &*br {
                                Brick::Full => u64::MAX,
                                Brick::Bits(bits) => bits[((z - bz * B) * B + (y - by * B)) as usize],
                                Brick::Empty => 0,
                            } & xmask;
                            out.or_word((y - origin[1]) as usize, (z - origin[2]) as usize, off, w);
                        }
                    }
                }
            }
        }
        out
    }

    /// Reference voxelization of a single cell, straight from the
    /// definition. Slow; used to cross-check `brick`/`extract` in tests.
    pub fn cell_reference(&self, solid: &Solid, c: [i64; 3]) -> bool {
        let bmin = [c[0] * self.cell, c[1] * self.cell, c[2] * self.cell];
        for ti in 0..solid.t.len() as u32 {
            if tri_open_box(&solid.tri(ti), bmin, self.cell) {
                return true;
            }
        }
        // winding number at the centre, doubled coordinates
        let p = [(2 * c[0] + 1) as i128 * self.cell as i128, (2 * c[1] + 1) as i128 * self.cell as i128, (2 * c[2] + 1) as i128 * self.cell as i128];
        let mut wn = 0i32;
        for ti in 0..solid.t.len() as u32 {
            let t = solid.tri(ti);
            let a = [2 * t[0][0] as i128, 2 * t[0][1] as i128, 2 * t[0][2] as i128];
            let mut b = [2 * t[1][0] as i128, 2 * t[1][1] as i128, 2 * t[1][2] as i128];
            let mut d = [2 * t[2][0] as i128, 2 * t[2][1] as i128, 2 * t[2][2] as i128];
            let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let e2 = [d[0] - a[0], d[1] - a[1], d[2] - a[2]];
            let nx = e1[1] * e2[2] - e1[2] * e2[1];
            let ny = e1[2] * e2[0] - e1[0] * e2[2];
            let nz = e1[0] * e2[1] - e1[1] * e2[0];
            if nz == 0 {
                continue;
            }
            if nz < 0 {
                std::mem::swap(&mut b, &mut d);
            }
            let mut inside = true;
            for (s, e) in [(a, b), (b, d), (d, a)] {
                let dx = e[0] - s[0];
                let dy = e[1] - s[1];
                let f = dx * (p[1] - s[1]) - dy * (p[0] - s[0]);
                if !(f > 0 || (f == 0 && (dy < 0 || (dy == 0 && dx > 0)))) {
                    inside = false;
                    break;
                }
            }
            if !inside {
                continue;
            }
            // is the plane above the point?  z_hit·nz = a.z·nz − nx(px−ax) − ny(py−ay)
            let lhs = a[2] * nz - nx * (p[0] - a[0]) - ny * (p[1] - a[1]);
            let above = if nz > 0 { lhs > p[2] * nz } else { lhs < p[2] * nz };
            if above {
                wn += if nz > 0 { 1 } else { -1 };
            }
        }
        wn != 0
    }
}
