//! Presets: which shapes, how large, how many copies.

use crate::rng::{mix, Rng};
use crate::{fm, mb, prim, sdf};
use crate::{GenSpec, GeneratedPart, Preset, ShapeKind, SizeRange, FILL_INSTANCE_CAP, MAX_COUNT};
use pn_model::RawMesh;

/// Wall thickness and clearance floor in millimetres.
const MIN_FEATURE_MM: f64 = 0.3;

fn sane_size(size_mm: f64) -> f64 {
    if size_mm.is_finite() && size_mm > 0.0 {
        size_mm.clamp(1e-3, 1e5)
    } else {
        1.0
    }
}

pub(crate) fn shape_ex(kind: ShapeKind, size_mm: f64, seed: u64, extreme: bool) -> RawMesh {
    let size = sane_size(size_mm);
    // Smallest wall or clearance as a fraction of the size: 2 %, or 0.3 mm if
    // that is more. Capped at 10 % so very small parts keep their character.
    let tm = (MIN_FEATURE_MM / size).clamp(0.02, 0.10);
    let mut g = Rng::new(mix(seed, 0x5348_4150_4500 + kind as u64));
    let g = &mut g;
    let m = match kind {
        ShapeKind::Box => prim::s_box(g, tm),
        ShapeKind::Cylinder => prim::s_cylinder(g),
        ShapeKind::Sphere => prim::s_sphere(g),
        ShapeKind::Cone => prim::s_cone(g),
        ShapeKind::Torus => prim::s_torus(g),
        ShapeKind::Boolean => sdf::s_boolean(g),
        ShapeKind::Bracket => prim::s_bracket(g, tm),
        ShapeKind::LProfile => prim::s_l_profile(g, tm),
        ShapeKind::UProfile => prim::s_u_profile(g, tm),
        ShapeKind::Cup => prim::s_cup(g, tm),
        ShapeKind::OpenShell => prim::s_open_shell(g, tm),
        ShapeKind::ThinPlate => prim::s_thin_plate(g, tm, extreme),
        ShapeKind::LongRod => prim::s_long_rod(g, tm, extreme),
        ShapeKind::Lattice => sdf::s_lattice(g, tm),
        ShapeKind::Blob => sdf::s_blob(g),
        ShapeKind::Ring => prim::s_ring(g, tm),
        ShapeKind::Hook => prim::s_hook(g, tm),
        ShapeKind::DeepPocket => prim::s_deep_pocket(g, tm),
    };
    m.finish(size)
}

// Default size ranges as fractions of the smallest build extent.
const MANY_SMALL: (f64, f64) = (0.02, 0.08);
const MIXED: (f64, f64) = (0.04, 0.25);
const ADVERSARIAL: (f64, f64) = (0.05, 0.40);
const LARGE: (f64, f64) = (0.35, 0.60);
const FILLER: (f64, f64) = (0.02, 0.07);

const MANY_SMALL_KINDS: &[(ShapeKind, u32)] = &[
    (ShapeKind::Box, 4),
    (ShapeKind::Cylinder, 4),
    (ShapeKind::Sphere, 2),
    (ShapeKind::Cone, 2),
    (ShapeKind::Torus, 2),
    (ShapeKind::Bracket, 4),
    (ShapeKind::LProfile, 3),
    (ShapeKind::UProfile, 3),
    (ShapeKind::Cup, 3),
    (ShapeKind::ThinPlate, 1),
    (ShapeKind::LongRod, 1),
    (ShapeKind::Ring, 1),
];

const FILLER_KINDS: &[(ShapeKind, u32)] = &[
    (ShapeKind::Box, 4),
    (ShapeKind::Cylinder, 4),
    (ShapeKind::Sphere, 3),
    (ShapeKind::Cone, 2),
    (ShapeKind::Torus, 2),
    (ShapeKind::Bracket, 3),
    (ShapeKind::LProfile, 2),
    (ShapeKind::UProfile, 1),
    (ShapeKind::Ring, 1),
];

const LARGE_KINDS: &[ShapeKind] = &[
    ShapeKind::Cup,
    ShapeKind::DeepPocket,
    ShapeKind::UProfile,
    ShapeKind::OpenShell,
    ShapeKind::Lattice,
];

const ADVERSARIAL_KINDS: &[ShapeKind] = &[
    ShapeKind::Ring,
    ShapeKind::Hook,
    ShapeKind::DeepPocket,
    ShapeKind::Cup,
    ShapeKind::Lattice,
    ShapeKind::ThinPlate,
    ShapeKind::LongRod,
];

/// Quantities for the Mixed preset: 1-6, mean 3.
const MIXED_QTY: [u32; 12] = [1, 1, 2, 2, 2, 3, 3, 3, 4, 4, 5, 6];

