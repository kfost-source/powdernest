//! Shapes defined by a signed distance function (negative inside), sampled on
//! a regular grid and extracted with marching tetrahedra.
//!
//! Each grid cube is split into the six tetrahedra that share its main
//! diagonal. That split is the same in every cube, so neighbouring cubes
//! agree on their common face, and a tetrahedron has no ambiguous sign
//! pattern: the extracted surface is closed and manifold by construction.

use crate::fm;
use crate::mb::{largest_component, MB};
use crate::rng::Rng;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

/// Samples closer to zero than this are moved to it, so no vertex value is
/// exactly on the surface.
const NUDGE: f64 = 1e-6;
/// Surface vertices stay this far (as a fraction of the edge) from the grid
/// points, so vertices never coincide and triangles never collapse.
const T_MIN: f64 = 0.02;

/// Hasher for the edge-keyed vertex map (one `u64` key per lookup). Fixed, so
/// the map behaves the same in every run; the output does not depend on the
/// map's iteration order in any case.
#[derive(Default)]
struct EdgeHasher(u64);

impl Hasher for EdgeHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(b as u64);
        }
    }
    fn write_u64(&mut self, x: u64) {
        let mut z = (self.0 ^ x).wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        self.0 = z ^ (z >> 31);
    }
}

type EdgeMap = HashMap<u64, u32, BuildHasherDefault<EdgeHasher>>;

/// The six tetrahedra of a cube (corner bit 0 = x, 1 = y, 2 = z), each
/// positively oriented: det(v1 - v0, v2 - v0, v3 - v0) > 0.
const TETS: [[usize; 4]; 6] = [
    [0, 1, 3, 7],
    [0, 2, 6, 7],
    [0, 4, 5, 7],
    [0, 3, 2, 7],
    [0, 5, 1, 7],
    [0, 6, 4, 7],
];

/// For an inside-mask of a tetrahedron: its vertices as an even permutation
/// with the inside ones first, and the number of inside vertices.
fn tet_order(mask: usize) -> ([usize; 4], usize) {
    let mut p = [0usize; 4];
    let mut n = 0;
    for i in 0..4 {
        if mask >> i & 1 == 1 {
            p[n] = i;
            n += 1;
        }
    }
    let inside = n;
    for i in 0..4 {
        if mask >> i & 1 == 0 {
            p[n] = i;
            n += 1;
        }
    }
    let mut inv = 0;
    for i in 0..4 {
        for j in i + 1..4 {
            if p[i] > p[j] {
                inv += 1;
            }
        }
    }
    if inv % 2 == 1 {
        match inside {
            1 | 2 => p.swap(2, 3),
            3 => p.swap(0, 1),
            _ => {}
        }
    }
    (p, inside)
}

struct Extractor<'a> {
    vals: &'a [f64],
    sx: usize,
    sy: usize,
    org: [f64; 3],
    h: f64,
    map: EdgeMap,
    out: MB,
}

impl Extractor<'_> {
    fn pos(&self, idx: u32) -> [f64; 3] {
        let i = idx as usize;
        let x = i % self.sx;
        let y = (i / self.sx) % self.sy;
        let z = i / (self.sx * self.sy);
        [
            self.org[0] + x as f64 * self.h,
            self.org[1] + y as f64 * self.h,
            self.org[2] + z as f64 * self.h,
        ]
    }

    /// The surface vertex on the grid edge a-b, created on first use.
    fn edge(&mut self, a: u32, b: u32) -> u32 {
        let (a, b) = if a < b { (a, b) } else { (b, a) };
        let key = ((a as u64) << 32) | b as u64;
        if let Some(&v) = self.map.get(&key) {
            return v;
        }
        let (va, vb) = (self.vals[a as usize], self.vals[b as usize]);
        let t = (va / (va - vb)).clamp(T_MIN, 1.0 - T_MIN);
        let (pa, pb) = (self.pos(a), self.pos(b));
        let v = self.out.v([
            pa[0] + t * (pb[0] - pa[0]),
            pa[1] + t * (pb[1] - pa[1]),
            pa[2] + t * (pb[2] - pa[2]),
        ]);
        self.map.insert(key, v);
        v
    }
}

