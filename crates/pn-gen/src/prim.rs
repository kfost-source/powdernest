//! Analytic shapes: primitives, lathes, extrusions and sweeps, all built with
//! shared vertices.
//!
//! Shape functions work in arbitrary units with the largest dimension close
//! to 1 and leave placement, scaling and the final winding check to
//! `MB::finish`. `tm` is the smallest allowed wall thickness or clearance as
//! a fraction of the part size (2 % of the size, or 0.3 mm if that is more).

use crate::fm::{self, PI, TAU};
use crate::mb::MB;
use crate::rng::Rng;
use std::collections::HashMap;

/// Radius below which a lathe profile point lies on the axis.
const ON_AXIS: f64 = 1e-12;

/// `n` points of the unit circle, counter-clockwise from angle 0.
fn circle(n: usize) -> Vec<[f64; 2]> {
    (0..n)
        .map(|i| {
            let a = TAU * i as f64 / n as f64;
            [fm::cos(a), fm::sin(a)]
        })
        .collect()
}

/// Axis-aligned box with one corner at the origin.
pub fn boxm(d: [f64; 3]) -> MB {
    let mut m = MB::new();
    let (x, y, z) = (d[0], d[1], d[2]);
    #[rustfmt::skip]
    let corners = [
        [0.0, 0.0, 0.0], [x, 0.0, 0.0], [x, y, 0.0], [0.0, y, 0.0],
        [0.0, 0.0, z], [x, 0.0, z], [x, y, z], [0.0, y, z],
    ];
    #[rustfmt::skip]
    let faces = [
        [0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4],
        [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7],
    ];
    m.p.extend(corners);
    m.t.extend(faces);
    m
}

/// Surface of revolution about the z axis of a closed profile of (r, z)
/// points. Points with r = 0 become single vertices; the on-axis points of a
/// profile must be consecutive.
pub fn lathe(prof: &[[f64; 2]], segs: usize) -> MB {
    let segs = segs.max(3);
    let circ = circle(segs);
    let n = prof.len();
    let mut m = MB::new();
    let mut base = vec![0u32; n];
    let mut on = vec![false; n];
    for (i, q) in prof.iter().enumerate() {
        if q[0] <= ON_AXIS {
            on[i] = true;
            base[i] = m.v([0.0, 0.0, q[1]]);
        } else {
            base[i] = m.p.len() as u32;
            for c in &circ {
                m.v([q[0] * c[0], q[0] * c[1], q[1]]);
            }
        }
    }
    let ns = segs as u32;
    for i in 0..n {
        let j = (i + 1) % n;
        let (bi, bj) = (base[i], base[j]);
        match (on[i], on[j]) {
            (true, true) => {}
            (false, false) => {
                for s in 0..ns {
                    let s2 = (s + 1) % ns;
                    m.quad(bi + s, bi + s2, bj + s2, bj + s);
                }
            }
            (true, false) => {
                for s in 0..ns {
                    let s2 = (s + 1) % ns;
                    m.tri(bi, bj + s2, bj + s);
                }
            }
            (false, true) => {
                for s in 0..ns {
                    let s2 = (s + 1) % ns;
                    m.tri(bi + s, bi + s2, bj);
                }
            }
        }
    }
    m
}

fn cross2(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn dist2(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]) * (a[0] - b[0]) + (a[1] - b[1]) * (a[1] - b[1])
}

fn signed_area(p: &[[f64; 2]]) -> f64 {
    let n = p.len();
    let mut s = 0.0;
    for i in 0..n {
        let j = (i + 1) % n;
        s += p[i][0] * p[j][1] - p[j][0] * p[i][1];
    }
    0.5 * s
}

