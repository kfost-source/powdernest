//! End-to-end tests of nesting with multi-step exits
//! (`tuning.multi_step_removal`).

use pn_engine::pipeline::{nest, NestOptions};
use pn_gen::{GenSpec, Preset, SizeRange};
use pn_model::{Job, Mesh, Params, PartEntry, PrinterProfile, RotationMode};

fn params(voxel_um: u32, build_mm: [f64; 3], gl: u32, gd: u32) -> Params {
    let mut p = Params::from_profile(&PrinterProfile::builtin());
    p.voxel_size_um = voxel_um;
    p.build_volume_mm = build_mm;
    p.gap_linear_voxels = gl;
    p.gap_diagonal_voxels = gd;
    p.time_budget_s = 600.0;
    p.tuning.max_rounds = Some(3);
    p.tuning.packing_cells_target = 250_000;
    p.tuning.multi_step_removal = true;
    p.threads = Some(4);
    p
}

fn run(job: &Job, p: &Params) -> pn_engine::NestOutcome {
    let out = nest(job, p, &PrinterProfile::builtin(), &NestOptions { measure_energy: false, ..Default::default() }).unwrap_or_else(|e| panic!("nest failed: {e}"));
    assert!(out.verify.pass, "verifier: {:?}", out.verify.violations);
    assert!(out.warnings.is_empty(), "the packer's layout needed repair: {:?}", out.warnings);
    out
}

/// A solid of the grid cells between the given planes (in mm) for which
/// `solid` holds at the cell's centre, as a mesh of its outer faces.
fn grid_mesh(planes: [&[i32]; 3], solid: &dyn Fn([f64; 3]) -> bool) -> Mesh {
    let n = planes.map(|p| p.len() as i32 - 1);
    let full = |c: [i32; 3]| (0..3).all(|k| c[k] >= 0 && c[k] < n[k]) && solid([0, 1, 2].map(|k| (planes[k][c[k] as usize] + planes[k][c[k] as usize + 1]) as f64 / 2.0));
    let mut ids = std::collections::BTreeMap::new();
    let mut m = Mesh { vertices: vec![], triangles: vec![] };
    for z in 0..n[2] {
        for y in 0..n[1] {
            for x in 0..n[0] {
                let c = [x, y, z];
                if !full(c) {
                    continue;
                }
                for axis in 0..3 {
                    let (u, w) = ((axis + 1) % 3, (axis + 2) % 3);
                    for side in [0, 1] {
                        let mut o = c;
                        o[axis] += 2 * side - 1;
                        if full(o) {
                            continue;
                        }
                        let q = [(0, 0), (1, 0), (1, 1), (0, 1)].map(|(i, j)| {
                            let mut p = c;
                            p[axis] += side;
                            p[u] += i;
                            p[w] += j;
                            *ids.entry(p).or_insert_with(|| {
                                m.vertices.push([0, 1, 2].map(|k| planes[k][p[k] as usize] * 1_000_000));
                                m.vertices.len() as u32 - 1
                            })
                        });
                        let t = if side == 1 { [[q[0], q[1], q[2]], [q[0], q[2], q[3]]] } else { [[q[0], q[2], q[1]], [q[0], q[3], q[2]]] };
                        m.triangles.extend(t);
                    }
                }
            }
        }
    }
    assert!(m.check_closed_oriented().is_ok() && m.signed_volume6() > 0);
    m
}

/// A hollow housing with a window in its top: 30 × 30 × 16 mm.
fn housing() -> PartEntry {
    let x = [0, 2, 9, 21, 28, 30];
    let housing = grid_mesh([&x, &x, &[0, 2, 14, 16]], &|p| {
        let within = |a: f64, b: f64| p[0] > a && p[0] < b && p[1] > a && p[1] < b;
        !(p[2] > 2.0 && within(2.0, 28.0) && (p[2] < 14.0 || within(9.0, 21.0)))
    });
    PartEntry::new("housing", housing, Default::default())
}

