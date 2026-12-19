//! Deterministic trigonometry.
//!
//! `f64::sin` and friends call the platform maths library, whose last bits
//! differ between systems. The generator promises bit-identical output for a
//! given spec everywhere, so the few transcendental functions it needs are
//! computed here from IEEE basic operations only (`+ - * /`, `sqrt`, rounding),
//! all of which are correctly rounded on every platform.

pub const PI: f64 = core::f64::consts::PI;
pub const TAU: f64 = 2.0 * PI;

// pi/2 split as in fdlibm: the first 33 bits, and the remainder.
const PIO2_HI: f64 = 1.570_796_326_734_125_6;
const PIO2_LO: f64 = 6.077_100_506_506_192e-11;

/// Reduce to r in [-pi/4, pi/4] and a quadrant number.
fn reduce(x: f64) -> (f64, u8) {
    if !x.is_finite() || x.abs() > 1.0e9 {
        return (0.0, 0);
    }
    let k = (x * (2.0 / PI)).round();
    let r = (x - k * PIO2_HI) - k * PIO2_LO;
    (r, ((k as i64) & 3) as u8)
}

fn ksin(r: f64) -> f64 {
    let z = r * r;
    let p = -1.0 / 6.0
        + z * (1.0 / 120.0
            + z * (-1.0 / 5040.0
                + z * (1.0 / 362_880.0
                    + z * (-1.0 / 39_916_800.0
                        + z * (1.0 / 6_227_020_800.0
                            + z * (-1.0 / 1_307_674_368_000.0
                                + z * (1.0 / 355_687_428_096_000.0)))))));
    r + r * z * p
}

fn kcos(r: f64) -> f64 {
    let z = r * r;
    let p = -0.5
        + z * (1.0 / 24.0
            + z * (-1.0 / 720.0
                + z * (1.0 / 40_320.0
                    + z * (-1.0 / 3_628_800.0
                        + z * (1.0 / 479_001_600.0
                            + z * (-1.0 / 87_178_291_200.0 + z * (1.0 / 20_922_789_888_000.0)))))));
    1.0 + z * p
}

pub fn sin(x: f64) -> f64 {
    let (r, q) = reduce(x);
    match q {
        0 => ksin(r),
        1 => kcos(r),
        2 => -ksin(r),
        _ => -kcos(r),
    }
}

pub fn cos(x: f64) -> f64 {
    let (r, q) = reduce(x);
    match q {
        0 => kcos(r),
        1 => -ksin(r),
        2 => -kcos(r),
        _ => ksin(r),
    }
}

/// Degrees to radians.
pub fn rad(deg: f64) -> f64 {
    deg * (PI / 180.0)
}

/// Cube root of a value in [0, 1] by bisection (deterministic, no libm).
pub fn cbrt01(a: f64) -> f64 {
    if a.is_nan() || a <= 0.0 {
        return 0.0;
    }
    if a >= 1.0 {
        return 1.0;
    }
    let (mut lo, mut hi) = (0.0f64, 1.0f64);
    for _ in 0..64 {
        let m = 0.5 * (lo + hi);
        if m * m * m < a {
            lo = m;
        } else {
            hi = m;
        }
    }
    0.5 * (lo + hi)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_std() {
        let mut x = -20.0;
        while x < 20.0 {
            assert!((sin(x) - x.sin()).abs() < 1e-14, "sin {x}");
            assert!((cos(x) - x.cos()).abs() < 1e-14, "cos {x}");
            x += 0.0137;
        }
        assert!((cbrt01(0.125) - 0.5).abs() < 1e-14);
    }
}