/// Ear-clipping triangulation of a simple counter-clockwise polygon without
/// holes. Uses only the polygon's own vertices, never emits a zero-area
/// triangle, and copes with collinear vertices.
pub fn triangulate(p: &[[f64; 2]]) -> Vec<[u32; 3]> {
    let n = p.len();
    let mut out = Vec::with_capacity(n.saturating_sub(2));
    if n < 3 {
        return out;
    }
    let mut lo = p[0];
    let mut hi = p[0];
    for q in p {
        for a in 0..2 {
            lo[a] = lo[a].min(q[a]);
            hi[a] = hi[a].max(q[a]);
        }
    }
    let eps = 1e-12 * dist2(lo, hi).max(1e-300);
    let mut idx: Vec<u32> = (0..n as u32).collect();
    while idx.len() > 3 {
        let m = idx.len();
        let mut best: Option<usize> = None;
        let mut best_q = 0.0f64;
        for k in 0..m {
            let (ia, ib, ic) = (idx[(k + m - 1) % m], idx[k], idx[(k + 1) % m]);
            let (a, b, c) = (p[ia as usize], p[ib as usize], p[ic as usize]);
            let cr = cross2(a, b, c);
            if cr <= eps {
                continue; // reflex or flat corner
            }
            // No other vertex may lie in or on the candidate ear.
            let mut clear = true;
            for &j in &idx {
                if j == ia || j == ib || j == ic {
                    continue;
                }
                let q = p[j as usize];
                if cross2(a, b, q) >= -eps && cross2(b, c, q) >= -eps && cross2(c, a, q) >= -eps {
                    clear = false;
                    break;
                }
            }
            if !clear {
                continue;
            }
            // Prefer the best-shaped ear, to avoid slivers.
            let q = cr / dist2(a, b).max(dist2(b, c)).max(dist2(c, a));
            if best.is_none() || q > best_q {
                best = Some(k);
                best_q = q;
            }
        }
        let k = match best {
            Some(k) => k,
            None => {
                // Not reachable for a simple polygon. Clip the most convex
                // corner so the loop still terminates.
                let mut bk = 0;
                let mut bc = f64::NEG_INFINITY;
                for k in 0..m {
                    let cr = cross2(
                        p[idx[(k + m - 1) % m] as usize],
                        p[idx[k] as usize],
                        p[idx[(k + 1) % m] as usize],
                    );
                    if cr > bc {
                        bc = cr;
                        bk = k;
                    }
                }
                bk
            }
        };
        let m = idx.len();
        let (ia, ib, ic) = (idx[(k + m - 1) % m], idx[k], idx[(k + 1) % m]);
        if cross2(p[ia as usize], p[ib as usize], p[ic as usize]) > eps {
            out.push([ia, ib, ic]);
        }
        idx.remove(k);
    }
    if cross2(p[idx[0] as usize], p[idx[1] as usize], p[idx[2] as usize]) > eps {
        out.push([idx[0], idx[1], idx[2]]);
    }
    out
}

/// Prism over a simple polygon in the xy plane, from z = 0 to z = h.
pub fn extrude(poly: &[[f64; 2]], h: f64) -> MB {
    let mut pts: Vec<[f64; 2]> = poly.to_vec();
    if signed_area(&pts) < 0.0 {
        pts.reverse();
    }
    let n = pts.len() as u32;
    let mut m = MB::new();
    for q in &pts {
        m.v([q[0], q[1], 0.0]);
    }
    for q in &pts {
        m.v([q[0], q[1], h]);
    }
    for i in 0..n {
        let j = (i + 1) % n;
        m.quad(i, j, n + j, n + i);
    }
    for t in triangulate(&pts) {
        m.tri(n + t[0], n + t[1], n + t[2]);
        m.tri(t[2], t[1], t[0]);
    }
    m
}

/// Round tube of radius `r` with `k` sides swept along a path in the xz
/// plane, given as (point, unit tangent) pairs, with flat caps.
pub fn sweep(path: &[([f64; 2], [f64; 2])], r: f64, k: usize) -> MB {
    let k = k.max(3);
    let circ = circle(k);
    let mut m = MB::new();
    for (pt, tg) in path {
        let nrm = [-tg[1], tg[0]];
        for c in &circ {
            m.v([
                pt[0] + r * c[0] * nrm[0],
                r * c[1],
                pt[1] + r * c[0] * nrm[1],
            ]);
        }
    }
    let kk = k as u32;
    let rings = path.len() as u32;
    for i in 0..rings.saturating_sub(1) {
        for s in 0..kk {
            let s2 = (s + 1) % kk;
            m.quad(i * kk + s, i * kk + s2, (i + 1) * kk + s2, (i + 1) * kk + s);
        }
    }
    if let (Some(first), Some(last)) = (path.first(), path.last()) {
        let c0 = m.v([first.0[0], 0.0, first.0[1]]);
        let c1 = m.v([last.0[0], 0.0, last.0[1]]);
        let b = (rings - 1) * kk;
        for s in 0..kk {
            let s2 = (s + 1) % kk;
            m.tri(c0, s2, s);
            m.tri(c1, b + s, b + s2);
        }
    }
    m
}

