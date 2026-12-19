use pn_gen::*;
use std::collections::HashSet;

const SEEDS: u64 = 25;
const SIZES: [f64; 2] = [10.0, 80.0];

fn bbox(raw: &RawMesh) -> ([f64; 3], [f64; 3]) {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in &raw.positions {
        for a in 0..3 {
            lo[a] = lo[a].min(p[a]);
            hi[a] = hi[a].max(p[a]);
        }
    }
    (lo, hi)
}

fn max_dim(raw: &RawMesh) -> f64 {
    let (lo, hi) = bbox(raw);
    (hi[0] - lo[0]).max(hi[1] - lo[1]).max(hi[2] - lo[2])
}

fn min_dim(raw: &RawMesh) -> f64 {
    let (lo, hi) = bbox(raw);
    (hi[0] - lo[0]).min(hi[1] - lo[1]).min(hi[2] - lo[2])
}

fn tri_area(raw: &RawMesh, t: &[u32; 3]) -> f64 {
    let (a, b, c) = (
        raw.positions[t[0] as usize],
        raw.positions[t[1] as usize],
        raw.positions[t[2] as usize],
    );
    let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let w = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let n = [
        u[1] * w[2] - u[2] * w[1],
        u[2] * w[0] - u[0] * w[2],
        u[0] * w[1] - u[1] * w[0],
    ];
    0.5 * (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt()
}

/// Smallest distance between two vertices, by a sweep along a skew direction.
fn min_vertex_distance(raw: &RawMesh, give_up_above: f64) -> f64 {
    let d = [0.4123, 0.5377, 0.7355];
    let mut key: Vec<(f64, usize)> = raw
        .positions
        .iter()
        .enumerate()
        .map(|(i, p)| (p[0] * d[0] + p[1] * d[1] + p[2] * d[2], i))
        .collect();
    key.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut best = give_up_above;
    for i in 0..key.len() {
        let a = raw.positions[key[i].1];
        for j in i + 1..key.len() {
            if key[j].0 - key[i].0 >= best {
                break;
            }
            let b = raw.positions[key[j].1];
            let dist =
                ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
            best = best.min(dist);
        }
    }
    best
}

fn all_vertices_used(raw: &RawMesh) -> bool {
    let mut used = vec![false; raw.positions.len()];
    for t in &raw.triangles {
        for &i in t {
            used[i as usize] = true;
        }
    }
    used.iter().all(|&u| u)
}

#[test]
fn every_kind_is_a_valid_solid() {
    assert_eq!(ShapeKind::ALL.len(), 18);
    for &kind in ShapeKind::ALL {
        for seed in 0..SEEDS {
            for size in SIZES {
                let raw = make_shape(kind, size, seed);
                let what = format!("{} seed {seed} size {size}", kind.as_str());
                if let Err(e) = check_watertight(&raw) {
                    panic!("{what}: {e}");
                }
                let vol = mesh_volume_mm3(&raw);
                assert!(vol > 0.0, "{what}: volume {vol}");
                let (lo, hi) = bbox(&raw);
                for a in 0..3 {
                    assert!(lo[a].abs() <= 1e-6, "{what}: bbox min {lo:?}");
                    assert!(hi[a] > 0.0, "{what}: flat bbox");
                }
                let m = max_dim(&raw);
                assert!(
                    (m - size).abs() <= 0.01 * size,
                    "{what}: largest dimension {m}"
                );
                assert!(
                    vol < size * size * size,
                    "{what}: volume exceeds the bounding cube"
                );
                assert!(all_vertices_used(&raw), "{what}: unused vertex");
                if matches!(
                    kind,
                    ShapeKind::Boolean | ShapeKind::Lattice | ShapeKind::Blob
                ) {
                    // Sampled shapes must come from the sampler, not from its
                    // analytic stand-in.
                    assert!(
                        raw.triangles.len() > 2000,
                        "{what}: {} triangles",
                        raw.triangles.len()
                    );
                }
                // What import needs: vertices well apart, no sliver triangles.
                let md = min_vertex_distance(&raw, 1.0);
                assert!(md >= 1e-5, "{what}: vertices {md:e} mm apart");
                let ma = raw
                    .triangles
                    .iter()
                    .map(|t| tri_area(&raw, t))
                    .fold(f64::INFINITY, f64::min);
                assert!(ma >= 1e-9, "{what}: triangle of area {ma:e} mm^2");
            }
        }
    }
}

/// What import does: snap to the 1 nm lattice, then require a closed
/// manifold with nothing merged and nothing collapsed.
#[test]
fn survives_snapping_to_the_nanometre_lattice() {
    for &kind in ShapeKind::ALL {
        for seed in 0..SEEDS {
            // Small parts too, for a few seeds.
            let small: &[f64] = if seed < 6 { &[1.0, 3.0] } else { &[] };
            for &size in SIZES.iter().chain(small) {
                let raw = make_shape(kind, size, seed);
                let what = format!("{} seed {seed} size {size}", kind.as_str());
                let snapped: Vec<[i32; 3]> = raw
                    .positions
                    .iter()
                    .map(|p| {
                        [
                            pn_model::mm_to_nm(p[0]) as i32,
                            pn_model::mm_to_nm(p[1]) as i32,
                            pn_model::mm_to_nm(p[2]) as i32,
                        ]
                    })
                    .collect();
                let distinct: HashSet<[i32; 3]> = snapped.iter().copied().collect();
                assert_eq!(
                    distinct.len(),
                    snapped.len(),
                    "{what}: vertices merged by snapping"
                );
                for t in &raw.triangles {
                    let v = |i: u32| {
                        let p = snapped[i as usize];
                        [p[0] as i128, p[1] as i128, p[2] as i128]
                    };
                    let (a, b, c) = (v(t[0]), v(t[1]), v(t[2]));
                    let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
                    let w = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
                    let n = [
                        u[1] * w[2] - u[2] * w[1],
                        u[2] * w[0] - u[0] * w[2],
                        u[0] * w[1] - u[1] * w[0],
                    ];
                    assert!(n != [0, 0, 0], "{what}: triangle collapsed by snapping");
                }
                let mesh = pn_model::Mesh {
                    vertices: snapped,
                    triangles: raw.triangles.clone(),
                };
                if let Err(e) = mesh.check_closed_oriented() {
                    panic!("{what}: after snapping: {e}");
                }
                assert!(mesh.signed_volume6() > 0, "{what}: snapped volume");
                // The same through the crate's own check, on rounded floats.
                let rounded = RawMesh {
                    positions: raw
                        .positions
                        .iter()
                        .map(|p| {
                            [
                                (p[0] * 1e6).round() / 1e6,
                                (p[1] * 1e6).round() / 1e6,
                                (p[2] * 1e6).round() / 1e6,
                            ]
                        })
                        .collect(),
                    triangles: raw.triangles.clone(),
                };
                if let Err(e) = check_watertight(&rounded) {
                    panic!("{what}: rounded: {e}");
                }
            }
        }
    }
}

#[test]
fn seeds_give_different_shapes() {
    for &kind in ShapeKind::ALL {
        let mut seen = HashSet::new();
        for seed in 0..SEEDS {
            let raw = make_shape(kind, 40.0, seed);
            let key: Vec<u64> = raw
                .positions
                .iter()
                .flat_map(|p| p.iter().map(|c| c.to_bits()))
                .collect();
            seen.insert(key);
            // Same arguments, same bits.
            assert_eq!(raw, make_shape(kind, 40.0, seed));
        }
        assert!(
            seen.len() >= 20,
            "{}: only {} distinct shapes in {SEEDS} seeds",
            kind.as_str(),
            seen.len()
        );
    }
}

#[test]
fn shape_features() {
    for seed in 0..SEEDS {
        // Thin plates: thickness 2-6 % of the size.
        let p = make_shape(ShapeKind::ThinPlate, 80.0, seed);
        let t = min_dim(&p) / 80.0;
        assert!((0.0199..=0.0601).contains(&t), "plate thickness {t}");
        // Long rods: 10:1 or more.
        let r = make_shape(ShapeKind::LongRod, 80.0, seed);
        assert!(
            80.0 / min_dim(&r) >= 9.99,
            "rod aspect {}",
            80.0 / min_dim(&r)
        );
        let r = make_shape(ShapeKind::LongRod, 2.0, seed);
        assert!(
            2.0 / min_dim(&r) >= 9.99,
            "small rod aspect {}",
            2.0 / min_dim(&r)
        );
        // Rings: minor radius 5-15 % of major.
        let ring = make_shape(ShapeKind::Ring, 80.0, seed);
        let minor = min_dim(&ring) / 2.0;
        let major = 40.0 - minor;
        assert!(
            (0.049..=0.151).contains(&(minor / major)),
            "ring ratio {}",
            minor / major
        );
        // Deep pockets and cups are far from solid; lattices are mostly air.
        let l = make_shape(ShapeKind::Lattice, 80.0, seed);
        let (lo, hi) = bbox(&l);
        let fill = mesh_volume_mm3(&l) / ((hi[0] - lo[0]) * (hi[1] - lo[1]) * (hi[2] - lo[2]));
        assert!(fill > 0.02 && fill < 0.6, "lattice fill {fill}");
    }
}

fn spec(seed: u64, preset: Preset, count: usize, cube: f64) -> GenSpec {
    GenSpec {
        seed,
        preset,
        count,
        size: None,
        target_fill: None,
        build_volume_mm: [cube; 3],
    }
}

fn same(a: &[GeneratedPart], b: &[GeneratedPart]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.name == y.name
                && x.kind == y.kind
                && x.quantity == y.quantity
                && x.volume_mm3.to_bits() == y.volume_mm3.to_bits()
                && x.raw.triangles == y.raw.triangles
                && x.raw.positions.len() == y.raw.positions.len()
                && x.raw
                    .positions
                    .iter()
                    .zip(&y.raw.positions)
                    .all(|(p, q)| (0..3).all(|a| p[a].to_bits() == q[a].to_bits()))
        })
}

