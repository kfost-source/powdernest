//! Vertex-clustering mesh simplification for display.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use crate::math as m;
use crate::pick::{valid_triangles, Aabb};
use crate::DisplayMesh;

/// A small multiplicative hasher for integer keys (cell coordinates, position bits).
/// Only used for lookups; iteration order never influences any result.
#[derive(Default, Clone, Copy)]
pub(crate) struct FastHasher(u64);

impl Hasher for FastHasher {
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 29)
    }

    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut b = [0u8; 8];
            b[..chunk.len()].copy_from_slice(chunk);
            self.write_u64(u64::from_le_bytes(b));
        }
    }

    fn write_u32(&mut self, v: u32) {
        self.write_u64(v as u64);
    }

    fn write_u64(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(23) ^ v).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }

    fn write_usize(&mut self, v: usize) {
        self.write_u64(v as u64);
    }
}

pub(crate) type FastMap<K, V> = HashMap<K, V, BuildHasherDefault<FastHasher>>;

/// Vertex-clustering simplification: returns a mesh with roughly `target_triangles` or fewer triangles (never used for nesting, only display). Returns a clone if already small.
///
/// Vertices are snapped to a uniform grid whose cell size is chosen from the bounding box,
/// the surface area and the target; every occupied cell is replaced by the average of its
/// vertices and triangles that collapse are dropped. The result is deterministic. Triangles
/// that reference missing vertices or non-finite positions are dropped as well.
pub fn simplify(mesh: &DisplayMesh, target_triangles: usize) -> DisplayMesh {
    simplify_impl(mesh, target_triangles).0
}

/// Returns the simplified mesh and the cell size that was used (0 if the mesh was returned as is).
pub(crate) fn simplify_impl(mesh: &DisplayMesh, target_triangles: usize) -> (DisplayMesh, f32) {
    let tri_count = mesh.indices.len() / 3;
    if tri_count <= target_triangles {
        return (mesh.clone(), 0.0);
    }
    let target = target_triangles.max(4);
    let bounds = Aabb::of_points(&mesh.positions);
    if bounds.is_empty() {
        return (DisplayMesh { positions: Vec::new(), indices: Vec::new() }, 0.0);
    }
    let ext = m::sub(bounds.max, bounds.min);
    let diag = m::len(ext);
    if !(diag > 0.0) || !diag.is_finite() {
        // All vertices coincide: nothing visible remains.
        return (DisplayMesh { positions: Vec::new(), indices: Vec::new() }, 0.0);
    }

    // A closed surface of area A meets about A / h² grid cells of size h, and clustering leaves
    // about two triangles per occupied cell, so h ≈ sqrt(2 A / target). The surface area is
    // capped by a few times the bounding-box area so that crumpled input cannot ask for
    // absurdly large cells, and the cell is never smaller than a millionth of the diagonal.
    let mut area = 0.0f64;
    for t in valid_triangles(mesh) {
        let (a, b, c) = (mesh.positions[t[0] as usize], mesh.positions[t[1] as usize], mesh.positions[t[2] as usize]);
        let x = m::cross(m::sub(b, a), m::sub(c, a));
        let l = m::len(x) as f64 * 0.5;
        if l.is_finite() {
            area += l;
        }
    }
    let (ex, ey, ez) = (ext[0] as f64, ext[1] as f64, ext[2] as f64);
    let box_area = 2.0 * (ex * ey + ey * ez + ez * ex);
    let box_area = if box_area > 0.0 { box_area } else { (diag as f64) * (diag as f64) };
    let area = if area > 0.0 { area.min(box_area * 8.0) } else { box_area };
    let mut cell = ((2.0 * area / target as f64).sqrt() as f32).max(diag * 1e-6);

    // The estimate is good to a few tens of percent; grow the cell until the target is met.
    let mut out = cluster(mesh, &bounds, cell);
    for _ in 0..40 {
        if out.indices.len() / 3 <= target {
            break;
        }
        let over = (out.indices.len() / 3) as f32 / target as f32;
        cell *= over.sqrt().clamp(1.08, 2.0);
        out = cluster(mesh, &bounds, cell);
    }
    (out, cell)
}