fn rect(w: f64, h: f64) -> Vec<[f64; 2]> {
    vec![[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]]
}

fn ellipse(n: usize, rx: f64, ry: f64) -> Vec<[f64; 2]> {
    circle(n).iter().map(|c| [rx * c[0], ry * c[1]]).collect()
}

// ---------------------------------------------------------------- primitives

pub fn s_box(g: &mut Rng, tm: f64) -> MB {
    let lo = tm.max(0.15);
    let mut d = [1.0, g.range(lo, 1.0), g.range(lo, 1.0)];
    match g.int(0, 3) {
        0 => {
            // close to a cube
            d[1] = g.range(0.85, 1.0);
            d[2] = g.range(0.85, 1.0);
        }
        1 => d[2] = g.range(lo, lo.max(0.4)), // slab
        _ => {}
    }
    g.shuffle(&mut d);
    boxm(d)
}

pub fn s_cylinder(g: &mut Rng) -> MB {
    let segs = g.int(16, 48);
    let h = g.range(0.25, 2.5);
    lathe(&[[0.0, 0.0], [0.5, 0.0], [0.5, h], [0.0, h]], segs)
}

fn icosphere(level: usize) -> MB {
    let t = (1.0 + 5.0f64.sqrt()) / 2.0;
    let mut m = MB::new();
    #[rustfmt::skip]
    let raw = [
        [-1.0, t, 0.0], [1.0, t, 0.0], [-1.0, -t, 0.0], [1.0, -t, 0.0],
        [0.0, -1.0, t], [0.0, 1.0, t], [0.0, -1.0, -t], [0.0, 1.0, -t],
        [t, 0.0, -1.0], [t, 0.0, 1.0], [-t, 0.0, -1.0], [-t, 0.0, 1.0],
    ];
    let unit = |q: [f64; 3]| {
        let l = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2]).sqrt();
        [q[0] / l, q[1] / l, q[2] / l]
    };
    for q in raw {
        m.v(unit(q));
    }
    #[rustfmt::skip]
    let faces = vec![
        [0, 11, 5], [0, 5, 1], [0, 1, 7], [0, 7, 10], [0, 10, 11],
        [1, 5, 9], [5, 11, 4], [11, 10, 2], [10, 7, 6], [7, 1, 8],
        [3, 9, 4], [3, 4, 2], [3, 2, 6], [3, 6, 8], [3, 8, 9],
        [4, 9, 5], [2, 4, 11], [6, 2, 10], [8, 6, 7], [9, 8, 1],
    ];
    m.t = faces;
    for _ in 0..level {
        let mut mid: HashMap<(u32, u32), u32> = HashMap::new();
        let old = std::mem::take(&mut m.t);
        let mut midpoint = |m: &mut MB, a: u32, b: u32| -> u32 {
            let key = if a < b { (a, b) } else { (b, a) };
            if let Some(&i) = mid.get(&key) {
                return i;
            }
            let (p, q) = (m.p[key.0 as usize], m.p[key.1 as usize]);
            let i = m.v(unit([p[0] + q[0], p[1] + q[1], p[2] + q[2]]));
            mid.insert(key, i);
            i
        };
        for tr in old {
            let ab = midpoint(&mut m, tr[0], tr[1]);
            let bc = midpoint(&mut m, tr[1], tr[2]);
            let ca = midpoint(&mut m, tr[2], tr[0]);
            m.t.push([tr[0], ab, ca]);
            m.t.push([tr[1], bc, ab]);
            m.t.push([tr[2], ca, bc]);
            m.t.push([ab, bc, ca]);
        }
    }
    m
}