/// Extract the zero level set of `f` inside the box `lo..hi`, which must
/// contain the solid. `res` is the number of grid cells along the longest
/// axis, including one cell of padding on each side. Returns the largest
/// solid component, outward wound, or `None` if there is none.
pub fn mesh_sdf<F: Fn([f64; 3]) -> f64>(
    f: &F,
    lo: [f64; 3],
    hi: [f64; 3],
    res: usize,
) -> Option<MB> {
    largest_component(extract(f, lo, hi, res)?)
}

/// The whole level set: every shell, outward wound, stray pieces and
/// enclosed voids included.
fn extract<F: Fn([f64; 3]) -> f64>(f: &F, lo: [f64; 3], hi: [f64; 3], res: usize) -> Option<MB> {
    let res = res.clamp(8, 96);
    let ext = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
    let me = ext[0].max(ext[1]).max(ext[2]);
    if !(me.is_finite() && me > 0.0 && ext[0] > 0.0 && ext[1] > 0.0 && ext[2] > 0.0) {
        return None;
    }
    let h = me / (res as f64 - 2.0);
    let mut n = [0usize; 3];
    let mut org = [0.0f64; 3];
    for a in 0..3 {
        let cells = (((ext[a] / h).ceil() as usize).max(1) + 2).min(res + 1);
        n[a] = cells;
        org[a] = lo[a] - 0.5 * (cells as f64 * h - ext[a]);
    }
    let (sx, sy, sz) = (n[0] + 1, n[1] + 1, n[2] + 1);
    let mut vals = vec![0.0f64; sx * sy * sz];
    let mut any_inside = false;
    for k in 0..sz {
        let z = org[2] + k as f64 * h;
        for j in 0..sy {
            let y = org[1] + j as f64 * h;
            let row = sx * (j + sy * k);
            let edge_row = k == 0 || k == sz - 1 || j == 0 || j == sy - 1;
            for i in 0..sx {
                let mut v = f([org[0] + i as f64 * h, y, z]);
                if !v.is_finite() {
                    v = 1.0;
                }
                if v.abs() < NUDGE {
                    v = NUDGE;
                }
                if (edge_row || i == 0 || i == sx - 1) && v < 0.0 {
                    v = NUDGE; // the surface must never reach the grid boundary
                }
                any_inside |= v < 0.0;
                vals[row + i] = v;
            }
        }
    }
    if !any_inside {
        return None;
    }
    let mut order = [([0usize; 4], 0usize); 16];
    for (mask, o) in order.iter_mut().enumerate() {
        *o = tet_order(mask);
    }
    let mut off = [0u32; 8];
    for (c, o) in off.iter_mut().enumerate() {
        *o = ((c & 1) + sx * ((c >> 1 & 1) + sy * (c >> 2 & 1))) as u32;
    }
    let mut ex = Extractor {
        vals: &vals,
        sx,
        sy,
        org,
        h,
        map: EdgeMap::default(),
        out: MB::new(),
    };
    for k in 0..n[2] {
        for j in 0..n[1] {
            for i in 0..n[0] {
                let base = (i + sx * (j + sy * k)) as u32;
                let mut cube = 0usize;
                for (c, o) in off.iter().enumerate() {
                    if vals[(base + o) as usize] < 0.0 {
                        cube |= 1 << c;
                    }
                }
                if cube == 0 || cube == 255 {
                    continue;
                }
                for tet in &TETS {
                    let mut mask = 0usize;
                    for (q, &c) in tet.iter().enumerate() {
                        mask |= (cube >> c & 1) << q;
                    }
                    let (p, inside) = order[mask];
                    let g = |q: usize| base + off[tet[p[q]]];
                    match inside {
                        1 => {
                            let a = ex.edge(g(0), g(1));
                            let b = ex.edge(g(0), g(2));
                            let c = ex.edge(g(0), g(3));
                            ex.out.tri(a, b, c);
                        }
                        2 => {
                            let a = ex.edge(g(0), g(2));
                            let b = ex.edge(g(0), g(3));
                            let c = ex.edge(g(1), g(3));
                            let d = ex.edge(g(1), g(2));
                            ex.out.quad(a, b, c, d);
                        }
                        3 => {
                            let a = ex.edge(g(0), g(3));
                            let b = ex.edge(g(1), g(3));
                            let c = ex.edge(g(2), g(3));
                            ex.out.tri(a, b, c);
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    Some(ex.out)
}

/// `mesh_sdf`, followed by a second pass on a tighter box when the solid
/// turned out to fill only part of the first one.
fn mesh_fit<F: Fn([f64; 3]) -> f64>(f: &F, lo: [f64; 3], hi: [f64; 3], res: usize) -> Option<MB> {
    let m = mesh_sdf(f, lo, hi, res)?;
    let (blo, bhi) = m.bbox()?;
    let grid = (hi[0] - lo[0]).max(hi[1] - lo[1]).max(hi[2] - lo[2]);
    let got = (bhi[0] - blo[0]).max(bhi[1] - blo[1]).max(bhi[2] - blo[2]);
    if got >= 0.7 * grid {
        return Some(m);
    }
    let pad = 2.0 * grid / (res as f64 - 2.0);
    let lo2 = [blo[0] - pad, blo[1] - pad, blo[2] - pad];
    let hi2 = [bhi[0] + pad, bhi[1] + pad, bhi[2] + pad];
    mesh_sdf(f, lo2, hi2, res).or(Some(m))
}

fn len3(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

/// Analytic stand-in, used only if an extraction yields nothing.
fn fallback() -> MB {
    crate::prim::boxm([1.0, 1.0, 1.0])
}

// ----------------------------------------------------------------- boolean

#[derive(Clone, Copy)]
enum Prim {
    Sphere {
        c: [f64; 3],
        r: f64,
    },
    Block {
        c: [f64; 3],
        h: [f64; 3],
    },
    Cyl {
        c: [f64; 3],
        axis: usize,
        r: f64,
        hh: f64,
    },
}

impl Prim {
    fn dist(&self, p: [f64; 3]) -> f64 {
        match *self {
            Prim::Sphere { c, r } => len3([p[0] - c[0], p[1] - c[1], p[2] - c[2]]) - r,
            Prim::Block { c, h } => {
                let q = [
                    (p[0] - c[0]).abs() - h[0],
                    (p[1] - c[1]).abs() - h[1],
                    (p[2] - c[2]).abs() - h[2],
                ];
                len3([q[0].max(0.0), q[1].max(0.0), q[2].max(0.0)])
                    + q[0].max(q[1]).max(q[2]).min(0.0)
            }
            Prim::Cyl { c, axis, r, hh } => {
                let d = [p[0] - c[0], p[1] - c[1], p[2] - c[2]];
                let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                let dr = (d[u] * d[u] + d[v] * d[v]).sqrt() - r;
                let da = d[axis].abs() - hh;
                dr.max(da).min(0.0) + (dr.max(0.0) * dr.max(0.0) + da.max(0.0) * da.max(0.0)).sqrt()
            }
        }
    }

    fn half(&self) -> [f64; 3] {
        match *self {
            Prim::Sphere { r, .. } => [r, r, r],
            Prim::Block { h, .. } => h,
            Prim::Cyl { axis, r, hh, .. } => {
                let mut e = [r, r, r];
                e[axis] = hh;
                e
            }
        }
    }

    fn center(&self) -> [f64; 3] {
        match *self {
            Prim::Sphere { c, .. } | Prim::Block { c, .. } | Prim::Cyl { c, .. } => c,
        }
    }

    fn bounds(&self) -> ([f64; 3], [f64; 3]) {
        let (c, e) = (self.center(), self.half());
        (
            [c[0] - e[0], c[1] - e[1], c[2] - e[2]],
            [c[0] + e[0], c[1] + e[1], c[2] + e[2]],
        )
    }

    fn min_half(&self) -> f64 {
        let e = self.half();
        e[0].min(e[1]).min(e[2])
    }

    fn random(g: &mut Rng, scale: f64, c: [f64; 3]) -> Prim {
        match g.int(0, 2) {
            0 => Prim::Sphere {
                c,
                r: scale * g.range(0.38, 0.5),
            },
            1 => Prim::Block {
                c,
                h: [
                    scale * g.range(0.28, 0.5),
                    scale * g.range(0.28, 0.5),
                    scale * g.range(0.28, 0.5),
                ],
            },
            _ => Prim::Cyl {
                c,
                axis: g.int(0, 2),
                r: scale * g.range(0.28, 0.5),
                hh: scale * g.range(0.28, 0.5),
            },
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Op {
    Union,
    Diff,
    Inter,
}

impl Op {
    fn apply(self, a: f64, b: f64) -> f64 {
        match self {
            Op::Union => a.min(b),
            Op::Diff => a.max(-b),
            Op::Inter => a.max(b),
        }
    }

    fn bounds(self, a: ([f64; 3], [f64; 3]), b: ([f64; 3], [f64; 3])) -> ([f64; 3], [f64; 3]) {
        let mut r = a;
        for k in 0..3 {
            match self {
                Op::Union => {
                    r.0[k] = a.0[k].min(b.0[k]);
                    r.1[k] = a.1[k].max(b.1[k]);
                }
                Op::Diff => {}
                Op::Inter => {
                    r.0[k] = a.0[k].max(b.0[k]);
                    r.1[k] = a.1[k].min(b.1[k]);
                }
            }
        }
        r
    }
}

/// Union, difference or intersection of two or three primitives.
pub fn s_boolean(g: &mut Rng) -> MB {
    let a = Prim::random(g, 1.0, [0.0; 3]);
    let op1 = [Op::Union, Op::Diff, Op::Inter][g.int(0, 2)];
    let reach = if op1 == Op::Inter {
        g.range(0.2, 0.6)
    } else {
        g.range(0.6, 1.1)
    };
    let d = g.unit3();
    let off = a.min_half() * reach;
    let scale_b = g.range(0.5, 0.9);
    let b = Prim::random(g, scale_b, [d[0] * off, d[1] * off, d[2] * off]);
    let third = if g.chance(0.5) {
        let op2 = if g.chance(0.5) { Op::Union } else { Op::Diff };
        let d = g.unit3();
        let off = a.min_half() * g.range(0.6, 1.1);
        let scale_c = g.range(0.35, 0.6);
        Some((
            op2,
            Prim::random(g, scale_c, [d[0] * off, d[1] * off, d[2] * off]),
        ))
    } else {
        None
    };
    let res = (if third.is_some() { 52 } else { 44 }) + 4 * g.int(0, 2);

    let f = |p: [f64; 3]| {
        let mut v = op1.apply(a.dist(p), b.dist(p));
        if let Some((op2, c)) = third {
            v = op2.apply(v, c.dist(p));
        }
        v
    };
    let mut bb = op1.bounds(a.bounds(), b.bounds());
    if let Some((op2, c)) = third {
        bb = op2.bounds(bb, c.bounds());
    }
    let ab = a.bounds();
    let a_box = (ab.1[0] - ab.0[0]) * (ab.1[1] - ab.0[1]) * (ab.1[2] - ab.0[2]);
    if let Some(m) = mesh_fit(&f, bb.0, bb.1, res) {
        // A difference or intersection can leave next to nothing.
        if m.t.len() >= 64 && m.volume() >= 0.02 * a_box {
            return m;
        }
    }
    // Fall back to the union; every primitive overlaps the first one.
    let u = |p: [f64; 3]| {
        let mut v = a.dist(p).min(b.dist(p));
        if let Some((_, c)) = third {
            v = v.min(c.dist(p));
        }
        v
    };
    let mut ub = Op::Union.bounds(a.bounds(), b.bounds());
    if let Some((_, c)) = third {
        ub = Op::Union.bounds(ub, c.bounds());
    }
    mesh_sdf(&u, ub.0, ub.1, res).unwrap_or_else(fallback)
}

// ------------------------------------------------------------------ lattice

/// Round struts along the edges of an nx x ny x nz grid of cubic cells, with
/// a ball at every node.
pub fn s_lattice(g: &mut Rng, tm: f64) -> MB {
    lattice(g, tm)
        .0
        .and_then(largest_component)
        .unwrap_or_else(fallback)
}

/// The lattice surface as extracted, and its cell counts.
fn lattice(g: &mut Rng, tm: f64) -> (Option<MB>, [usize; 3]) {
    // Largest cell count for which a strut can still be `tm` of the size.
    let mut nlim = 4usize;
    while nlim > 2 && 0.3 / (nlim as f64 + 0.45) < tm {
        nlim -= 1;
    }
    let n0 = g.int(2, 4).min(nlim);
    let n = if g.chance(0.6) {
        [n0, n0, n0]
    } else {
        [g.int(2, 4).min(nlim), g.int(2, 4).min(nlim), n0]
    };
    let nmax = n[0].max(n[1]).max(n[2]) as f64;
    // Strut diameter as a fraction of the cell pitch (pitch = 1).
    let ratio = g.range(0.2, 0.36).max(tm * (nmax + 0.54)).min(0.42);
    let r = 0.5 * ratio;
    let rn = r * if g.chance(0.6) {
        1.0
    } else {
        g.range(1.15, 1.5)
    };
    let ext = nmax + 2.0 * rn;
    // At least three grid cells across a strut, so every strut is resolved
    // and stays connected to its nodes.
    let res = ((3.3 * ext / ratio).ceil() as usize + 2).clamp(32, 64);
    let nf = [n[0] as f64, n[1] as f64, n[2] as f64];
    let f = |p: [f64; 3]| {
        let mut dn = [0.0f64; 3]; // offset from the nearest node coordinate
        let mut ds = [0.0f64; 3]; // offset from the lattice's extent
        for a in 0..3 {
            dn[a] = p[a] - p[a].round().clamp(0.0, nf[a]);
            ds[a] = p[a] - p[a].clamp(0.0, nf[a]);
        }
        let (x2, y2, z2) = (dn[0] * dn[0], dn[1] * dn[1], dn[2] * dn[2]);
        let sx = (ds[0] * ds[0] + y2 + z2).sqrt() - r;
        let sy = (x2 + ds[1] * ds[1] + z2).sqrt() - r;
        let sz = (x2 + y2 + ds[2] * ds[2]).sqrt() - r;
        let node = (x2 + y2 + z2).sqrt() - rn;
        sx.min(sy).min(sz).min(node)
    };
    let lo = [-rn; 3];
    let hi = [nf[0] + rn, nf[1] + rn, nf[2] + rn];
    (extract(&f, lo, hi, res), n)
}

// --------------------------------------------------------------------- blob

fn smin(a: f64, b: f64, k: f64) -> f64 {
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

/// Smooth organic solid: a smooth-min union of overlapping spheres, or a
/// sphere displaced by a few low-frequency waves.
pub fn s_blob(g: &mut Rng) -> MB {
    if g.chance(0.6) {
        let count = g.int(3, 7);
        let k = g.range(0.08, 0.25);
        let mut balls: Vec<([f64; 3], f64)> = vec![([0.0; 3], g.range(0.3, 0.5))];
        while balls.len() < count {
            let (pc, pr) = balls[g.int(0, balls.len() - 1)];
            let r = g.range(0.2, 0.45);
            let d = g.unit3();
            let dist = (pr + r) * g.range(0.45, 0.8);
            balls.push((
                [
                    pc[0] + d[0] * dist,
                    pc[1] + d[1] * dist,
                    pc[2] + d[2] * dist,
                ],
                r,
            ));
        }
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for (c, r) in &balls {
            for a in 0..3 {
                lo[a] = lo[a].min(c[a] - r - 0.3 * k);
                hi[a] = hi[a].max(c[a] + r + 0.3 * k);
            }
        }
        let f = |p: [f64; 3]| {
            let mut v = f64::INFINITY;
            for (i, (c, r)) in balls.iter().enumerate() {
                let d = len3([p[0] - c[0], p[1] - c[1], p[2] - c[2]]) - r;
                v = if i == 0 { d } else { smin(v, d, k) };
            }
            v
        };
        mesh_sdf(&f, lo, hi, 28 + 4 * count).unwrap_or_else(fallback)
    } else {
        let s = [1.0, g.range(0.6, 1.0), g.range(0.5, 1.0)];
        let mut waves = [([0.0f64; 3], 0.0f64, 0.0f64); 4];
        for w in waves.iter_mut() {
            let d = g.unit3();
            let freq = g.range(1.5, 4.0);
            *w = (
                [d[0] * freq, d[1] * freq, d[2] * freq],
                fm::rad(g.range(0.0, 360.0)),
                g.range(0.03, 0.075),
            );
        }
        let f = |p: [f64; 3]| {
            let q = [p[0] / s[0], p[1] / s[1], p[2] / s[2]];
            let l = len3(q);
            if l < 1e-9 {
                return -0.5;
            }
            let u = [q[0] / l, q[1] / l, q[2] / l];
            let mut rad = 1.0;
            for (w, ph, amp) in &waves {
                rad += amp * fm::sin(w[0] * u[0] + w[1] * u[1] + w[2] * u[2] + ph);
            }
            (l - 0.5 * rad) * s[2].min(s[1])
        };
        let hi = [0.66 * s[0], 0.66 * s[1], 0.66 * s[2]];
        let lo = [-hi[0], -hi[1], -hi[2]];
        mesh_fit(&f, lo, hi, g.int(36, 48)).unwrap_or_else(fallback)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// (number of connected shells, Euler characteristic V - E + F).
    fn topology(m: &MB) -> (usize, i64) {
        let mut parent: Vec<usize> = (0..m.p.len()).collect();
        fn find(p: &mut [usize], mut x: usize) -> usize {
            while p[x] != x {
                p[x] = p[p[x]];
                x = p[x];
            }
            x
        }
        let mut edges = HashSet::new();
        for t in &m.t {
            for k in 0..3 {
                let (a, b) = (t[k] as usize, t[(k + 1) % 3] as usize);
                edges.insert((a.min(b), a.max(b)));
                let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
                parent[ra] = rb;
            }
        }
        let shells = (0..m.p.len())
            .filter(|&i| find(&mut parent, i) == i)
            .count();
        (
            shells,
            m.p.len() as i64 - edges.len() as i64 + m.t.len() as i64,
        )
    }

    #[test]
    fn sphere_is_outward_and_accurate() {
        let f = |p: [f64; 3]| len3(p) - 0.5;
        let m = extract(&f, [-0.5; 3], [0.5; 3], 40).unwrap();
        assert_eq!(topology(&m), (1, 2));
        let exact = 4.0 / 3.0 * fm::PI * 0.125;
        let v = m.volume();
        assert!(
            v > 0.0 && (v - exact).abs() < 0.02 * exact,
            "volume {v} vs {exact}"
        );
    }

    #[test]
    fn shells_and_voids_are_separated() {
        // A hollow ball next to a small ball: three shells, one of them a void.
        let f = |p: [f64; 3]| {
            let l = len3(p);
            let hollow = (l - 0.5).max(0.25 - l);
            hollow.min(len3([p[0] - 0.9, p[1], p[2]]) - 0.15)
        };
        let all = extract(&f, [-0.5, -0.5, -0.5], [1.05, 0.5, 0.5], 60).unwrap();
        assert_eq!(topology(&all).0, 3);
        let kept = mesh_sdf(&f, [-0.5, -0.5, -0.5], [1.05, 0.5, 0.5], 60).unwrap();
        assert_eq!(topology(&kept), (1, 2));
        assert!(kept.volume() > all.volume());
    }

    /// Every strut must survive sampling: the extracted lattice is a single
    /// shell whose genus is the number of independent loops of the grid.
    #[test]
    fn lattice_is_one_piece_with_every_strut() {
        for tm in [0.02, 0.03, 0.05, 0.075, 0.1] {
            for seed in 0..16u64 {
                let mut g = Rng::new(seed);
                let (m, n) = lattice(&mut g, tm);
                let m = m.expect("lattice mesh");
                let nodes = ((n[0] + 1) * (n[1] + 1) * (n[2] + 1)) as i64;
                let struts = (n[0] * (n[1] + 1) * (n[2] + 1)
                    + n[1] * (n[0] + 1) * (n[2] + 1)
                    + n[2] * (n[0] + 1) * (n[1] + 1)) as i64;
                let genus = struts - nodes + 1;
                assert_eq!(
                    topology(&m),
                    (1, 2 - 2 * genus),
                    "tm {tm} seed {seed} cells {n:?}"
                );
                assert!(m.volume() > 0.0);
            }
        }
    }

    #[test]
    fn tetrahedra_are_positively_oriented_and_fill_the_cube() {
        let corner = |c: usize| [(c & 1) as f64, (c >> 1 & 1) as f64, (c >> 2 & 1) as f64];
        let mut total = 0.0;
        for t in &TETS {
            let (a, b, c, d) = (corner(t[0]), corner(t[1]), corner(t[2]), corner(t[3]));
            let (u, v, w) = (
                [b[0] - a[0], b[1] - a[1], b[2] - a[2]],
                [c[0] - a[0], c[1] - a[1], c[2] - a[2]],
                [d[0] - a[0], d[1] - a[1], d[2] - a[2]],
            );
            let det = u[0] * (v[1] * w[2] - v[2] * w[1]) - u[1] * (v[0] * w[2] - v[2] * w[0])
                + u[2] * (v[0] * w[1] - v[1] * w[0]);
            assert!(det > 0.0);
            total += det / 6.0;
        }
        assert!((total - 1.0).abs() < 1e-12);
    }
}