fn weighted(g: &mut Rng, table: &[(ShapeKind, u32)]) -> ShapeKind {
    let total: u32 = table.iter().map(|e| e.1).sum();
    let mut x = g.int(0, total.saturating_sub(1) as usize) as u32;
    for e in table {
        if x < e.1 {
            return e.0;
        }
        x -= e.1;
    }
    table[0].0
}

/// Deals a list in shuffled order, reshuffling each time it runs out, so
/// every entry appears before any repeats.
struct Cycle {
    items: Vec<ShapeKind>,
    pos: usize,
}

impl Cycle {
    fn new(items: &[ShapeKind]) -> Cycle {
        Cycle {
            items: items.to_vec(),
            pos: items.len(),
        }
    }

    fn next(&mut self, g: &mut Rng) -> ShapeKind {
        if self.pos >= self.items.len() {
            g.shuffle(&mut self.items);
            self.pos = 0;
        }
        self.pos += 1;
        self.items[self.pos - 1]
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Class {
    Main,
    Large,
    Filler,
}

/// `total` instances over `n` distinct shapes, at least one each.
fn spread(total: usize, n: usize, g: &mut Rng) -> Vec<u32> {
    let n = n.clamp(1, total.max(1));
    let mut q = vec![1u32; n];
    for _ in n..total {
        q[g.int(0, n - 1)] += 1;
    }
    q
}

/// About one distinct shape per six instances.
fn sixth(count: usize) -> usize {
    ((count + 3) / 6).clamp(1, count.max(1))
}

fn sane_build(bv: [f64; 3]) -> [f64; 3] {
    let f = |x: f64| {
        if x.is_finite() && x > 0.0 {
            x.clamp(1e-3, 1e5)
        } else {
            100.0
        }
    };
    [f(bv[0]), f(bv[1]), f(bv[2])]
}

pub(crate) fn generate(spec: &GenSpec) -> Vec<GeneratedPart> {
    let bv = sane_build(spec.build_volume_mm);
    let e = bv[0].min(bv[1]).min(bv[2]);
    let cap = 0.9 * e;
    let floor = cap.min(1e-3);
    let build_vol = bv[0] * bv[1] * bv[2];
    let fill = match spec.target_fill {
        Some(f) if !f.is_nan() => Some(f.clamp(0.0, 1.0)),
        _ => None,
    };
    let count = spec.count.min(MAX_COUNT);

    // Size ranges in millimetres.
    let user: Option<(f64, f64)> = match spec.size {
        Some(SizeRange::AbsoluteMm { min, max }) => Some((min, max)),
        Some(SizeRange::RelativeToBuild { min, max }) => Some((min * e, max * e)),
        None => None,
    }
    .filter(|r| !r.0.is_nan() && !r.1.is_nan())
    .map(|r| if r.0 > r.1 { (r.1, r.0) } else { r });
    let fix = |r: (f64, f64)| (r.0.clamp(floor, cap), r.1.clamp(floor, cap));
    let scaled = |r: (f64, f64)| fix((r.0 * e, r.1 * e));
    let (main, large, filler) = match (spec.preset, user) {
        (Preset::LargeWithFiller, Some((a, b))) => {
            // A user range is split: large parts from its top 40 %, filler
            // from its bottom 15 %.
            let (a, b) = fix((a, b));
            ((a, b), (a + 0.6 * (b - a), b), (a, a + 0.15 * (b - a)))
        }
        (_, Some(r)) => (fix(r), fix(r), fix(r)),
        (Preset::ManySmall, None) => (scaled(MANY_SMALL), scaled(MANY_SMALL), scaled(MANY_SMALL)),
        (Preset::Mixed, None) => (scaled(MIXED), scaled(MIXED), scaled(MIXED)),
        (Preset::Adversarial, None) => (
            scaled(ADVERSARIAL),
            scaled(ADVERSARIAL),
            scaled(ADVERSARIAL),
        ),
        (Preset::LargeWithFiller, None) => (scaled(FILLER), scaled(LARGE), scaled(FILLER)),
    };

    let tag = match spec.preset {
        Preset::ManySmall => 1u64,
        Preset::Mixed => 2,
        Preset::LargeWithFiller => 3,
        Preset::Adversarial => 4,
    };
    let mut g = Rng::new(mix(spec.seed, 0x504E_4745_4E00 + tag));
    let part_seed = mix(spec.seed, 0x5041_5254_0000 + tag);

    // Count mode: the whole list of (class, quantity) is laid out up front.
    // Fill mode: quantities are drawn part by part until the target is met.
    let n_large = match spec.preset {
        Preset::LargeWithFiller => g.int(2, 5),
        _ => 0,
    };
    let mut plan: Vec<(Class, u32)> = Vec::new();
    if fill.is_none() && count > 0 {
        match spec.preset {
            Preset::ManySmall => {
                plan.extend(
                    spread(count, sixth(count), &mut g)
                        .into_iter()
                        .map(|q| (Class::Main, q)),
                );
            }
            Preset::Mixed => {
                let mut left = count;
                while left > 0 {
                    let q = (MIXED_QTY[g.int(0, MIXED_QTY.len() - 1)] as usize).min(left);
                    plan.push((Class::Main, q as u32));
                    left -= q;
                }
            }
            Preset::LargeWithFiller => {
                let nl = n_large.min(count);
                plan.extend((0..nl).map(|_| (Class::Large, 1)));
                let rest = count - nl;
                if rest > 0 {
                    plan.extend(
                        spread(rest, sixth(rest), &mut g)
                            .into_iter()
                            .map(|q| (Class::Filler, q)),
                    );
                }
            }
            Preset::Adversarial => {
                let mut left = count;
                while left > 0 {
                    let q = g.int(1, 3).min(left);
                    plan.push((Class::Main, q as u32));
                    left -= q;
                }
            }
        }
    }

    let mut mixed_cycle = Cycle::new(ShapeKind::ALL);
    let mut large_cycle = Cycle::new(LARGE_KINDS);
    let mut adv_cycle = Cycle::new(ADVERSARIAL_KINDS);

    let target_vol = fill.map(|f| f * build_vol);
    // Overshoot of the fill target that is accepted without resizing a part.
    let tol = 0.005 * build_vol;
    let mut out: Vec<GeneratedPart> = Vec::new();
    let mut total_q = 0usize;
    let mut total_v = 0.0f64;
    let mut i = 0usize;
    loop {
        let (class, mut qty) = match target_vol {
            None => match plan.get(i) {
                Some(&it) => it,
                None => break,
            },
            Some(tv) => {
                if total_v >= tv * (1.0 - 1e-9)
                    || total_q >= FILL_INSTANCE_CAP
                    || i >= 2 * FILL_INSTANCE_CAP
                {
                    break;
                }
                match spec.preset {
                    Preset::ManySmall => (Class::Main, g.int(2, 10) as u32),
                    Preset::Mixed => (Class::Main, MIXED_QTY[g.int(0, MIXED_QTY.len() - 1)]),
                    Preset::LargeWithFiller if i < n_large => (Class::Large, 1),
                    Preset::LargeWithFiller => (Class::Filler, g.int(2, 10) as u32),
                    Preset::Adversarial => (Class::Main, g.int(1, 3) as u32),
                }
            }
        };
        let kind = match (spec.preset, class) {
            (Preset::ManySmall, _) => weighted(&mut g, MANY_SMALL_KINDS),
            (Preset::Mixed, _) => mixed_cycle.next(&mut g),
            (Preset::Adversarial, _) => adv_cycle.next(&mut g),
            (Preset::LargeWithFiller, Class::Large) => large_cycle.next(&mut g),
            (Preset::LargeWithFiller, _) => weighted(&mut g, FILLER_KINDS),
        };
        let (lo, hi) = match class {
            Class::Main => main,
            Class::Large => large,
            Class::Filler => filler,
        };
        // Mixed and Adversarial lean towards the small end of a wide range,
        // as real jobs do.
        let u = g.f64();
        let u = match spec.preset {
            Preset::Mixed | Preset::Adversarial => u * u,
            _ => u,
        };
        let mut size = (lo + (hi - lo) * u).max(lo).min(hi);
        let extreme = spec.preset == Preset::Adversarial;
        let seed = mix(part_seed, i as u64);
        let mut raw = shape_ex(kind, size, seed, extreme);
        let mut vol = mb::volume(&raw.positions, &raw.triangles);
        let index = i;
        i += 1;
        if !(vol.is_finite() && vol > 0.0) {
            continue; // not reachable: every shape encloses positive volume
        }
        if let Some(tv) = target_vol {
            qty = qty.min((FILL_INSTANCE_CAP - total_q) as u32).max(1);
            let left = tv - total_v;
            let need = (left / vol).ceil();
            if need < qty as f64 {
                qty = (need as u32).max(1);
            }
            if qty as f64 * vol - left > tol {
                if qty > 1 {
                    // Drop the copy that overshoots; later parts close the gap.
                    qty -= 1;
                } else {
                    // The last part: shrink it to land on the target, but not
                    // below the bottom of the size range.
                    for _ in 0..3 {
                        if vol - left <= tol || size <= lo {
                            break;
                        }
                        size = (size * fm::cbrt01(left / vol)).max(lo);
                        raw = shape_ex(kind, size, seed, extreme);
                        vol = mb::volume(&raw.positions, &raw.triangles);
                    }
                }
            }
        }
        total_q += qty as usize;
        total_v += qty as f64 * vol;
        out.push(GeneratedPart {
            name: format!(
                "{}-{:03}-{}",
                spec.preset.as_str(),
                index + 1,
                kind.as_str()
            ),
            kind,
            quantity: qty,
            raw,
            volume_mm3: vol,
        });
    }
    out
}
