//! Integer triangle meshes on the 1 nm lattice.

use sha2::{Digest, Sha256};

/// A triangle mesh with vertices in nanometres.
///
/// After import and repair a mesh is closed, consistently wound with outward
/// normals, and free of enclosed void shells; the solid it describes is the
/// union of the regions its shells enclose.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Mesh {
    pub vertices: Vec<[i32; 3]>,
    pub triangles: Vec<[u32; 3]>,
}

impl Mesh {
    /// Inclusive bounding box (min, max) in nm, or `None` for an empty mesh.
    pub fn bbox(&self) -> Option<([i32; 3], [i32; 3])> {
        let mut it = self.vertices.iter();
        let first = *it.next()?;
        let (mut lo, mut hi) = (first, first);
        for v in it {
            for a in 0..3 {
                lo[a] = lo[a].min(v[a]);
                hi[a] = hi[a].max(v[a]);
            }
        }
        Some((lo, hi))
    }

    /// Extent of the bounding box in nm.
    pub fn extent(&self) -> [i64; 3] {
        match self.bbox() {
            Some((lo, hi)) => [
                hi[0] as i64 - lo[0] as i64,
                hi[1] as i64 - lo[1] as i64,
                hi[2] as i64 - lo[2] as i64,
            ],
            None => [0; 3],
        }
    }

    fn v(&self, i: u32) -> [i128; 3] {
        let p = self.vertices[i as usize];
        [p[0] as i128, p[1] as i128, p[2] as i128]
    }

    /// Six times the signed volume, exact, in nm^3. Positive for outward winding.
    pub fn signed_volume6(&self) -> i128 {
        let mut s: i128 = 0;
        for t in &self.triangles {
            let (a, b, c) = (self.v(t[0]), self.v(t[1]), self.v(t[2]));
            let cx = b[1] * c[2] - b[2] * c[1];
            let cy = b[2] * c[0] - b[0] * c[2];
            let cz = b[0] * c[1] - b[1] * c[0];
            s += a[0] * cx + a[1] * cy + a[2] * cz;
        }
        s
    }

    /// Solid volume in mm^3.
    pub fn volume_mm3(&self) -> f64 {
        self.signed_volume6() as f64 / 6.0 / 1e18
    }

    /// Surface area in mm^2.
    pub fn area_mm2(&self) -> f64 {
        let mut s = 0.0f64;
        for t in &self.triangles {
            let (a, b, c) = (self.v(t[0]), self.v(t[1]), self.v(t[2]));
            let u = [(b[0] - a[0]) as f64, (b[1] - a[1]) as f64, (b[2] - a[2]) as f64];
            let w = [(c[0] - a[0]) as f64, (c[1] - a[1]) as f64, (c[2] - a[2]) as f64];
            let n = [
                u[1] * w[2] - u[2] * w[1],
                u[2] * w[0] - u[0] * w[2],
                u[0] * w[1] - u[1] * w[0],
            ];
            s += 0.5 * (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        }
        s / 1e12
    }

    /// SHA-256 of the mesh content (vertex and triangle arrays in order), hex.
    pub fn content_hash(&self) -> String {
        let mut h = Sha256::new();
        h.update(b"PNMESH1");
        h.update((self.vertices.len() as u64).to_le_bytes());
        h.update((self.triangles.len() as u64).to_le_bytes());
        for v in &self.vertices {
            for c in v {
                h.update(c.to_le_bytes());
            }
        }
        for t in &self.triangles {
            for i in t {
                h.update(i.to_le_bytes());
            }
        }
        h.finalize().iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Check that every directed edge is used exactly once and is matched by
    /// its reverse: the mesh is closed, manifold along edges and consistently
    /// wound. Returns a human-readable reason on failure.
    pub fn check_closed_oriented(&self) -> Result<(), String> {
        if self.triangles.is_empty() {
            return Err("mesh has no triangles".into());
        }
        let nv = self.vertices.len() as u64;
        let mut edges: Vec<u64> = Vec::with_capacity(self.triangles.len() * 3);
        for t in &self.triangles {
            for k in 0..3 {
                let (a, b) = (t[k] as u64, t[(k + 1) % 3] as u64);
                if a >= nv || b >= nv {
                    return Err("triangle refers to a vertex that does not exist".into());
                }
                if a == b {
                    return Err("mesh contains a degenerate triangle".into());
                }
                edges.push((a << 32) | b);
            }
        }
        edges.sort_unstable();
        if edges.windows(2).any(|w| w[0] == w[1]) {
            return Err("an edge is used twice in the same direction (inconsistent winding or non-manifold edge)".into());
        }
        let mut open = 0usize;
        for &e in &edges {
            let rev = ((e & 0xffff_ffff) << 32) | (e >> 32);
            if edges.binary_search(&rev).is_err() {
                open += 1;
            }
        }
        if open > 0 {
            return Err(format!("mesh is not watertight: {open} open edge(s)"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn cube(size: i32) -> Mesh {
        let s = size;
        let vertices = vec![
            [0, 0, 0], [s, 0, 0], [s, s, 0], [0, s, 0],
            [0, 0, s], [s, 0, s], [s, s, s], [0, s, s],
        ];
        let triangles = vec![
            [0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7],
            [0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5],
            [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7],
        ];
        Mesh { vertices, triangles }
    }

    #[test]
    fn cube_volume_and_closure() {
        let m = cube(10_000_000);
        assert!(m.check_closed_oriented().is_ok());
        assert_eq!(m.signed_volume6(), 6 * 10_000_000i128.pow(3));
        assert!((m.volume_mm3() - 1000.0).abs() < 1e-9);
        assert!((m.area_mm2() - 600.0).abs() < 1e-9);
    }

    #[test]
    fn open_mesh_is_reported() {
        let mut m = cube(1000);
        m.triangles.pop();
        assert!(m.check_closed_oriented().unwrap_err().contains("watertight"));
    }

    #[test]
    fn hash_changes_with_content() {
        let a = cube(1000);
        let b = cube(1001);
        assert_ne!(a.content_hash(), b.content_hash());
        assert_eq!(a.content_hash(), cube(1000).content_hash());
    }
}

/// A mesh as read from a file or produced by the generator, before import:
/// floating-point positions in the source's own units and a triangle list
/// that may be a soup (duplicate vertices, holes, mixed winding).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawMesh {
    pub positions: Vec<[f64; 3]>,
    pub triangles: Vec<[u32; 3]>,
}
