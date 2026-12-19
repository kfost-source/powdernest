//! Minimal vector / matrix helpers (column-major 4×4, right-handed, f32).

pub type V3 = [f32; 3];
/// Column-major: `m[column][row]`.
pub type M4 = [[f32; 4]; 4];

pub const IDENTITY: M4 = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

#[inline]
pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

#[inline]
pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
pub fn scale(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

#[inline]
pub fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
pub fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[inline]
pub fn len(a: V3) -> f32 {
    dot(a, a).sqrt()
}

/// Normalise; a zero or non-finite vector yields the zero vector (never NaN).
#[inline]
pub fn norm(a: V3) -> V3 {
    let l = len(a);
    if l > 0.0 && l.is_finite() {
        scale(a, 1.0 / l)
    } else {
        [0.0; 3]
    }
}

#[inline]
pub fn finite3(a: V3) -> bool {
    a[0].is_finite() && a[1].is_finite() && a[2].is_finite()
}

pub fn finite4x4(m: &M4) -> bool {
    m.iter().all(|c| c.iter().all(|v| v.is_finite()))
}

/// `a * b` (apply `b` first).
pub fn mul(a: &M4, b: &M4) -> M4 {
    let mut out = [[0.0f32; 4]; 4];
    for (c, out_c) in out.iter_mut().enumerate() {
        for (r, out_v) in out_c.iter_mut().enumerate() {
            *out_v = a[0][r] * b[c][0] + a[1][r] * b[c][1] + a[2][r] * b[c][2] + a[3][r] * b[c][3];
        }
    }
    out
}

#[inline]
pub fn xform4(m: &M4, v: [f32; 4]) -> [f32; 4] {
    [
        m[0][0] * v[0] + m[1][0] * v[1] + m[2][0] * v[2] + m[3][0] * v[3],
        m[0][1] * v[0] + m[1][1] * v[1] + m[2][1] * v[2] + m[3][1] * v[3],
        m[0][2] * v[0] + m[1][2] * v[1] + m[2][2] * v[2] + m[3][2] * v[3],
        m[0][3] * v[0] + m[1][3] * v[1] + m[2][3] * v[2] + m[3][3] * v[3],
    ]
}

/// Transform a point by an affine matrix (the projective row is ignored).
#[inline]
pub fn xform_point(m: &M4, p: V3) -> V3 {
    [
        m[0][0] * p[0] + m[1][0] * p[1] + m[2][0] * p[2] + m[3][0],
        m[0][1] * p[0] + m[1][1] * p[1] + m[2][1] * p[2] + m[3][1],
        m[0][2] * p[0] + m[1][2] * p[1] + m[2][2] * p[2] + m[3][2],
    ]
}

/// Transform a direction (no translation).
#[inline]
pub fn xform_dir(m: &M4, d: V3) -> V3 {
    [
        m[0][0] * d[0] + m[1][0] * d[1] + m[2][0] * d[2],
        m[0][1] * d[0] + m[1][1] * d[1] + m[2][1] * d[2],
        m[0][2] * d[0] + m[1][2] * d[1] + m[2][2] * d[2],
    ]
}

/// Determinant of the upper-left 3×3 block.
pub fn det3(m: &M4) -> f32 {
    dot([m[0][0], m[0][1], m[0][2]], cross([m[1][0], m[1][1], m[1][2]], [m[2][0], m[2][1], m[2][2]]))
}

pub fn translation(t: V3) -> M4 {
    let mut m = IDENTITY;
    m[3] = [t[0], t[1], t[2], 1.0];
    m
}

pub fn scaling(s: V3) -> M4 {
    let mut m = IDENTITY;
    m[0][0] = s[0];
    m[1][1] = s[1];
    m[2][2] = s[2];
    m
}

/// Rotation about +Z by `angle` radians (counter-clockwise seen from +Z).
pub fn rotation_z(angle: f32) -> M4 {
    let (s, c) = angle.sin_cos();
    let mut m = IDENTITY;
    m[0] = [c, s, 0.0, 0.0];
    m[1] = [-s, c, 0.0, 0.0];
    m
}

/// General 4×4 inverse, computed in f64. `None` if the matrix is singular or not finite.
pub fn inverse(m: &M4) -> Option<M4> {
    let mut a = [[0.0f64; 8]; 4];
    // Row-major augmented matrix [M | I].
    for (r, row) in a.iter_mut().enumerate() {
        for c in 0..4 {
            row[c] = m[c][r] as f64;
        }
        row[4 + r] = 1.0;
    }
    for col in 0..4 {
        let mut piv = col;
        for r in col + 1..4 {
            if a[r][col].abs() > a[piv][col].abs() {
                piv = r;
            }
        }
        let p = a[piv][col];
        if !(p.abs() > 1e-300) || !p.is_finite() {
            return None;
        }
        a.swap(col, piv);
        let inv = 1.0 / a[col][col];
        for v in a[col].iter_mut() {
            *v *= inv;
        }
        for r in 0..4 {
            if r != col {
                let f = a[r][col];
                if f != 0.0 {
                    let src = a[col];
                    for (dst, s) in a[r].iter_mut().zip(src.iter()) {
                        *dst -= f * s;
                    }
                }
            }
        }
    }
    let mut out = [[0.0f32; 4]; 4];
    for (r, row) in a.iter().enumerate() {
        for c in 0..4 {
            out[c][r] = row[4 + c] as f32;
        }
    }
    if finite4x4(&out) {
        Some(out)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inverse_round_trip() {
        let m = mul(&translation([3.0, -2.0, 7.0]), &mul(&rotation_z(0.7), &scaling([2.0, 3.0, 0.5])));
        let inv = inverse(&m).expect("invertible");
        let p = [1.5, -4.0, 2.25];
        let q = xform_point(&inv, xform_point(&m, p));
        for i in 0..3 {
            assert!((p[i] - q[i]).abs() < 1e-4, "{p:?} vs {q:?}");
        }
        assert!(inverse(&[[0.0; 4]; 4]).is_none());
    }

    #[test]
    fn norm_never_nan() {
        assert_eq!(norm([0.0; 3]), [0.0; 3]);
        assert_eq!(norm([f32::NAN, 0.0, 0.0]), [0.0; 3]);
        assert!((len(norm([3.0, 4.0, 0.0])) - 1.0).abs() < 1e-6);
    }
}
