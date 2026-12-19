//! CPU picking: ray / box, ray / triangle and a small BVH per mesh.

use crate::math::{self as m, V3};
use crate::DisplayMesh;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub min: V3,
    pub max: V3,
}

impl Aabb {
    pub const EMPTY: Aabb = Aabb { min: [f32::INFINITY; 3], max: [f32::NEG_INFINITY; 3] };

    pub fn is_empty(&self) -> bool {
        !(self.min[0] <= self.max[0] && self.min[1] <= self.max[1] && self.min[2] <= self.max[2])
    }

    pub fn grow(&mut self, p: V3) {
        for i in 0..3 {
            self.min[i] = self.min[i].min(p[i]);
            self.max[i] = self.max[i].max(p[i]);
        }
    }

    pub fn union(&mut self, o: &Aabb) {
        if !o.is_empty() {
            self.grow(o.min);
            self.grow(o.max);
        }
    }

    pub fn center(&self) -> V3 {
        m::scale(m::add(self.min, self.max), 0.5)
    }

    pub fn corners(&self) -> [V3; 8] {
        let mut out = [[0.0; 3]; 8];
        for (i, c) in out.iter_mut().enumerate() {
            *c = [
                if i & 1 == 0 { self.min[0] } else { self.max[0] },
                if i & 2 == 0 { self.min[1] } else { self.max[1] },
                if i & 4 == 0 { self.min[2] } else { self.max[2] },
            ];
        }
        out
    }

    /// Bounding box of the finite positions of a mesh.
    pub fn of_points(points: &[[f32; 3]]) -> Aabb {
        let mut b = Aabb::EMPTY;
        for p in points {
            if m::finite3(*p) {
                b.grow(*p);
            }
        }
        b
    }
}

/// Slab test. Returns the entry/exit parameters clipped to `[t0, t1]`, or `None` on a miss.
pub fn ray_aabb(o: V3, d: V3, b: &Aabb, t0: f32, t1: f32) -> Option<(f32, f32)> {
    let (mut lo, mut hi) = (t0, t1);
    for i in 0..3 {
        if d[i].abs() < 1e-30 {
            if o[i] < b.min[i] || o[i] > b.max[i] {
                return None;
            }
        } else {
            let inv = 1.0 / d[i];
            let (mut a, mut c) = ((b.min[i] - o[i]) * inv, (b.max[i] - o[i]) * inv);
            if a > c {
                std::mem::swap(&mut a, &mut c);
            }
            lo = lo.max(a);
            hi = hi.min(c);
            if !(lo <= hi) {
                return None;
            }
        }
    }
    Some((lo, hi))
}

/// Möller–Trumbore, two-sided. Returns the ray parameter of the hit.
pub fn ray_triangle(o: V3, d: V3, a: V3, b: V3, c: V3) -> Option<f32> {
    let e1 = m::sub(b, a);
    let e2 = m::sub(c, a);
    let p = m::cross(d, e2);
    let det = m::dot(e1, p);
    // Relative tolerance so the test works at any model scale.
    let scale = m::dot(e1, e1).max(m::dot(e2, e2)) * m::len(d);
    if !(det.abs() > 1e-9 * scale) {
        return None;
    }
    let inv = 1.0 / det;
    let s = m::sub(o, a);
    let u = m::dot(s, p) * inv;
    if !(-1e-6..=1.0 + 1e-6).contains(&u) {
        return None;
    }
    let q = m::cross(s, e1);
    let v = m::dot(d, q) * inv;
    if v < -1e-6 || u + v > 1.0 + 1e-6 {
        return None;
    }
    let t = m::dot(e2, q) * inv;
    t.is_finite().then_some(t)
}

/// Triangles of a mesh whose indices are in range (and complete).
pub fn valid_triangles(mesh: &DisplayMesh) -> impl Iterator<Item = [u32; 3]> + '_ {
    let n = mesh.positions.len();
    mesh.indices.chunks_exact(3).filter_map(move |t| {
        ((t[0] as usize) < n && (t[1] as usize) < n && (t[2] as usize) < n).then_some([t[0], t[1], t[2]])
    })
}

#[derive(Clone, Copy, Debug)]
struct Node {
    bounds: Aabb,
    /// Leaf: first triangle. Inner: index of the right child (the left child is `self + 1`).
    a: u32,
    /// Leaf: triangle count (> 0). Inner: 0.
    count: u32,
}

/// Bounding volume hierarchy over the triangles of one mesh (in the mesh's own frame).
#[derive(Debug, Default)]
pub struct Bvh {
    nodes: Vec<Node>,
    tris: Vec<[u32; 3]>,
}

const LEAF: usize = 6;

