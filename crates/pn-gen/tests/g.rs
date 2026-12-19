//! Geometric checks beyond topology: the analytic shapes must not intersect
//! or touch themselves, and their walls and gaps must stay printable.

use pn_gen::*;
use std::collections::HashSet;

type V = [f64; 3];

fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Parameter along `o + t d` where the line meets triangle (a, b, c), with a
/// relative tolerance `tol` on the triangle's edges.
fn line_triangle(o: V, d: V, a: V, b: V, c: V, tol: f64) -> Option<f64> {
    let (e1, e2) = (sub(b, a), sub(c, a));
    let p = cross(d, e2);
    let det = dot(e1, p);
    let scale = dot(e1, e1).sqrt() * dot(e2, e2).sqrt() * dot(d, d).sqrt();
    if det.abs() <= 1e-12 * scale {
        return None;
    }
    let inv = 1.0 / det;
    let s = sub(o, a);
    let u = dot(s, p) * inv;
    if u < -tol || u > 1.0 + tol {
        return None;
    }
    let q = cross(s, e1);
    let v = dot(d, q) * inv;
    if v < -tol || u + v > 1.0 + tol {
        return None;
    }
    Some(dot(e2, q) * inv)
}

/// Kinds built analytically (the SDF kinds cannot self-intersect: every
/// piece of a marching-tetrahedra surface stays inside its own tetrahedron).
const ANALYTIC: &[ShapeKind] = &[
    ShapeKind::Box,
    ShapeKind::Cylinder,
    ShapeKind::Sphere,
    ShapeKind::Cone,
    ShapeKind::Torus,
    ShapeKind::Bracket,
    ShapeKind::LProfile,
    ShapeKind::UProfile,
    ShapeKind::Cup,
    ShapeKind::OpenShell,
    ShapeKind::ThinPlate,
    ShapeKind::LongRod,
    ShapeKind::Ring,
    ShapeKind::Hook,
    ShapeKind::DeepPocket,
];

fn tri_bbox(raw: &RawMesh, t: &[u32; 3]) -> (V, V) {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for &i in t {
        let p = raw.positions[i as usize];
        for a in 0..3 {
            lo[a] = lo[a].min(p[a]);
            hi[a] = hi[a].max(p[a]);
        }
    }
    (lo, hi)
}

/// True if some edge passes through (or touches) a triangle it does not
/// belong to.
fn self_intersects(raw: &RawMesh) -> Option<String> {
    let boxes: Vec<(V, V)> = raw.triangles.iter().map(|t| tri_bbox(raw, t)).collect();
    let mut edges: HashSet<(u32, u32)> = HashSet::new();
    for t in &raw.triangles {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            edges.insert((a.min(b), a.max(b)));
        }
    }
    for &(ia, ib) in &edges {
        let (a, b) = (raw.positions[ia as usize], raw.positions[ib as usize]);
        let d = sub(b, a);
        for (ti, t) in raw.triangles.iter().enumerate() {
            if t.contains(&ia) || t.contains(&ib) {
                continue;
            }
            let (lo, hi) = boxes[ti];
            if (0..3).any(|k| a[k].max(b[k]) < lo[k] - 1e-9 || a[k].min(b[k]) > hi[k] + 1e-9) {
                continue;
            }
            let (p, q, r) = (
                raw.positions[t[0] as usize],
                raw.positions[t[1] as usize],
                raw.positions[t[2] as usize],
            );
            if let Some(s) = line_triangle(a, d, p, q, r, 1e-9) {
                if (-1e-9..=1.0 + 1e-9).contains(&s) {
                    return Some(format!("edge {ia}-{ib} meets triangle {ti}"));
                }
            }
        }
    }
    None
}

#[test]
fn analytic_shapes_do_not_intersect_themselves() {
    for &kind in ANALYTIC {
        for seed in 0..40u64 {
            // Small sizes exercise the branches where the 0.3 mm floor, not
            // the 2 % rule, sets the wall thickness.
            let size = [10.0, 80.0, 2.0, 4.0][(seed % 4) as usize];
            let raw = make_shape(kind, size, seed);
            if let Some(e) = self_intersects(&raw) {
                panic!("{} seed {seed} size {size}: {e}", kind.as_str());
            }
        }
    }
}

