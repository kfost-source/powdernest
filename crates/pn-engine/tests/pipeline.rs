//! End-to-end tests of the nesting pipeline, driven by the part generator.
//! Every layout is checked by the independent verifier inside `nest`; these
//! tests additionally assert that the packer never needed the safety net
//! (no part withdrawn after verification).

use pn_engine::pipeline::{nest, NestError, NestOptions, PackerKind, StopReason};
use pn_gen::{GenSpec, Preset, SizeRange};
use pn_model::{Job, Params, PrinterProfile, RotationMode, UnplacedReason};
use std::sync::atomic::Ordering;

fn params(voxel_um: u32, build_mm: [f64; 3], gl: u32, gd: u32, margin: u32) -> Params {
    let mut p = Params::from_profile(&PrinterProfile::builtin());
    p.voxel_size_um = voxel_um;
    p.build_volume_mm = build_mm;
    p.gap_linear_voxels = gl;
    p.gap_diagonal_voxels = gd;
    p.wall_margin_voxels = margin;
    p.time_budget_s = 600.0;
    p.tuning.max_rounds = Some(3);
    p.tuning.packing_cells_target = 250_000;
    p.threads = Some(4);
    p
}

fn random_job(seed: u64, preset: Preset, count: usize, build: [f64; 3], size: Option<(f64, f64)>) -> Job {
    let mut spec = GenSpec::new(seed, preset, count, build);
    spec.size = size.map(|(min, max)| SizeRange::AbsoluteMm { min, max });
    let (job, notes) = pn_engine::gen::generate_job(&spec);
    assert!(notes.is_empty(), "generated parts must import cleanly: {notes:?}");
    assert!(!job.parts.is_empty());
    job
}

fn run(job: &Job, p: &Params, packer: PackerKind) -> pn_engine::NestOutcome {
    let opts = NestOptions { packer, measure_energy: false, ..Default::default() };
    let out = nest(job, p, &PrinterProfile::builtin(), &opts).unwrap_or_else(|e| panic!("nest failed: {e}"));
    assert!(out.verify.pass, "verifier: {:?}", out.verify.violations);
    assert!(out.warnings.is_empty(), "the packer's layout needed repair: {:?}", out.warnings);
    assert_eq!(out.layout.placements.len() + out.layout.unplaced.len(), job.instance_count());
    out
}

#[test]
fn random_jobs_across_voxel_sizes_volumes_and_gaps_all_verify() {
    // (voxel µm, build mm, gaps, margin, preset, count, part size mm, rotation)
    let cases: Vec<(u32, [f64; 3], (u32, u32), u32, Preset, usize, (f64, f64), RotationMode)> = vec![
        (100, [40.0, 40.0, 40.0], (20, 20), 0, Preset::Mixed, 14, (4.0, 12.0), RotationMode::Ortho24),
        (100, [30.0, 50.0, 25.0], (0, 0), 0, Preset::Mixed, 18, (3.0, 9.0), RotationMode::Ortho24),
        (50, [20.0, 20.0, 20.0], (7, 3), 4, Preset::ManySmall, 16, (1.5, 5.0), RotationMode::Ortho24),
        (50, [25.0, 25.0, 25.0], (3, 9), 0, Preset::Adversarial, 10, (3.0, 10.0), RotationMode::Ortho24),
        (10, [4.0, 4.0, 4.0], (20, 20), 2, Preset::Mixed, 8, (0.5, 1.6), RotationMode::Ortho24),
        (10, [5.0, 4.0, 3.0], (0, 5), 0, Preset::Adversarial, 6, (0.6, 1.8), RotationMode::None),
        (100, [60.0, 60.0, 30.0], (60, 60), 10, Preset::LargeWithFiller, 12, (3.0, 20.0), RotationMode::Ortho24),
        (73, [30.0, 30.0, 30.0], (5, 5), 1, Preset::Mixed, 8, (3.0, 9.0), RotationMode::Fine45),
    ];
    for (i, (voxel, build, (gl, gd), margin, preset, count, size, rot)) in cases.into_iter().enumerate() {
        let mut p = params(voxel, build, gl, gd, margin);
        p.rotation_mode = rot;
        p.seed = 100 + i as u64;
        let job = random_job(p.seed, preset, count, build, Some(size));
        let out = run(&job, &p, PackerKind::TrueShape);
        assert!(out.metrics.parts_placed > 0, "case {i}: nothing placed");
        // The achieved gaps can never be below the request.
        if let Some(g) = out.metrics.min_gap_linear {
            assert!(g >= gl, "case {i}");
        }
        if let Some(g) = out.metrics.min_gap_diagonal {
            assert!(g >= gd, "case {i}");
        }
        let base = run(&job, &p, PackerKind::BoundingBox);
        assert!(base.metrics.parts_placed > 0, "case {i}: baseline placed nothing");
        eprintln!(
            "case {i}: true-shape {}/{} at {:.2} mm, baseline {}/{} at {:.2} mm",
            out.metrics.parts_placed, out.metrics.parts_requested, out.metrics.build_height_mm, base.metrics.parts_placed, base.metrics.parts_requested, base.metrics.build_height_mm
        );
    }
}