pub fn s_sphere(g: &mut Rng) -> MB {
    if g.chance(0.65) {
        // Latitude-longitude sphere with its poles on a random axis.
        let segs = g.int(16, 48);
        let rings = (segs / 2 + g.int(0, 6)).saturating_sub(2).max(6);
        let mut prof = Vec::with_capacity(rings + 1);
        for i in 0..=rings {
            if i == 0 {
                prof.push([0.0, -1.0]);
            } else if i == rings {
                prof.push([0.0, 1.0]);
            } else {
                let a = -0.5 * PI + PI * i as f64 / rings as f64;
                prof.push([fm::cos(a), fm::sin(a)]);
            }
        }
        let mut m = lathe(&prof, segs);
        let turn = g.int(0, 2);
        for q in m.p.iter_mut() {
            q.rotate_left(turn);
        }
        m
    } else {
        // Icosphere, turned by a random rotation.
        let mut m = icosphere(g.int(1, 3));
        let (a, b) = (fm::rad(g.range(0.0, 360.0)), fm::rad(g.range(0.0, 180.0)));
        let (ca, sa, cb, sb) = (fm::cos(a), fm::sin(a), fm::cos(b), fm::sin(b));
        for q in m.p.iter_mut() {
            let (x, y) = (ca * q[0] - sa * q[1], sa * q[0] + ca * q[1]);
            let (y2, z) = (cb * y - sb * q[2], sb * y + cb * q[2]);
            *q = [x, y2, z];
        }
        m
    }
}

pub fn s_cone(g: &mut Rng) -> MB {
    let segs = g.int(16, 48);
    let h = g.range(0.4, 2.5);
    if g.chance(0.5) {
        let r2 = 0.5 * g.range(0.2, 0.7);
        lathe(&[[0.0, 0.0], [0.5, 0.0], [r2, h], [0.0, h]], segs)
    } else {
        lathe(&[[0.0, 0.0], [0.5, 0.0], [0.0, h]], segs)
    }
}

/// Torus with major radius 1 and minor radius `k`.
fn torus(k: f64, major: usize, minor: usize) -> MB {
    let prof: Vec<[f64; 2]> = circle(minor)
        .iter()
        .map(|c| [1.0 + k * c[0], k * c[1]])
        .collect();
    lathe(&prof, major)
}

pub fn s_torus(g: &mut Rng) -> MB {
    let k = g.range(0.2, 0.5);
    torus(k, g.int(24, 48), g.int(10, 20))
}

pub fn s_ring(g: &mut Rng, tm: f64) -> MB {
    // Tube diameter over part size is k / (1 + k); keep it printable.
    let kmin = (1.1 * tm / (1.0 - tm)).min(0.15);
    let k = g.range(0.05, 0.15).max(kmin);
    torus(k, g.int(32, 64), g.int(8, 12))
}

// ------------------------------------------------------- plates and rods

pub fn s_thin_plate(g: &mut Rng, tm: f64, extreme: bool) -> MB {
    let w = g.range(0.3, 1.0);
    let t = if extreme {
        g.range(0.02, 0.035)
    } else {
        g.range(0.02, 0.06)
    };
    let t = t.max(tm.min(0.06));
    let poly: Vec<[f64; 2]> = match g.int(0, 3) {
        0 => rect(1.0, w),
        1 => ellipse(g.int(24, 48), 0.5, 0.5 * w),
        2 => {
            // rectangle with clipped corners
            let c = w * g.range(0.08, 0.3);
            vec![
                [c, 0.0],
                [1.0 - c, 0.0],
                [1.0, c],
                [1.0, w - c],
                [1.0 - c, w],
                [c, w],
                [0.0, w - c],
                [0.0, c],
            ]
        }
        _ => {
            // rectangle with a notch in one long side
            let nw = g.range(0.15, 0.4);
            let nd = w * g.range(0.2, 0.5);
            let x0 = g.range(0.15, 0.85 - nw);
            vec![
                [0.0, 0.0],
                [1.0, 0.0],
                [1.0, w],
                [x0 + nw, w],
                [x0 + nw, w - nd],
                [x0, w - nd],
                [x0, w],
                [0.0, w],
            ]
        }
    };
    extrude(&poly, t)
}

pub fn s_long_rod(g: &mut Rng, tm: f64, extreme: bool) -> MB {
    let aspect = if extreme {
        g.range(18.0, 30.0)
    } else {
        g.range(10.0, 16.0)
    };
    // tm never exceeds 0.1, so the aspect ratio stays at 10:1 or more.
    let d = (1.0 / aspect).max(tm);
    match g.int(0, 3) {
        0 => {
            let r = 0.5 * d;
            lathe(&[[0.0, 0.0], [r, 0.0], [r, 1.0], [0.0, 1.0]], g.int(12, 24))
        }
        1 => extrude(&rect(d, d), 1.0),
        2 => extrude(&rect(d * g.range(1.1, 1.6), d), 1.0),
        _ => {
            // hexagon, `d` across the flats
            let rc = d / 3.0f64.sqrt();
            extrude(&ellipse(6, rc, rc), 1.0)
        }
    }
}