/// Smallest distance between two facing surfaces: through the solid (wall
/// thickness) and through the air (clearance), measured along the normals of
/// all triangles from their centroids.
fn thinnest(raw: &RawMesh) -> (f64, f64) {
    let n_tri = raw.triangles.len();
    let mut normals = Vec::with_capacity(n_tri);
    let mut cents = Vec::with_capacity(n_tri);
    for t in &raw.triangles {
        let (a, b, c) = (
            raw.positions[t[0] as usize],
            raw.positions[t[1] as usize],
            raw.positions[t[2] as usize],
        );
        let n = cross(sub(b, a), sub(c, a));
        let l = dot(n, n).sqrt();
        normals.push([n[0] / l, n[1] / l, n[2] / l]);
        cents.push([
            (a[0] + b[0] + c[0]) / 3.0,
            (a[1] + b[1] + c[1]) / 3.0,
            (a[2] + b[2] + c[2]) / 3.0,
        ]);
    }
    let (mut wall, mut gap) = (f64::INFINITY, f64::INFINITY);
    for i in 0..n_tri {
        for (sign, best) in [(-1.0, &mut wall), (1.0, &mut gap)] {
            let d = [
                normals[i][0] * sign,
                normals[i][1] * sign,
                normals[i][2] * sign,
            ];
            let mut near = f64::INFINITY;
            let mut near_j = usize::MAX;
            for (j, t) in raw.triangles.iter().enumerate() {
                if j == i {
                    continue;
                }
                let (a, b, c) = (
                    raw.positions[t[0] as usize],
                    raw.positions[t[1] as usize],
                    raw.positions[t[2] as usize],
                );
                if let Some(s) = line_triangle(cents[i], d, a, b, c, 1e-9) {
                    if s > 1e-9 && s < near {
                        near = s;
                        near_j = j;
                    }
                }
            }
            // Only surfaces that face each other count; the two sides of a
            // sharp edge or an acute inside corner meet at distance zero by
            // nature.
            if near_j != usize::MAX && dot(normals[i], normals[near_j]) < -0.7 && near < *best {
                *best = near;
            }
        }
    }
    (wall, gap)
}

#[test]
fn walls_and_gaps_are_printable() {
    for &kind in ANALYTIC {
        if matches!(kind, ShapeKind::Sphere | ShapeKind::Torus) {
            continue; // one thick body, nothing to measure
        }
        let (mut min_wall, mut min_gap) = (f64::INFINITY, f64::INFINITY);
        for seed in 0..12u64 {
            let size = if seed % 2 == 0 { 10.0 } else { 80.0 };
            let raw = make_shape(kind, size, seed);
            let (wall, gap) = thinnest(&raw);
            min_wall = min_wall.min(wall / size);
            min_gap = min_gap.min(gap / size);
            // 2 % of the size and 0.3 mm; 8 % allowance for the faceting of
            // round walls.
            let need = (0.02 * size).max(0.3) * 0.92;
            assert!(
                wall >= need,
                "{} seed {seed} size {size}: wall {wall:.4} mm < {need:.4}",
                kind.as_str()
            );
            assert!(
                gap >= need,
                "{} seed {seed} size {size}: gap {gap:.4} mm < {need:.4}",
                kind.as_str()
            );
        }
        println!(
            "{:12} thinnest wall {:.3} of size, narrowest gap {:.3} of size",
            kind.as_str(),
            min_wall,
            min_gap
        );
        // The 0.3 mm floor holds down to 3 mm parts (below that walls are
        // 10 % of the size). Thin plates keep their 6 % limit instead, so
        // they reach 0.3 mm only from 5 mm up.
        let size = if kind == ShapeKind::ThinPlate {
            5.0
        } else {
            3.0
        };
        for seed in 100..108u64 {
            let raw = make_shape(kind, size, seed);
            let (wall, gap) = thinnest(&raw);
            assert!(
                wall >= 0.3 * 0.92,
                "{} seed {seed} size {size}: wall {wall:.4} mm",
                kind.as_str()
            );
            assert!(
                gap >= 0.3 * 0.92,
                "{} seed {seed} size {size}: gap {gap:.4} mm",
                kind.as_str()
            );
        }
    }
}
