//! The discrete rotation sets.
//!
//! Rotations are identified by an index into one global table. Indices 0..24
//! are the 24 axis-aligned orientations (signed permutation matrices, exact on
//! the integer lattice); the remaining entries are the extra orientations
//! reached by 45 degree Euler steps. Index 0 is the identity.

use crate::geom::Mesh;
use crate::params::RotationMode;
use std::sync::OnceLock;

pub type Mat3 = [[f64; 3]; 3];

struct Table {
    ortho: Vec<[[i8; 3]; 3]>,
    all: Vec<Mat3>,
}

fn table() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(build_table)
}

fn build_table() -> Table {
    // 24 signed permutation matrices with determinant +1, identity first.
    let perms: [[usize; 3]; 6] = [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]];
    let perm_sign = [1i32, -1, -1, 1, 1, -1];
    let mut ortho = Vec::new();
    for (pi, p) in perms.iter().enumerate() {
        for s in 0..8u32 {
            let sg = [
                if s & 4 == 0 { 1i32 } else { -1 },
                if s & 2 == 0 { 1 } else { -1 },
                if s & 1 == 0 { 1 } else { -1 },
            ];
            if perm_sign[pi] * sg[0] * sg[1] * sg[2] != 1 {
                continue;
            }
            let mut m = [[0i8; 3]; 3];
            for r in 0..3 {
                m[r][p[r]] = sg[r] as i8;
            }
            ortho.push(m);
        }
    }
    debug_assert_eq!(ortho.len(), 24);
    let mut all: Vec<Mat3> = ortho
        .iter()
        .map(|m| {
            let mut f = [[0.0; 3]; 3];
            for r in 0..3 {
                for c in 0..3 {
                    f[r][c] = m[r][c] as f64;
                }
            }
            f
        })
        .collect();
    // 45 degree Euler steps: R = Rz(a) * Ry(b) * Rx(c).
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let cs = [(1.0, 0.0), (s, s), (0.0, 1.0), (-s, s), (-1.0, 0.0), (-s, -s), (0.0, -1.0), (s, -s)];
    let key = |m: &Mat3| -> [i64; 9] {
        let mut k = [0i64; 9];
        for r in 0..3 {
            for c in 0..3 {
                k[r * 3 + c] = (m[r][c] * 1e6).round() as i64;
            }
        }
        k
    };
    let mut seen: Vec<[i64; 9]> = all.iter().map(key).collect();
    for a in 0..8 {
        for b in 0..8 {
            for c in 0..8 {
                let (ca, sa) = cs[a];
                let (cb, sb) = cs[b];
                let (cc, sc) = cs[c];
                let rz = [[ca, -sa, 0.0], [sa, ca, 0.0], [0.0, 0.0, 1.0]];
                let ry = [[cb, 0.0, sb], [0.0, 1.0, 0.0], [-sb, 0.0, cb]];
                let rx = [[1.0, 0.0, 0.0], [0.0, cc, -sc], [0.0, sc, cc]];
                let m = mul(&mul(&rz, &ry), &rx);
                let k = key(&m);
                if !seen.contains(&k) {
                    seen.push(k);
                    all.push(m);
                }
            }
        }
    }
    Table { ortho, all }
}

fn mul(a: &Mat3, b: &Mat3) -> Mat3 {
    let mut m = [[0.0; 3]; 3];
    for r in 0..3 {
        for c in 0..3 {
            m[r][c] = a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c];
        }
    }
    m
}

/// Number of rotations available in a mode.
pub fn rotation_count(mode: RotationMode) -> u16 {
    match mode {
        RotationMode::None => 1,
        RotationMode::Ortho24 => 24,
        RotationMode::Fine45 => table().all.len() as u16,
    }
}

/// The rotation indices a mode allows, in ascending order.
pub fn rotations_for(mode: RotationMode) -> Vec<u16> {
    (0..rotation_count(mode)).collect()
}

/// The rotation matrix for an index. Panics on an index outside the table.
pub fn rotation_matrix(index: u16) -> Mat3 {
    table().all[index as usize]
}

/// The exact integer matrix for the 24 axis-aligned orientations.
pub fn ortho_matrix(index: u16) -> Option<[[i8; 3]; 3]> {
    table().ortho.get(index as usize).copied()
}

/// Rotate a mesh and translate it so that the minimum corner of its bounding
/// box sits at the origin. This is the canonical placed geometry: a placement
/// with voxel translation `t` puts this mesh at `t * voxel_size`.
///
/// The 24 axis-aligned rotations are exact. Finer rotations are computed in
/// f64 and rounded to the 1 nm lattice.
pub fn rotate_canonical(mesh: &Mesh, index: u16) -> Mesh {
    let mut out: Vec<[i64; 3]> = Vec::with_capacity(mesh.vertices.len());
    if let Some(m) = ortho_matrix(index) {
        for v in &mesh.vertices {
            let mut p = [0i64; 3];
            for r in 0..3 {
                p[r] = m[r][0] as i64 * v[0] as i64 + m[r][1] as i64 * v[1] as i64 + m[r][2] as i64 * v[2] as i64;
            }
            out.push(p);
        }
    } else {
        let m = rotation_matrix(index);
        for v in &mesh.vertices {
            let mut p = [0i64; 3];
            for r in 0..3 {
                p[r] = (m[r][0] * v[0] as f64 + m[r][1] * v[1] as f64 + m[r][2] * v[2] as f64).round() as i64;
            }
            out.push(p);
        }
    }
    let mut lo = [i64::MAX; 3];
    for p in &out {
        for a in 0..3 {
            lo[a] = lo[a].min(p[a]);
        }
    }
    let vertices = out
        .iter()
        .map(|p| [(p[0] - lo[0]) as i32, (p[1] - lo[1]) as i32, (p[2] - lo[2]) as i32])
        .collect();
    Mesh { vertices, triangles: mesh.triangles.clone() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_sizes_and_identity() {
        assert_eq!(rotation_count(RotationMode::None), 1);
        assert_eq!(rotation_count(RotationMode::Ortho24), 24);
        assert!(rotation_count(RotationMode::Fine45) > 24);
        assert_eq!(ortho_matrix(0).unwrap(), [[1, 0, 0], [0, 1, 0], [0, 0, 1]]);
        // all matrices are proper rotations
        for i in 0..rotation_count(RotationMode::Fine45) {
            let m = rotation_matrix(i);
            let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
                - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
                + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
            assert!((det - 1.0).abs() < 1e-9, "rotation {i} det {det}");
        }
    }

    #[test]
    fn canonical_rotation_preserves_volume_and_sits_at_origin() {
        let m = Mesh {
            vertices: vec![[5, 7, 9], [1005, 7, 9], [5, 2007, 9], [5, 7, 3009]],
            triangles: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]],
        };
        let v = m.signed_volume6();
        assert!(v > 0);
        for i in 0..24 {
            let r = rotate_canonical(&m, i);
            assert_eq!(r.signed_volume6(), v, "rotation {i}");
            assert_eq!(r.bbox().unwrap().0, [0, 0, 0]);
            assert!(r.check_closed_oriented().is_ok());
        }
    }
}