/// The housing, and blocks to go inside.
fn housing_job(blocks: u32) -> Job {
    let mut b = PartEntry::new("block", grid_mesh([&[0, 7], &[0, 7], &[0, 4]], &|_| true), Default::default());
    b.quantity = blocks;
    Job { parts: vec![housing(), b] }
}

#[test]
fn a_housing_with_a_window_is_filled_to_its_corners() {
    let job = housing_job(10);
    let mut p = params(100, [34.0, 34.0, 60.0], 10, 10);
    p.rotation_mode = RotationMode::None;
    let on = run(&job, &p);
    let mut off = p.clone();
    off.tuning.multi_step_removal = false;
    let off = run(&job, &off);
    assert_eq!(on.metrics.parts_placed, 11);
    assert_eq!(off.metrics.parts_placed, 11);
    let multi: Vec<_> = on.verify.removal_order.iter().filter(|s| !s.waypoints.is_empty()).collect();
    eprintln!("{} mm with, {} mm without; {} parts need several moves", on.metrics.build_height_mm, off.metrics.build_height_mm, multi.len());
    assert!(off.verify.removal_order.iter().all(|s| s.waypoints.is_empty() && !s.direction.contains("multi")));
    assert!(on.metrics.build_height_mm < off.metrics.build_height_mm);
    assert!(multi.len() >= 4, "{multi:?}");
    for s in &multi {
        assert!(s.direction.starts_with("multi-step ") && s.moves() <= p.tuning.multi_step_moves as usize, "{s:?}");
        let placed = on.layout.placements.iter().find(|q| (q.part, q.copy) == (s.part, s.copy)).unwrap();
        assert_eq!(s.waypoints[0], placed.translation.map(|t| t as i64));
    }
    // Same layout and same certificate whatever the thread count.
    let mut two = p.clone();
    two.threads = Some(1);
    let two = run(&job, &two);
    assert_eq!(on.layout, two.layout);
    assert_eq!(on.verify.removal_order, two.verify.removal_order);
    // The certificate survives the manifest, and old manifests still load.
    let text = serde_json::to_string(&on.verify).unwrap();
    let back: pn_verify::VerifyReport = serde_json::from_str(&text).unwrap();
    assert_eq!(back, on.verify);
    assert!(!serde_json::to_string(&off.verify).unwrap().contains("waypoints"), "straight removals are reported as before");
}

#[test]
fn random_parts_around_and_inside_a_housing_all_verify() {
    // Refinement moves parts by single voxels here, next to paths that the
    // verifier has to find on its own.
    let mut multi = 0;
    for (seed, voxel, gap, cells) in [(1, 100, 10, 250_000), (2, 100, 3, 60_000), (3, 50, 20, 250_000), (4, 50, 7, 120_000), (5, 70, 0, 100_000), (6, 30, 25, 200_000)] {
        let build = [36.0, 36.0, 60.0];
        let mut p = params(voxel, build, gap, gap);
        p.tuning.packing_cells_target = cells;
        p.tuning.multi_step_moves = 5;
        p.seed = seed;
        let mut spec = GenSpec::new(seed, Preset::ManySmall, 70, build);
        spec.size = Some(SizeRange::AbsoluteMm { min: 3.0, max: 7.0 });
        let (mut job, _) = pn_engine::gen::generate_job(&spec);
        job.parts.push(housing());
        let out = run(&job, &p);
        assert_eq!(out.metrics.parts_placed, 71);
        let n = out.verify.removal_order.iter().filter(|s| !s.waypoints.is_empty()).count();
        let most = out.verify.removal_order.iter().map(|s| s.moves()).max().unwrap();
        eprintln!("seed {seed}: {:.2} mm, {n} parts need several moves, at most {most}, removability {:.1} s", out.metrics.build_height_mm, out.verify.seconds.removability);
        multi += n;
    }
    assert!(multi >= 20, "{multi}");
}

