//! Part colours and the fixed palette of the viewport.

/// Viewport background, sRGB #17181b.
pub const BACKGROUND_SRGB: [u8; 3] = [0x17, 0x18, 0x1b];
/// Accent colour used for selection and the clip-plane outline, sRGB #4c9aff.
pub const ACCENT_SRGB: [u8; 3] = [0x4c, 0x9a, 0xff];
/// Axis triad colours (X, Y, Z), sRGB. Soft tints, not the pure status red / green.
pub const AXIS_SRGB: [[u8; 3]; 3] = [[0xe0, 0x6c, 0x75], [0x8c, 0xc2, 0x65], [0x5c, 0xa0, 0xf2]];

pub fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

pub fn srgb8_to_linear(c: [u8; 3]) -> [f32; 3] {
    [
        srgb_to_linear(c[0] as f32 / 255.0),
        srgb_to_linear(c[1] as f32 / 255.0),
        srgb_to_linear(c[2] as f32 / 255.0),
    ]
}

/// Relative luminance (WCAG) of a linear RGB colour.
#[cfg_attr(not(test), allow(dead_code))]
pub fn luminance(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// WCAG contrast ratio between two linear RGB colours.
#[cfg_attr(not(test), allow(dead_code))]
pub fn contrast(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

fn oklab_to_linear(lab: [f64; 3]) -> [f64; 3] {
    let l_ = lab[0] + 0.396_337_777_4 * lab[1] + 0.215_803_757_3 * lab[2];
    let m_ = lab[0] - 0.105_561_345_8 * lab[1] - 0.063_854_172_8 * lab[2];
    let s_ = lab[0] - 0.089_484_177_5 * lab[1] - 1.291_485_548_0 * lab[2];
    let (l, m, s) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
    [
        4.076_741_662_1 * l - 3.307_711_591_3 * m + 0.230_969_929_2 * s,
        -1.268_438_004_6 * l + 2.609_757_401_1 * m - 0.341_319_396_5 * s,
        -0.004_196_086_3 * l - 0.703_418_614_7 * m + 1.707_614_701_0 * s,
    ]
}

/// Linear RGB → OKLab (perceptually uniform; used to measure how far apart two colours are).
#[cfg_attr(not(test), allow(dead_code))]
pub fn linear_to_oklab(c: [f32; 3]) -> [f32; 3] {
    let (r, g, b) = (c[0] as f64, c[1] as f64, c[2] as f64);
    let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
    let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
    let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
    [
        (0.210_454_255_3 * l + 0.793_617_785_0 * m - 0.004_072_046_8 * s) as f32,
        (1.977_998_495_1 * l - 2.428_592_205_0 * m + 0.450_593_709_9 * s) as f32,
        (0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766_0 * s) as f32,
    ]
}

/// OKLCH → linear sRGB, reducing chroma until the colour is inside the sRGB gamut.
fn oklch_to_linear(l: f64, c: f64, hue_deg: f64) -> [f32; 3] {
    let h = hue_deg.to_radians();
    let at = |c: f64| oklab_to_linear([l, c * h.cos(), c * h.sin()]);
    let inside = |rgb: &[f64; 3]| rgb.iter().all(|v| (-1e-6..=1.0 + 1e-6).contains(v));
    let mut rgb = at(c);
    if !inside(&rgb) {
        let (mut lo, mut hi) = (0.0, c);
        for _ in 0..24 {
            let mid = 0.5 * (lo + hi);
            if inside(&at(mid)) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        rgb = at(lo);
    }
    [rgb[0].clamp(0.0, 1.0) as f32, rgb[1].clamp(0.0, 1.0) as f32, rgb[2].clamp(0.0, 1.0) as f32]
}

/// Lightness levels (OKLab L), cycled with period 3.
const LIGHTNESS: [f64; 3] = [0.74, 0.64, 0.84];
/// Chroma levels, cycled with period 2: a fuller and a softer one.
const CHROMA: [f64; 2] = [0.14, 0.09];
/// The softer level is also a little lighter. Light blues and violets cannot reach either
/// chroma inside the sRGB gamut, so chroma alone would not separate them.
const SOFT_LIFT: f64 = 0.045;
/// Where the hue walk starts (index 0 is a blue).
const HUE_START: f64 = 0.618;

/// 0-based index → a colour easy to tell apart from its neighbours and from the dark background (linear RGB).
///
/// The hue walks by the golden angle. Lightness (three levels) and chroma (two levels)
/// alternate, which gives a pattern of period 6; no small Fibonacci number is a multiple of 6,
/// so two indices that land on nearly the same hue (a property of the golden-angle walk at
/// index distances 8, 13, 21, 34, …) always differ in lightness or chroma. All levels are
/// moderate (never very dark, never very saturated), and the hue bands of pure red and pure
/// green are skipped because those are reserved for status colours.
///
/// The first 24 colours are pairwise at least 0.05 apart in OKLab (a just-noticeable
/// difference is about 0.02) and consecutive ones at least 0.15.
pub fn part_color(index: usize) -> [f32; 3] {
    const GOLDEN: f64 = 0.618_033_988_749_894_9;
    let i = (index % 1_000_000) as f64;
    let u = (HUE_START + i * GOLDEN).fract();
    // Allowed hues (OKLCH degrees): 48..128 (orange, yellow, lime) and 180..368 (teal, blue,
    // violet, magenta, pink). Skipped: 8..48 (red) and 128..180 (green).
    let mut hue = 48.0 + u * 268.0;
    if hue > 128.0 {
        hue += 52.0;
    }
    let soft = index % 2 == 1;
    let l = LIGHTNESS[index % 3] + if soft { SOFT_LIFT } else { 0.0 };
    let c = CHROMA[index % 2];
    oklch_to_linear(l, c, hue % 360.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
        let (x, y) = (linear_to_oklab(a), linear_to_oklab(b));
        ((x[0] - y[0]).powi(2) + (x[1] - y[1]).powi(2) + (x[2] - y[2]).powi(2)).sqrt()
    }

    #[test]
    fn first_24_colours_are_distinct_and_readable() {
        let bg = srgb8_to_linear(BACKGROUND_SRGB);
        let cols: Vec<[f32; 3]> = (0..24).map(part_color).collect();
        let mut min = (f32::MAX, 0, 0);
        for i in 0..cols.len() {
            let c = cols[i];
            assert!(c.iter().all(|v| (0.0..=1.0).contains(v)), "colour {i} out of range: {c:?}");
            let cr = contrast(c, bg);
            assert!(cr >= 3.0, "colour {i} has contrast {cr:.2} against the background");
            // Not very dark, not very saturated.
            let lab = linear_to_oklab(c);
            let chroma = (lab[1] * lab[1] + lab[2] * lab[2]).sqrt();
            assert!(lab[0] > 0.6 && chroma < 0.16, "colour {i}: L {} C {}", lab[0], chroma);
            for (j, other) in cols.iter().enumerate().skip(i + 1) {
                let d = dist(c, *other);
                if d < min.0 {
                    min = (d, i, j);
                }
            }
        }
        println!("closest pair among the first 24: {} and {} at OKLab distance {:.4}", min.1, min.2, min.0);
        // ~0.02 is a just-noticeable difference in OKLab; demand well above that.
        assert!(min.0 >= 0.05, "colours {} and {} are too similar ({:.4})", min.1, min.2, min.0);
        // Consecutive parts differ strongly.
        for i in 0..23 {
            assert!(dist(cols[i], cols[i + 1]) > 0.12, "neighbours {i} and {} too similar", i + 1);
        }
    }

    #[test]
    fn avoids_status_red_and_green() {
        // No colour, at any index, has a hue in the red or green band.
        for i in 0..2000 {
            let lab = linear_to_oklab(part_color(i));
            let chroma = (lab[1] * lab[1] + lab[2] * lab[2]).sqrt();
            let hue = lab[2].atan2(lab[1]).to_degrees().rem_euclid(360.0);
            assert!(chroma > 0.03 && lab[0] > 0.6, "colour {i} is grey or dark: L {} C {chroma}", lab[0]);
            assert!(!(10.0..46.0).contains(&hue), "colour {i} is red (hue {hue:.0})");
            assert!(!(130.0..178.0).contains(&hue), "colour {i} is green (hue {hue:.0})");
        }
        // And the colours in common use stay well away from pure and typical status colours.
        let pure = [("red", [0xff, 0x00, 0x00]), ("green", [0x00, 0xff, 0x00])];
        let typical = [("status red", [0xe5, 0x48, 0x4d]), ("status red", [0xf8, 0x51, 0x49]), ("status green", [0x30, 0xa4, 0x6c]), ("status green", [0x3f, 0xb9, 0x50])];
        for i in 0..200 {
            let c = part_color(i);
            for (name, s) in pure {
                assert!(dist(c, srgb8_to_linear(s)) > 0.12, "colour {i} is close to pure {name}");
            }
            for (name, s) in typical {
                let d = dist(c, srgb8_to_linear(s));
                assert!(d > 0.065, "colour {i} is close to a {name} ({d:.3})");
            }
        }
    }

    #[test]
    fn deterministic_and_total() {
        assert_eq!(part_color(5), part_color(5));
        let _ = part_color(usize::MAX);
        let c = part_color(123_456_789);
        assert!(c.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn srgb_round_trip() {
        for v in [0.0f32, 0.002, 0.2, 0.5, 1.0] {
            assert!((srgb_to_linear(linear_to_srgb(v)) - v).abs() < 1e-5);
        }
        // #17181b has a luminance just under 0.01.
        let l = luminance(srgb8_to_linear(BACKGROUND_SRGB));
        assert!(l > 0.005 && l < 0.012, "{l}");
    }
}