// ------------------------------------------------------------- extrusions

pub fn s_l_profile(g: &mut Rng, tm: f64) -> MB {
    let b = g.range(0.4, 1.0);
    let len = g.range(0.3, 2.5f64.min(0.22 / tm));
    let m = len.max(1.0);
    let t1 = g.range(0.08, 0.22).max(tm * m);
    let t2 = g.range(0.08, 0.22).max(tm * m);
    let poly = [
        [0.0, 0.0],
        [1.0, 0.0],
        [1.0, t1],
        [t2, t1],
        [t2, b],
        [0.0, b],
    ];
    extrude(&poly, len)
}

pub fn s_u_profile(g: &mut Rng, tm: f64) -> MB {
    let h = g.range(0.4, 1.2);
    let len = g.range(0.4, 3.0f64.min(0.22 / tm));
    let m = len.max(h).max(1.0);
    let lo = (tm * m).max(0.07);
    let t = g.range(lo, lo.max(0.25));
    let tb = g.range(lo, lo.max(0.22));
    let poly = [
        [0.0, 0.0],
        [1.0, 0.0],
        [1.0, h],
        [1.0 - t, h],
        [1.0 - t, tb],
        [t, tb],
        [t, h],
        [0.0, h],
    ];
    extrude(&poly, len)
}

/// L bracket with one or two gusset ribs, or a gusset across the full width.
pub fn s_bracket(g: &mut Rng, tm: f64) -> MB {
    let b = g.range(0.5, 1.0);
    let wd = g.range(0.4, 1.2);
    let tmin = tm * wd.max(1.0);
    let t = g.range(0.08, 0.18).max(tmin);
    let gx = t + (1.0 - t) * g.range(0.35, 0.85);
    let gz = t + (b - t) * g.range(0.35, 0.85);
    let variant = g.int(0, 2);
    let tr = (wd * g.range(0.08, 0.2)).max(tmin);
    let pos = g.range(0.3, 0.7);
    let edge = g.range(0.15, 0.25);
    if variant == 2 {
        let poly = [
            [0.0, 0.0],
            [1.0, 0.0],
            [1.0, t],
            [gx, t],
            [t, gz],
            [t, b],
            [0.0, b],
        ];
        let mut m = extrude(&poly, wd);
        for q in m.p.iter_mut() {
            q.swap(1, 2); // legs in x and z, width along y
        }
        return m;
    }
    // Profile points; 3 and 5 are where the gusset meets the legs, 4 is the
    // inner corner. The rib slabs use the outline without point 4.
    let pts = [
        [0.0, 0.0],
        [1.0, 0.0],
        [1.0, t],
        [gx, t],
        [t, t],
        [t, gz],
        [t, b],
        [0.0, b],
    ];
    const L: [u32; 8] = [0, 1, 2, 3, 4, 5, 6, 7];
    const G: [u32; 7] = [0, 1, 2, 3, 5, 6, 7];
    let levels: Vec<f64> = if variant == 1 && wd >= 5.0 * tr {
        let mg = (wd - 2.0 * tr) * edge;
        vec![0.0, mg, mg + tr, wd - mg - tr, wd - mg, wd]
    } else {
        let y1 = (wd - tr) * pos;
        vec![0.0, y1, y1 + tr, wd]
    };
    let mut m = MB::new();
    for y in &levels {
        for q in &pts {
            m.v([q[0], *y, q[1]]);
        }
    }
    let slabs = levels.len() - 1;
    for s in 0..slabs {
        let rib = s % 2 == 1;
        let (lo, hi) = (s as u32 * 8, (s as u32 + 1) * 8);
        let outline: &[u32] = if rib { &G } else { &L };
        for e in 0..outline.len() {
            let (i, j) = (outline[e], outline[(e + 1) % outline.len()]);
            m.quad(lo + i, lo + j, hi + j, hi + i);
        }
        if s > 0 {
            // Face of the rib at the interface with the neighbouring slab.
            if rib {
                m.tri(lo + 3, lo + 4, lo + 5);
            } else {
                m.tri(lo + 3, lo + 5, lo + 4);
            }
        }
    }
    let top = (slabs as u32) * 8;
    for tri in triangulate(&pts) {
        m.tri(top + tri[0], top + tri[1], top + tri[2]);
        m.tri(tri[2], tri[1], tri[0]);
    }
    m
}