#[test]
fn random_jobs_with_multi_step_exits_all_verify() {
    // (voxel µm, build mm, gaps, preset, count, part size mm, rotation)
    let cases: Vec<(u32, [f64; 3], (u32, u32), Preset, usize, (f64, f64), RotationMode)> = vec![
        (100, [30.0, 30.0, 40.0], (5, 5), Preset::Mixed, 40, (4.0, 12.0), RotationMode::Ortho24),
        (100, [30.0, 30.0, 40.0], (0, 0), Preset::Adversarial, 30, (6.0, 20.0), RotationMode::Ortho24),
        (50, [20.0, 20.0, 30.0], (20, 20), Preset::Adversarial, 24, (4.0, 14.0), RotationMode::Ortho24),
        (50, [25.0, 25.0, 25.0], (3, 9), Preset::LargeWithFiller, 40, (2.0, 16.0), RotationMode::Ortho24),
        (10, [5.0, 5.0, 5.0], (10, 10), Preset::Adversarial, 14, (1.0, 3.5), RotationMode::Ortho24),
    ];
    let mut multi = 0;
    for (i, (voxel, build, (gl, gd), preset, count, size, rot)) in cases.into_iter().enumerate() {
        for seed in [300 + i as u64, 400 + i as u64] {
            let mut p = params(voxel, build, gl, gd);
            p.rotation_mode = rot;
            p.seed = seed;
            p.tuning.multi_step_moves = 5;
            let mut spec = GenSpec::new(seed, preset, count, build);
            spec.size = Some(SizeRange::AbsoluteMm { min: size.0, max: size.1 });
            let (job, _) = pn_engine::gen::generate_job(&spec);
            let out = run(&job, &p);
            multi += out.verify.removal_order.iter().filter(|s| !s.waypoints.is_empty()).count();
        }
    }
    eprintln!("{multi} parts needed several moves");
}

#[test]
fn a_limit_of_one_move_is_the_same_as_off() {
    let build = [30.0, 30.0, 30.0];
    let mut p = params(100, build, 5, 5);
    p.tuning.multi_step_moves = 1;
    let mut spec = GenSpec::new(9, Preset::Adversarial, 14, build);
    spec.size = Some(SizeRange::AbsoluteMm { min: 5.0, max: 18.0 });
    let (job, _) = pn_engine::gen::generate_job(&spec);
    let on = run(&job, &p);
    p.tuning.multi_step_removal = false;
    assert_eq!(on.layout, run(&job, &p).layout);
}

#[test]
fn works_together_with_the_other_switches() {
    // Lateral refinement must keep away from layouts with multi-step exits:
    // a sideways move could close a way out.
    let build = [36.0, 36.0, 60.0];
    let mut multi = 0;
    for (seed, direct_for_all) in [(11, false), (12, false), (13, true)] {
        let mut p = params(100, build, 10, 10);
        p.seed = seed;
        for name in ["adaptive_grid", "local_update", "lateral_refine"] {
            p.tuning.set(name, "true").unwrap();
        }
        if direct_for_all {
            for (name, value) in [("local_max_size", "1"), ("local_min_parts", "1"), ("local_cells", "4")] {
                p.tuning.set(name, value).unwrap();
            }
        }
        let mut spec = GenSpec::new(seed, Preset::ManySmall, 60, build);
        spec.size = Some(SizeRange::AbsoluteMm { min: 3.0, max: 7.0 });
        let (mut job, _) = pn_engine::gen::generate_job(&spec);
        job.parts.push(housing());
        let out = run(&job, &p);
        assert_eq!(out.metrics.parts_placed, 61);
        let n = out.verify.removal_order.iter().filter(|s| !s.waypoints.is_empty()).count();
        eprintln!("seed {seed}: {:.2} mm, {n} parts need several moves", out.metrics.build_height_mm);
        multi += n;
        p.threads = Some(1);
        assert_eq!(out.layout, run(&job, &p).layout, "seed {seed}: depends on the thread count");
    }
    assert!(multi > 0, "no job used a multi-step exit, so nothing was tested");
}