#[test]
fn generate_is_deterministic() {
    for &preset in Preset::ALL {
        let a = generate(&spec(7, preset, 40, 250.0));
        let b = generate(&spec(7, preset, 40, 250.0));
        let c = generate(&spec(8, preset, 40, 250.0));
        assert!(!a.is_empty());
        assert!(
            same(&a, &b),
            "{}: same spec, different output",
            preset.as_str()
        );
        assert!(
            !same(&a, &c),
            "{}: different seeds, same output",
            preset.as_str()
        );
    }
}

#[test]
fn presets_respect_count_sizes_and_names() {
    let cube = 300.0;
    let within =
        |m: f64, r: (f64, f64)| m >= r.0 * cube * (1.0 - 1e-9) && m <= r.1 * cube * (1.0 + 1e-9);
    for seed in [1u64, 2, 3] {
        for &preset in Preset::ALL {
            let parts = generate(&spec(seed, preset, 60, cube));
            let total: u32 = parts.iter().map(|p| p.quantity).sum();
            assert_eq!(total, 60, "{}", preset.as_str());
            let mut names = HashSet::new();
            let mut n_large = 0;
            for (i, p) in parts.iter().enumerate() {
                assert!(p.quantity >= 1);
                assert_eq!(
                    p.name,
                    format!("{}-{:03}-{}", preset.as_str(), i + 1, p.kind.as_str())
                );
                assert!(names.insert(p.name.clone()));
                check_watertight(&p.raw).unwrap_or_else(|e| panic!("{}: {e}", p.name));
                assert_eq!(p.volume_mm3.to_bits(), mesh_volume_mm3(&p.raw).to_bits());
                assert!(p.volume_mm3 > 0.0);
                let m = max_dim(&p.raw);
                assert!(
                    m <= 0.9 * cube * (1.0 + 1e-9),
                    "{}: {m} mm exceeds the 90 % clamp",
                    p.name
                );
                let ok = match preset {
                    Preset::ManySmall => within(m, (0.02, 0.08)),
                    Preset::Mixed => within(m, (0.04, 0.25)) && p.quantity <= 6,
                    Preset::Adversarial => within(m, (0.05, 0.40)) && p.quantity <= 3,
                    Preset::LargeWithFiller => {
                        if within(m, (0.35, 0.60)) {
                            n_large += 1;
                            p.quantity == 1
                                && matches!(
                                    p.kind,
                                    ShapeKind::Cup
                                        | ShapeKind::DeepPocket
                                        | ShapeKind::UProfile
                                        | ShapeKind::OpenShell
                                        | ShapeKind::Lattice
                                )
                        } else {
                            within(m, (0.02, 0.07))
                        }
                    }
                };
                assert!(ok, "{}: size {m} mm, quantity {}", p.name, p.quantity);
            }
            let kinds: HashSet<ShapeKind> = parts.iter().map(|p| p.kind).collect();
            match preset {
                Preset::ManySmall => {
                    assert_eq!(parts.len(), 10);
                    assert!(parts.iter().any(|p| p.quantity > 1));
                }
                Preset::Mixed => {
                    assert!(
                        (14..=28).contains(&parts.len()),
                        "mixed: {} distinct",
                        parts.len()
                    );
                    if parts.len() >= 18 {
                        assert_eq!(kinds.len(), 18, "mixed must cover every kind");
                    }
                }
                Preset::LargeWithFiller => {
                    assert!((2..=5).contains(&n_large), "{n_large} large parts");
                    assert!(parts.iter().any(|p| p.quantity > 1));
                }
                Preset::Adversarial => {
                    assert!(kinds.len() >= 7, "adversarial kinds: {}", kinds.len());
                    assert!(kinds.iter().all(|k| matches!(
                        k,
                        ShapeKind::Ring
                            | ShapeKind::Hook
                            | ShapeKind::DeepPocket
                            | ShapeKind::Cup
                            | ShapeKind::Lattice
                            | ShapeKind::ThinPlate
                            | ShapeKind::LongRod
                    )));
                    // Rods up to 30:1.
                    for p in parts.iter().filter(|p| p.kind == ShapeKind::LongRod) {
                        let aspect = max_dim(&p.raw) / min_dim(&p.raw);
                        assert!(
                            (9.99..=30.01).contains(&aspect),
                            "{}: aspect {aspect}",
                            p.name
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn explicit_size_ranges() {
    let mut s = spec(5, Preset::Mixed, 30, 200.0);
    s.size = Some(SizeRange::AbsoluteMm {
        min: 12.0,
        max: 20.0,
    });
    for p in generate(&s) {
        let m = max_dim(&p.raw);
        assert!((12.0 - 1e-6..=20.0 + 1e-6).contains(&m), "{}: {m}", p.name);
    }
    // min > max is swapped.
    s.size = Some(SizeRange::AbsoluteMm {
        min: 20.0,
        max: 12.0,
    });
    for p in generate(&s) {
        let m = max_dim(&p.raw);
        assert!((12.0 - 1e-6..=20.0 + 1e-6).contains(&m), "{}: {m}", p.name);
    }
    s.size = Some(SizeRange::RelativeToBuild { min: 0.1, max: 0.2 });
    for p in generate(&s) {
        let m = max_dim(&p.raw);
        assert!((20.0 - 1e-6..=40.0 + 1e-6).contains(&m), "{}: {m}", p.name);
    }
    // Anything above 90 % of the smallest extent is clamped.
    s.build_volume_mm = [200.0, 50.0, 120.0];
    s.size = Some(SizeRange::AbsoluteMm {
        min: 100.0,
        max: 400.0,
    });
    let parts = generate(&s);
    assert_eq!(parts.iter().map(|p| p.quantity).sum::<u32>(), 30);
    for p in parts {
        let m = max_dim(&p.raw);
        assert!(m <= 45.0 * (1.0 + 1e-9), "{}: {m}", p.name);
    }
}

#[test]
fn target_fill_is_reached() {
    for (seed, preset) in [
        (1u64, Preset::Mixed),
        (2, Preset::Mixed),
        (3, Preset::Adversarial),
        (4, Preset::LargeWithFiller),
    ] {
        let mut s = spec(seed, preset, 3, 100.0);
        s.target_fill = Some(0.1);
        let parts = generate(&s);
        let total: u64 = parts.iter().map(|p| p.quantity as u64).sum();
        let vol: f64 = parts.iter().map(|p| p.quantity as f64 * p.volume_mm3).sum();
        let fill = vol / 1e6;
        assert!(total <= 5000);
        assert!(
            (fill - 0.1).abs() <= 0.02 || total == 5000,
            "{}: fill {fill} with {total} instances",
            preset.as_str()
        );
        assert!(total > 3, "count must not limit a fill job");
    }
    // Small parts cannot fill 10 % within the instance cap: it stops there.
    let mut s = spec(9, Preset::ManySmall, 3, 100.0);
    s.target_fill = Some(0.1);
    let parts = generate(&s);
    let total: u64 = parts.iter().map(|p| p.quantity as u64).sum();
    let fill = parts
        .iter()
        .map(|p| p.quantity as f64 * p.volume_mm3)
        .sum::<f64>()
        / 1e6;
    assert!(total <= 5000);
    assert!(
        (fill - 0.1).abs() <= 0.02 || total == 5000,
        "many_small: fill {fill} with {total} instances"
    );
}

#[test]
fn odd_specs_do_not_panic() {
    for &preset in Preset::ALL {
        assert!(generate(&spec(1, preset, 0, 100.0)).is_empty());
        for count in [1usize, 2, 3, 7] {
            let parts = generate(&spec(1, preset, count, 100.0));
            assert_eq!(
                parts.iter().map(|p| p.quantity as usize).sum::<usize>(),
                count
            );
        }

        // Tiny build volume.
        let parts = generate(&spec(1, preset, 12, 1.0));
        assert_eq!(parts.iter().map(|p| p.quantity).sum::<u32>(), 12);
        for p in &parts {
            assert!(max_dim(&p.raw) <= 0.9 * (1.0 + 1e-9));
            assert!(p.volume_mm3 > 0.0);
        }

        // Inverted, huge, negative and non-finite size ranges.
        for size in [
            SizeRange::AbsoluteMm {
                min: 30.0,
                max: 5.0,
            },
            SizeRange::AbsoluteMm {
                min: -4.0,
                max: 1e12,
            },
            SizeRange::AbsoluteMm {
                min: f64::NAN,
                max: 10.0,
            },
            SizeRange::AbsoluteMm { min: 0.0, max: 0.0 },
            SizeRange::RelativeToBuild { min: 2.0, max: 0.5 },
            SizeRange::RelativeToBuild {
                min: f64::NEG_INFINITY,
                max: f64::INFINITY,
            },
        ] {
            let mut s = spec(3, preset, 9, 100.0);
            s.size = Some(size);
            let parts = generate(&s);
            assert_eq!(parts.iter().map(|p| p.quantity).sum::<u32>(), 9);
            for p in &parts {
                assert!(max_dim(&p.raw) <= 90.0 * (1.0 + 1e-9), "{:?}", size);
            }
        }

        // Fill targets outside 0..1 are clamped; NaN means "not set".
        for tf in [1.7, -0.3, 0.0, f64::NAN, f64::INFINITY] {
            let mut s = spec(4, preset, 5, 20.0);
            s.size = Some(SizeRange::RelativeToBuild { min: 0.3, max: 0.6 });
            s.target_fill = Some(tf);
            let parts = generate(&s);
            let total: usize = parts.iter().map(|p| p.quantity as usize).sum();
            assert!(total <= 5000);
            let fill = parts
                .iter()
                .map(|p| p.quantity as f64 * p.volume_mm3)
                .sum::<f64>()
                / 8000.0;
            assert!(fill <= 1.0 + 0.02 || total == 5000, "fill {fill}");
            if tf <= 0.0 {
                assert!(parts.is_empty());
            }
            if tf.is_nan() {
                assert_eq!(total, 5);
            }
        }

        // Degenerate build volumes.
        for bv in [
            [0.0, 100.0, 100.0],
            [-5.0, -5.0, -5.0],
            [f64::NAN, 1.0, f64::INFINITY],
            [1e300, 1e300, 1e300],
        ] {
            let mut s = spec(5, preset, 6, 100.0);
            s.build_volume_mm = bv;
            let parts = generate(&s);
            assert_eq!(parts.iter().map(|p| p.quantity).sum::<u32>(), 6);
            for p in &parts {
                assert!(p
                    .raw
                    .positions
                    .iter()
                    .all(|q| q.iter().all(|c| c.is_finite())));
            }
        }
    }
    // make_shape with nonsense sizes.
    for &kind in ShapeKind::ALL {
        for size in [0.0, -3.0, f64::NAN, f64::INFINITY, 1e-9, 0.05, 1e7] {
            let raw = make_shape(kind, size, 11);
            assert!(!raw.triangles.is_empty());
            assert!(mesh_volume_mm3(&raw) > 0.0, "{} at {size}", kind.as_str());
        }
    }
    // The checks themselves must not panic on rubbish.
    let bad = RawMesh {
        positions: vec![[0.0; 3]],
        triangles: vec![[0, 5, 9]],
    };
    assert!(check_watertight(&bad).is_err());
    assert_eq!(mesh_volume_mm3(&bad), 0.0);
    assert!(check_watertight(&RawMesh::default()).is_err());
}

#[test]
fn small_parts_stay_valid() {
    // The many_small preset in a 100 mm machine makes parts of 2-8 mm.
    for &kind in ShapeKind::ALL {
        for seed in 0..8 {
            for size in [2.0, 4.0] {
                let raw = make_shape(kind, size, seed);
                check_watertight(&raw)
                    .unwrap_or_else(|e| panic!("{} seed {seed} size {size}: {e}", kind.as_str()));
                assert!(min_vertex_distance(&raw, 1.0) >= 1e-5);
            }
        }
    }
}

#[test]
fn names_and_parsing() {
    for &p in Preset::ALL {
        assert_eq!(Preset::parse(p.as_str()), Some(p));
    }
    assert_eq!(
        Preset::parse(" Large-With-Filler "),
        Some(Preset::LargeWithFiller)
    );
    assert_eq!(Preset::parse("nope"), None);
    let names: HashSet<&str> = ShapeKind::ALL.iter().map(|k| k.as_str()).collect();
    assert_eq!(names.len(), 18);
    let parts = generate(&spec(1, Preset::Mixed, 60, 300.0));
    assert!(parts
        .iter()
        .any(|p| p.name.starts_with("mixed-0") && p.name.ends_with(p.kind.as_str())));
}

fn fnv(h: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *h = (*h ^ b as u64).wrapping_mul(0x0000_0100_0000_01B3);
    }
}

fn digest(parts: &[GeneratedPart]) -> u64 {
    let mut h = 0xCBF2_9CE4_8422_2325u64;
    for p in parts {
        fnv(&mut h, p.name.as_bytes());
        fnv(&mut h, &p.quantity.to_le_bytes());
        fnv(&mut h, &p.volume_mm3.to_bits().to_le_bytes());
        for q in &p.raw.positions {
            for c in q {
                fnv(&mut h, &c.to_bits().to_le_bytes());
            }
        }
        for t in &p.raw.triangles {
            for i in t {
                fnv(&mut h, &i.to_le_bytes());
            }
        }
    }
    h
}

/// The output for a given spec is part of the crate's contract: benchmark
/// jobs are identified by preset and seed alone. These digests were recorded
/// on x86_64 Windows; they must be the same on every platform and in every
/// later version. If a deliberate change to a shape or preset alters them,
/// say so in the change notes and record the new values.
#[test]
fn output_is_pinned() {
    let expect: [(Preset, u64); 4] = [
        (Preset::ManySmall, GOLDEN[0]),
        (Preset::Mixed, GOLDEN[1]),
        (Preset::LargeWithFiller, GOLDEN[2]),
        (Preset::Adversarial, GOLDEN[3]),
    ];
    let mut got = Vec::new();
    for (preset, _) in expect {
        got.push(digest(&generate(&spec(2026, preset, 40, 250.0))));
    }
    let shown: Vec<String> = got.iter().map(|d| format!("{d:#018x}")).collect();
    for (i, (preset, want)) in expect.iter().enumerate() {
        assert_eq!(
            got[i],
            *want,
            "{}: digests are now [{}]",
            preset.as_str(),
            shown.join(", ")
        );
    }
}

const GOLDEN: [u64; 4] = [
    0x295c_5251_622f_da9c,
    0x943a_2c42_57ec_9cd1,
    0xed99_8670_2aea_acc3,
    0xd3fb_640c_91bb_864a,
];

/// Run with `cargo test --release -p pn-gen -- --ignored --nocapture`.
#[test]
#[ignore]
fn time_mixed_200() {
    let s = spec(42, Preset::Mixed, 200, 300.0);
    let t = std::time::Instant::now();
    let parts = generate(&s);
    let dt = t.elapsed();
    let tris: usize = parts.iter().map(|p| p.raw.triangles.len()).sum();
    println!(
        "mixed 200: {} distinct parts, {} triangles, {:.3} s",
        parts.len(),
        tris,
        dt.as_secs_f64()
    );
    for &preset in Preset::ALL {
        let t = std::time::Instant::now();
        let parts = generate(&spec(42, preset, 200, 300.0));
        println!(
            "{} 200: {} distinct, {:.3} s",
            preset.as_str(),
            parts.len(),
            t.elapsed().as_secs_f64()
        );
    }
}