// ------------------------------------------------------------------ lathes

pub fn s_cup(g: &mut Rng, tm: f64) -> MB {
    let segs = g.int(20, 48);
    let h = g.range(0.9, 2.0f64.min(0.16 / tm));
    let m = h.max(1.0);
    let t = g.range(0.04, 0.10).max(tm * m);
    let tb = t * g.range(1.0, 1.6);
    match g.int(0, 2) {
        0 => {
            // straight wall
            lathe(
                &[
                    [0.0, 0.0],
                    [0.5, 0.0],
                    [0.5, h],
                    [0.5 - t, h],
                    [0.5 - t, tb],
                    [0.0, tb],
                ],
                segs,
            )
        }
        1 => {
            // tapered wall
            let r0 = 0.5 * g.range(0.6, 0.92);
            let tw = t * 1.03;
            lathe(
                &[
                    [0.0, 0.0],
                    [r0, 0.0],
                    [0.5, h],
                    [0.5 - tw, h],
                    [r0 - tw, tb],
                    [0.0, tb],
                ],
                segs,
            )
        }
        _ => {
            // rim flange
            let f = g.range(0.06, 0.14);
            let tf = g.range(0.04, 0.10).max(tm * m);
            let rb = 0.5 - f;
            lathe(
                &[
                    [0.0, 0.0],
                    [rb, 0.0],
                    [rb, h - tf],
                    [0.5, h - tf],
                    [0.5, h],
                    [rb - t, h],
                    [rb - t, tb],
                    [0.0, tb],
                ],
                segs,
            )
        }
    }
}

pub fn s_open_shell(g: &mut Rng, tm: f64) -> MB {
    let segs = g.int(20, 48);
    match g.int(0, 2) {
        0 => {
            // hemispherical bowl
            let n = g.int(8, 16);
            let t = g.range(0.03, 0.08).max(tm);
            let (ro, ri) = (0.5, 0.5 - t);
            let mut prof = Vec::with_capacity(2 * n + 2);
            for i in 0..=n {
                let a = -0.5 * PI + 0.5 * PI * i as f64 / n as f64;
                prof.push(if i == 0 {
                    [0.0, -ro]
                } else {
                    [ro * fm::cos(a), ro * fm::sin(a)]
                });
            }
            for i in (0..=n).rev() {
                let a = -0.5 * PI + 0.5 * PI * i as f64 / n as f64;
                prof.push(if i == 0 {
                    [0.0, -ri]
                } else {
                    [ri * fm::cos(a), ri * fm::sin(a)]
                });
            }
            lathe(&prof, segs)
        }
        1 => {
            // shallow spherical cap
            let n = g.int(6, 12);
            let th = fm::rad(g.range(35.0, 65.0));
            let t = g.range(0.03, 0.08).max(tm);
            let ro = 0.5 / fm::sin(th);
            let ri = ro - t;
            let mut prof = Vec::with_capacity(2 * n + 2);
            for i in 0..=n {
                let b = th * i as f64 / n as f64;
                prof.push(if i == 0 {
                    [0.0, -ro]
                } else {
                    [ro * fm::sin(b), -ro * fm::cos(b)]
                });
            }
            for i in (0..=n).rev() {
                let b = th * i as f64 / n as f64;
                prof.push(if i == 0 {
                    [0.0, -ri]
                } else {
                    [ri * fm::sin(b), -ri * fm::cos(b)]
                });
            }
            lathe(&prof, segs)
        }
        _ => {
            // open-ended tube, straight or conical
            let h = g.range(0.5, 2.0f64.min(0.2 / tm));
            let m = h.max(1.0);
            let t = g.range(0.04, 0.10).max(tm * m);
            let taper = if g.chance(0.4) {
                g.range(0.7, 0.95)
            } else {
                1.0
            };
            let rt = 0.5 * taper;
            lathe(&[[0.5 - t, 0.0], [0.5, 0.0], [rt, h], [rt - t, h]], segs)
        }
    }
}