impl Bvh {
    pub fn build(mesh: &DisplayMesh) -> Bvh {
        let pos = &mesh.positions;
        let mut tris: Vec<[u32; 3]> = valid_triangles(mesh)
            .filter(|t| t.iter().all(|&i| m::finite3(pos[i as usize])))
            .collect();
        if tris.is_empty() {
            return Bvh::default();
        }
        let mut nodes = Vec::with_capacity(tris.len() / 2 + 1);
        build_node(pos, &mut tris, 0, &mut nodes, 0);
        Bvh { nodes, tris }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn triangle_count(&self) -> usize {
        self.tris.len()
    }

    /// Nearest hit with parameter in `[t0, t1]`.
    pub fn raycast(&self, pos: &[[f32; 3]], o: V3, d: V3, t0: f32, t1: f32) -> Option<f32> {
        if self.nodes.is_empty() {
            return None;
        }
        let mut best: Option<f32> = None;
        let mut hi = t1;
        let mut stack: Vec<u32> = Vec::with_capacity(64);
        stack.push(0);
        while let Some(ni) = stack.pop() {
            let node = &self.nodes[ni as usize];
            if ray_aabb(o, d, &node.bounds, t0, hi).is_none() {
                continue;
            }
            if node.count > 0 {
                let first = node.a as usize;
                for t in &self.tris[first..first + node.count as usize] {
                    let (a, b, c) = (pos[t[0] as usize], pos[t[1] as usize], pos[t[2] as usize]);
                    if let Some(th) = ray_triangle(o, d, a, b, c) {
                        if th >= t0 && th <= hi {
                            hi = th;
                            best = Some(th);
                        }
                    }
                }
            } else {
                stack.push(node.a);
                stack.push(ni + 1);
            }
        }
        best
    }
}

fn tri_bounds(pos: &[[f32; 3]], tris: &[[u32; 3]]) -> Aabb {
    let mut b = Aabb::EMPTY;
    for t in tris {
        for &i in t {
            b.grow(pos[i as usize]);
        }
    }
    b
}

fn build_node(pos: &[[f32; 3]], tris: &mut [[u32; 3]], first: usize, nodes: &mut Vec<Node>, depth: u32) -> usize {
    let idx = nodes.len();
    let bounds = tri_bounds(pos, tris);
    nodes.push(Node { bounds, a: first as u32, count: tris.len() as u32 });
    if tris.len() <= LEAF || depth > 48 {
        return idx;
    }
    // Median split on the centroid along the widest axis: always halves the triangle count,
    // so the depth is bounded by log2(n) whatever the geometry.
    let ext = m::sub(bounds.max, bounds.min);
    let axis = if ext[0] >= ext[1] && ext[0] >= ext[2] {
        0
    } else if ext[1] >= ext[2] {
        1
    } else {
        2
    };
    let key = |t: &[u32; 3]| pos[t[0] as usize][axis] + pos[t[1] as usize][axis] + pos[t[2] as usize][axis];
    let mid = tris.len() / 2;
    tris.select_nth_unstable_by(mid, |x, y| key(x).total_cmp(&key(y)));
    let (left, right) = tris.split_at_mut(mid);
    build_node(pos, left, first, nodes, depth + 1);
    let right_idx = build_node(pos, right, first + mid, nodes, depth + 1);
    nodes[idx].a = right_idx as u32;
    nodes[idx].count = 0;
    idx
}

/// The parameter interval of a ray that lies at or below the clip plane `z = clip_z`.
pub fn clip_interval(o: V3, d: V3, clip_z: Option<f32>) -> Option<(f32, f32)> {
    let (t0, t1) = (0.0f32, f32::MAX);
    let Some(z) = clip_z else { return Some((t0, t1)) };
    if d[2].abs() < 1e-12 {
        return (o[2] <= z).then_some((t0, t1));
    }
    let t = (z - o[2]) / d[2];
    if d[2] < 0.0 {
        // Descending ray: below the plane from t onwards.
        Some((t0.max(t), t1))
    } else if t >= t0 {
        Some((t0, t))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shapes;

    #[test]
    fn ray_triangle_hits_and_misses() {
        let (a, b, c) = ([0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]);
        // Straight down onto the triangle.
        let t = ray_triangle([2.0, 2.0, 5.0], [0.0, 0.0, -1.0], a, b, c).expect("hit");
        assert!((t - 5.0).abs() < 1e-5);
        // From below (back face) also hits: picking is two-sided.
        let t = ray_triangle([2.0, 2.0, -3.0], [0.0, 0.0, 1.0], a, b, c).expect("hit from below");
        assert!((t - 3.0).abs() < 1e-5);
        // Outside the triangle.
        assert!(ray_triangle([8.0, 8.0, 5.0], [0.0, 0.0, -1.0], a, b, c).is_none());
        // Parallel to the plane.
        assert!(ray_triangle([2.0, 2.0, 5.0], [1.0, 0.0, 0.0], a, b, c).is_none());
        // Degenerate triangle never hits and never panics.
        assert!(ray_triangle([2.0, 2.0, 5.0], [0.0, 0.0, -1.0], a, a, a).is_none());
        // Oblique ray: the hit point is where we expect it.
        let o = [5.0, 1.0, 4.0];
        let d = m::norm([-1.0, 0.5, -2.0]);
        let t = ray_triangle(o, d, a, b, c).expect("oblique hit");
        let p = m::add(o, m::scale(d, t));
        assert!(p[2].abs() < 1e-5 && (p[0] - 3.0).abs() < 1e-4 && (p[1] - 2.0).abs() < 1e-4, "{p:?}");
    }

    #[test]
    fn ray_aabb_basic() {
        let b = Aabb { min: [0.0; 3], max: [1.0; 3] };
        let (lo, hi) = ray_aabb([-1.0, 0.5, 0.5], [1.0, 0.0, 0.0], &b, 0.0, f32::MAX).unwrap();
        assert!((lo - 1.0).abs() < 1e-6 && (hi - 2.0).abs() < 1e-6);
        assert!(ray_aabb([-1.0, 2.0, 0.5], [1.0, 0.0, 0.0], &b, 0.0, f32::MAX).is_none());
        assert!(ray_aabb([2.0, 0.5, 0.5], [1.0, 0.0, 0.0], &b, 0.0, f32::MAX).is_none());
        assert!(Aabb::EMPTY.is_empty());
    }

    #[test]
    fn bvh_matches_brute_force() {
        let mesh = shapes::uv_sphere(10.0, 48, 24);
        let bvh = Bvh::build(&mesh);
        assert_eq!(bvh.triangle_count(), mesh.indices.len() / 3);
        let mut hits = 0;
        for i in 0..200 {
            let a = i as f32 * 0.37;
            let o = [25.0 * a.cos(), 25.0 * a.sin(), 12.0 * (a * 0.7).sin()];
            let target = [3.0 * (a * 1.3).sin(), 14.0 * (a * 0.9).cos(), 4.0 * (a * 2.1).sin()];
            let d = m::norm(m::sub(target, o));
            let fast = bvh.raycast(&mesh.positions, o, d, 0.0, f32::MAX);
            let mut slow: Option<f32> = None;
            for t in valid_triangles(&mesh) {
                let p = &mesh.positions;
                if let Some(th) = ray_triangle(o, d, p[t[0] as usize], p[t[1] as usize], p[t[2] as usize]) {
                    if th >= 0.0 && slow.map_or(true, |s| th < s) {
                        slow = Some(th);
                    }
                }
            }
            match (fast, slow) {
                (Some(f), Some(s)) => {
                    hits += 1;
                    assert!((f - s).abs() < 1e-3, "ray {i}: {f} vs {s}");
                    let p = m::add(o, m::scale(d, f));
                    assert!((m::len(p) - 10.0).abs() < 0.1, "hit not on the sphere: {p:?}");
                }
                (None, None) => {}
                other => panic!("ray {i}: bvh and brute force disagree: {other:?}"),
            }
        }
        assert!(hits > 50, "only {hits} rays hit");
    }

    #[test]
    fn bvh_tolerates_bad_meshes() {
        let empty = DisplayMesh { positions: vec![], indices: vec![] };
        assert!(Bvh::build(&empty).raycast(&empty.positions, [0.0; 3], [0.0, 0.0, 1.0], 0.0, 1.0).is_none());
        let bad = DisplayMesh {
            positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [f32::NAN, 1.0, 0.0], [0.0, 1.0, 0.0]],
            indices: vec![0, 1, 2, 0, 1, 99, 0, 1, 3, 7],
        };
        let bvh = Bvh::build(&bad);
        assert_eq!(bvh.triangle_count(), 1);
        assert!(bvh.raycast(&bad.positions, [0.2, 0.2, 1.0], [0.0, 0.0, -1.0], 0.0, f32::MAX).is_some());
    }

    #[test]
    fn clip_interval_cases() {
        // Looking down from above the plane: only the part below it counts.
        let (t0, _) = clip_interval([0.0, 0.0, 10.0], [0.0, 0.0, -1.0], Some(4.0)).unwrap();
        assert!((t0 - 6.0).abs() < 1e-6);
        // Looking up from below: only until the plane.
        let (_, t1) = clip_interval([0.0, 0.0, 1.0], [0.0, 0.0, 1.0], Some(4.0)).unwrap();
        assert!((t1 - 3.0).abs() < 1e-6);
        // Above the plane and moving away from it: nothing.
        assert!(clip_interval([0.0, 0.0, 10.0], [0.0, 0.0, 1.0], Some(4.0)).is_none());
        assert!(clip_interval([0.0, 0.0, 10.0], [1.0, 0.0, 0.0], Some(4.0)).is_none());
        assert!(clip_interval([0.0, 0.0, 10.0], [1.0, 0.0, 0.0], None).is_some());
    }
}