#[test]
fn same_inputs_and_seed_give_the_same_layout() {
    let build = [40.0, 40.0, 40.0];
    let mut p = params(100, build, 10, 10, 0);
    p.tuning.max_rounds = Some(5);
    p.seed = 7;
    let job = random_job(7, Preset::Mixed, 24, build, Some((3.0, 12.0)));
    let a = run(&job, &p, PackerKind::TrueShape);
    let b = run(&job, &p, PackerKind::TrueShape);
    assert_eq!(a.layout, b.layout, "two runs with the same inputs differ");
    assert_eq!(a.metrics.build_height_voxels, b.metrics.build_height_voxels);
    assert_eq!(a.metrics.search_rounds, b.metrics.search_rounds);
    // A different thread count must not change the result either.
    let mut p2 = p.clone();
    p2.threads = Some(2);
    let c = run(&job, &p2, PackerKind::TrueShape);
    assert_eq!(a.layout, c.layout, "the layout depends on the thread count");
    // A different seed is allowed to differ, but must still verify.
    let mut p3 = p.clone();
    p3.seed = 8;
    run(&job, &p3, PackerKind::TrueShape);
}

#[test]
fn a_part_that_cannot_fit_is_rejected_by_name_before_nesting() {
    let build = [20.0, 20.0, 20.0];
    let p = params(100, build, 5, 5, 0);
    let mut job = random_job(3, Preset::Mixed, 4, build, Some((3.0, 6.0)));
    let raw = pn_gen::make_shape(pn_gen::ShapeKind::LongRod, 60.0, 1);
    let (mesh, rep) = pn_io::import_raw(&raw, 1.0, &pn_io::ImportOptions::default()).unwrap();
    let mut big = pn_model::PartEntry::new("oversize-rod", mesh, rep);
    big.quantity = 2;
    job.parts.push(big);
    let out = run(&job, &p, PackerKind::TrueShape);
    let too_large: Vec<_> = out.layout.unplaced.iter().filter(|u| u.reason == UnplacedReason::TooLarge).collect();
    assert_eq!(too_large.len(), 2);
    assert!(too_large[0].detail.contains("oversize-rod") && too_large[0].detail.contains("does not fit"));
    assert_eq!(out.metrics.parts_placed, job.instance_count() - 2);
}

#[test]
fn invalid_parameters_and_tiny_memory_budgets_are_refused() {
    let build = [20.0, 20.0, 20.0];
    let job = random_job(1, Preset::Mixed, 3, build, Some((3.0, 6.0)));
    let mut p = params(100, build, 5, 5, 0);
    p.voxel_size_um = 5;
    match nest(&job, &p, &PrinterProfile::builtin(), &NestOptions::default()) {
        Err(NestError::InvalidParams(e)) => assert!(e.iter().any(|f| f.field == "voxel_size_um")),
        other => panic!("expected a parameter error, got {:?}", other.map(|_| ())),
    }
    let mut p = params(100, build, 5, 5, 0);
    p.memory_budget_gb = Some(0.25);
    match nest(&job, &p, &PrinterProfile::builtin(), &NestOptions::default()) {
        Err(e @ NestError::Memory { .. }) => assert!(e.to_string().contains("memory budget")),
        other => panic!("expected a memory refusal, got {:?}", other.map(|_| ())),
    }
    assert!(matches!(nest(&Job::default(), &params(100, build, 5, 5, 0), &PrinterProfile::builtin(), &NestOptions::default()), Err(NestError::EmptyJob)));
}

#[test]
fn cancelling_returns_a_valid_partial_layout() {
    let build = [40.0, 40.0, 40.0];
    let p = params(100, build, 5, 5, 0);
    let job = random_job(5, Preset::Mixed, 20, build, Some((3.0, 9.0)));
    let opts = NestOptions { measure_energy: false, ..Default::default() };
    opts.cancel.store(true, Ordering::Relaxed);
    let out = nest(&job, &p, &PrinterProfile::builtin(), &opts).unwrap();
    assert!(out.verify.pass);
    assert_eq!(out.stop_reason, StopReason::Cancelled);
    assert!(out.layout.unplaced.iter().all(|u| u.reason == UnplacedReason::NotAttempted));
    assert_eq!(out.layout.placements.len() + out.layout.unplaced.len(), job.instance_count());
}