pub fn s_deep_pocket(g: &mut Rng, tm: f64) -> MB {
    let h = g.range(0.6, 1.2);
    let depth_f = g.range(0.62, 0.85);
    match g.int(0, 2) {
        0 => {
            // block with a deep narrow slot (extruded U)
            let len = g.range(0.4, 1.2);
            let tmin = tm * h.max(len).max(1.0);
            let gap = g.range(0.12, 0.3).max(tmin);
            let wall = tmin.max(0.15);
            let x0 = g.range(wall, 1.0 - gap - wall);
            let floor = h - (h * depth_f).min(h - tmin).max(0.6 * h);
            let poly = [
                [0.0, 0.0],
                [1.0, 0.0],
                [1.0, h],
                [x0 + gap, h],
                [x0 + gap, floor],
                [x0, floor],
                [x0, h],
                [0.0, h],
            ];
            extrude(&poly, len)
        }
        1 => {
            // block with a blind rectangular pocket
            let by = g.range(0.5, 1.0);
            let tmin = tm * h.max(1.0);
            let wall = tmin.max(0.14);
            let gx = g.range(0.15, 0.35).max(tmin);
            let gy = (by * g.range(0.2, 0.4)).max(tmin);
            let px = g.range(wall, 1.0 - gx - wall);
            let py = g.range(wall, by - gy - wall);
            let zf = h - (h * depth_f).min(h - tmin).max(0.6 * h);
            let mut m = MB::new();
            let outer = [[0.0, 0.0], [1.0, 0.0], [1.0, by], [0.0, by]];
            let inner = [[px, py], [px + gx, py], [px + gx, py + gy], [px, py + gy]];
            for q in outer {
                m.v([q[0], q[1], 0.0]);
            }
            for q in outer {
                m.v([q[0], q[1], h]);
            }
            for q in inner {
                m.v([q[0], q[1], h]);
            }
            for q in inner {
                m.v([q[0], q[1], zf]);
            }
            m.tri(0, 2, 1);
            m.tri(0, 3, 2);
            for i in 0..4u32 {
                let j = (i + 1) % 4;
                m.quad(i, j, 4 + j, 4 + i); // outer wall
                m.quad(4 + i, 4 + j, 8 + j, 8 + i); // top face around the pocket
                m.quad(8 + i, 8 + j, 12 + j, 12 + i); // pocket wall
            }
            m.tri(12, 13, 14);
            m.tri(12, 14, 15);
            m
        }
        _ => {
            // cylinder with a deep blind bore
            let tmin = tm * h.max(1.0);
            let r = g.range(0.1, 0.22).max(0.5 * tmin);
            let zf = h - (h * depth_f).min(h - tmin).max(0.6 * h);
            lathe(
                &[[0.0, 0.0], [0.5, 0.0], [0.5, h], [r, h], [r, zf], [0.0, zf]],
                g.int(20, 48),
            )
        }
    }
}

// ------------------------------------------------------------------- sweep

pub fn s_hook(g: &mut Rng, tm: f64) -> MB {
    let k = g.int(10, 16);
    let step = PI / g.int(12, 18) as f64;
    let mut path: Vec<([f64; 2], [f64; 2])> = Vec::new();
    let arc = |path: &mut Vec<([f64; 2], [f64; 2])>, from: f64, sweep_angle: f64| {
        let n = ((sweep_angle / step).ceil() as usize).max(2);
        for i in 0..=n {
            let a = from + sweep_angle * i as f64 / n as f64;
            let (c, s) = (fm::cos(a), fm::sin(a));
            path.push(([c, s], [-s, c]));
        }
    };
    let r;
    if g.chance(0.4) {
        // C: an arc of 200-300 degrees
        let theta = fm::rad(g.range(200.0, 300.0));
        let r0 = g.range(0.10, 0.25);
        r = r0.max(0.5 * tm * (2.0 + 2.0 * r0)).min(0.3);
        let start = fm::rad(g.range(0.0, 360.0));
        arc(&mut path, start, theta);
    } else {
        // J: straight shank, bend of 180-235 degrees, optional straight tip
        let ls = g.range(1.5, 4.0f64.min(0.3 / tm));
        let theta = fm::rad(g.range(180.0, 235.0));
        let tip = if g.chance(0.5) {
            g.range(0.2, 0.6)
        } else {
            0.0
        };
        let r0 = g.range(0.12, 0.28);
        r = r0.max(0.5 * tm * (ls + 1.0 + r0)).min(0.3);
        path.push(([-1.0, ls], [0.0, -1.0]));
        arc(&mut path, PI, theta);
        if tip > 0.0 {
            if let Some(&(p, t)) = path.last() {
                path.push(([p[0] + tip * t[0], p[1] + tip * t[1]], t));
            }
        }
    }
    sweep(&path, r, k)
}