/// One clustering pass with a fixed cell size.
fn cluster(mesh: &DisplayMesh, bounds: &Aabb, cell: f32) -> DisplayMesh {
    let inv = 1.0 / cell;
    let key_of = |p: [f32; 3]| -> [u32; 3] {
        let f = |v: f32, lo: f32| (((v - lo) * inv).floor().max(0.0) as u64).min(u32::MAX as u64) as u32;
        [f(p[0], bounds.min[0]), f(p[1], bounds.min[1]), f(p[2], bounds.min[2])]
    };

    // Cluster index of every input vertex; clusters are numbered in order of first appearance.
    const NONE: u32 = u32::MAX;
    let mut cluster_of = vec![NONE; mesh.positions.len()];
    let mut cells: FastMap<[u32; 3], u32> = FastMap::default();
    let mut sums: Vec<[f64; 3]> = Vec::new();
    let mut counts: Vec<u32> = Vec::new();
    for (i, p) in mesh.positions.iter().enumerate() {
        if !m::finite3(*p) {
            continue;
        }
        let next = sums.len() as u32;
        let id = *cells.entry(key_of(*p)).or_insert(next);
        if id == next {
            sums.push([0.0; 3]);
            counts.push(0);
        }
        let s = &mut sums[id as usize];
        s[0] += p[0] as f64;
        s[1] += p[1] as f64;
        s[2] += p[2] as f64;
        counts[id as usize] += 1;
        cluster_of[i] = id;
    }

    // Surviving triangles, without duplicates (two triangles on the same three clusters).
    let mut seen: FastMap<[u32; 3], ()> = FastMap::default();
    let mut used = vec![NONE; sums.len()];
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    for t in valid_triangles(mesh) {
        let (a, b, c) = (cluster_of[t[0] as usize], cluster_of[t[1] as usize], cluster_of[t[2] as usize]);
        if a == NONE || b == NONE || c == NONE || a == b || b == c || a == c {
            continue;
        }
        let mut sorted = [a, b, c];
        sorted.sort_unstable();
        if seen.insert(sorted, ()).is_some() {
            continue;
        }
        for id in [a, b, c] {
            let slot = &mut used[id as usize];
            if *slot == NONE {
                *slot = positions.len() as u32;
                let (s, n) = (sums[id as usize], counts[id as usize] as f64);
                positions.push([(s[0] / n) as f32, (s[1] / n) as f32, (s[2] / n) as f32]);
            }
            indices.push(*slot);
        }
    }
    DisplayMesh { positions, indices }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shapes;

    #[test]
    fn reduces_a_20k_sphere_below_target() {
        let sphere = shapes::uv_sphere(25.0, 100, 101);
        assert_eq!(sphere.indices.len() / 3, 20_000);
        for target in [4000usize, 1500, 300] {
            let (out, cell) = simplify_impl(&sphere, target);
            let n = out.indices.len() / 3;
            println!("target {target}: {n} triangles, cell {cell:.3} mm");
            assert!(n <= target, "target {target}: got {n}");
            assert!(n >= target / 4, "target {target}: over-simplified to {n}");
            assert!(out.indices.iter().all(|&i| (i as usize) < out.positions.len()));
            assert_eq!(out.indices.len() % 3, 0);
            // No collapsed triangles remain.
            for t in out.indices.chunks_exact(3) {
                assert!(t[0] != t[1] && t[1] != t[2] && t[0] != t[2]);
            }
            // The bounding box moved by less than one cell on every side.
            let (a, b) = (Aabb::of_points(&sphere.positions), Aabb::of_points(&out.positions));
            for k in 0..3 {
                assert!((a.min[k] - b.min[k]).abs() <= cell && (a.max[k] - b.max[k]).abs() <= cell, "axis {k}: {a:?} vs {b:?} (cell {cell})");
                assert!(b.min[k] >= a.min[k] - 1e-4 && b.max[k] <= a.max[k] + 1e-4);
            }
        }
    }

    #[test]
    fn deterministic() {
        let sphere = shapes::uv_sphere(25.0, 100, 101);
        let a = simplify(&sphere, 2000);
        let b = simplify(&sphere, 2000);
        assert_eq!(a, b);
    }

    #[test]
    fn small_meshes_are_cloned() {
        let cube = shapes::cuboid([1.0, 2.0, 3.0]);
        assert_eq!(simplify(&cube, 12), cube);
        assert_eq!(simplify(&cube, 1000), cube);
    }

    #[test]
    fn odd_input_does_not_panic() {
        let empty = DisplayMesh { positions: vec![], indices: vec![] };
        assert_eq!(simplify(&empty, 0), empty);
        // Indices out of range, a dangling index, NaN positions, coincident points.
        let bad = DisplayMesh {
            positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [f32::NAN, 0.0, 0.0], [f32::INFINITY, 1.0, 1.0]],
            indices: vec![0, 1, 2, 0, 1, 3, 0, 9, 2, 1, 2, 4, 0, 1, 2, 2],
        };
        let out = simplify(&bad, 1);
        assert!(out.indices.iter().all(|&i| (i as usize) < out.positions.len()));
        assert!(out.positions.iter().all(|p| p.iter().all(|v| v.is_finite())));
        let point = DisplayMesh { positions: vec![[2.0; 3]; 6], indices: vec![0, 1, 2, 3, 4, 5] };
        assert!(simplify(&point, 1).indices.is_empty());
        let sphere = shapes::uv_sphere(1.0, 32, 16);
        let out = simplify(&sphere, 0);
        assert!(out.indices.len() / 3 <= 4);
    }
}