#[test]
fn priority_decides_which_parts_are_left_out() {
    // A volume too small for everything: the high-priority part must be in.
    let build = [12.0, 12.0, 6.0];
    let mut p = params(100, build, 5, 5, 0);
    p.rotation_mode = RotationMode::None;
    let raw = pn_gen::make_shape(pn_gen::ShapeKind::Box, 5.0, 3);
    let (mesh, rep) = pn_io::import_raw(&raw, 1.0, &pn_io::ImportOptions::default()).unwrap();
    let mut low = pn_model::PartEntry::new("low", mesh.clone(), rep.clone());
    low.quantity = 12;
    let mut high = pn_model::PartEntry::new("high", mesh, rep);
    high.priority = 5;
    high.quantity = 2;
    let job = Job { parts: vec![low, high] };
    let out = run(&job, &p, PackerKind::TrueShape);
    assert!(!out.layout.unplaced.is_empty(), "the test volume should be too small for all parts");
    assert_eq!(out.layout.placements.iter().filter(|pl| pl.part == 1).count(), 2, "both high-priority parts must be placed");
}

#[test]
fn concavity_nesting_can_be_switched_off() {
    // A deep-pocket block and small cubes in a volume where the cubes fit
    // inside the pocket. With nesting on, at least one cube goes inside the
    // block's bounding box; with nesting off, none may.
    let build = [30.0, 30.0, 30.0];
    let opts = pn_io::ImportOptions::default();
    let (block, rb) = pn_io::import_raw(&pn_gen::make_shape(pn_gen::ShapeKind::DeepPocket, 24.0, 11), 1.0, &opts).unwrap();
    let (cube, rc) = pn_io::import_raw(&pn_gen::make_shape(pn_gen::ShapeKind::Box, 3.0, 2), 1.0, &opts).unwrap();
    let mut cubes = pn_model::PartEntry::new("cube", cube, rc);
    cubes.quantity = 40;
    let job = Job { parts: vec![pn_model::PartEntry::new("block", block, rb), cubes] };
    let inside = |out: &pn_engine::NestOutcome| -> usize {
        let grid = out.grid;
        let bb = |pl: &pn_model::Placement| {
            let e = pn_engine::shapes::voxel_dims(pn_engine::shapes::rotated_extent(&job.parts[pl.part as usize].mesh, pl.rotation), grid.voxel_nm);
            (pl.translation, [pl.translation[0] + e[0], pl.translation[1] + e[1], pl.translation[2] + e[2]])
        };
        let Some(block) = out.layout.placements.iter().find(|p| p.part == 0) else { return 0 };
        let (blo, bhi) = bb(block);
        out.layout.placements.iter().filter(|p| p.part == 1).filter(|p| { let (lo, hi) = bb(p); (0..3).all(|a| lo[a] >= blo[a] && hi[a] <= bhi[a]) }).count()
    };
    let mut p = params(100, build, 3, 3, 0);
    p.tuning.packing_cells_target = 600_000;
    let on = run(&job, &p, PackerKind::TrueShape);
    p.nest_in_concavities = false;
    let off = run(&job, &p, PackerKind::TrueShape);
    eprintln!("cubes inside the block's bounding box: {} with nesting on, {} with nesting off", inside(&on), inside(&off));
    assert!(inside(&on) > 0, "with nesting on, cubes should use the pocket");
    assert_eq!(inside(&off), 0, "with nesting off, no cube may sit inside the block");
}

/// Regression: found on the first Reference-scale run. Refinement of a large
/// part picks the regions to test from its downward-facing surface; a box
/// whose bottom face lies exactly on a cell boundary touched no open cell,
/// so its underside was never tested and it was slid into the part below.
/// The verifier caught it; the packer must not produce it.
#[test]
fn large_aligned_boxes_are_not_slid_into_each_other() {
    let build = [40.0, 40.0, 60.0];
    let mut p = params(50, build, 20, 20, 0);
    p.rotation_mode = RotationMode::None;
    let cube = |sx: i32, sy: i32, sz: i32| {
        let v = vec![[0, 0, 0], [sx, 0, 0], [sx, sy, 0], [0, sy, 0], [0, 0, sz], [sx, 0, sz], [sx, sy, sz], [0, sy, sz]];
        let t = vec![[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7]];
        pn_model::Mesh { vertices: v, triangles: t }
    };
    // 30 x 30 x 12 mm: 600 x 600 x 240 voxels, far more than one window
    let mut slab = pn_model::PartEntry::new("slab", cube(30_000_000, 30_000_000, 12_000_000), Default::default());
    slab.quantity = 3;
    let job = Job { parts: vec![slab] };
    let out = run(&job, &p, PackerKind::TrueShape);
    assert_eq!(out.metrics.parts_placed, 3);
    // three slabs with exactly the requested 1.0 mm between them
    assert_eq!(out.metrics.min_gap_linear, Some(20));
    assert_eq!(out.metrics.build_height_voxels, 3 * 240 + 2 * 20);
}
