//! Tests of the per-job packing grid (`adaptive_grid`).

use pn_engine::grid_choice::height_floor;
use pn_engine::pipeline::{nest, NestOptions, StopReason};
use pn_engine::{Metrics, NestOutcome, ShapeCache};
use pn_gen::{GenSpec, Preset, ShapeKind, SizeRange};
use pn_model::{Job, Params, PartEntry, PrinterProfile, RotationMode, UnplacedReason};
use std::sync::atomic::Ordering;
use std::sync::Arc;

fn params(build_mm: [f64; 3], adaptive: bool) -> Params {
    let mut p = Params::from_profile(&PrinterProfile::builtin());
    p.voxel_size_um = 100;
    p.build_volume_mm = build_mm;
    p.gap_linear_voxels = 10;
    p.gap_diagonal_voxels = 10;
    p.time_budget_s = 600.0;
    p.tuning.packing_cells_target = 500_000;
    p.tuning.local_update = false;
    p.tuning.lateral_refine = false;
    p.tuning.adaptive_grid = adaptive;
    p.threads = Some(4);
    p
}

fn random_job(seed: u64, count: usize, build: [f64; 3], min: f64, max: f64) -> Job {
    let mut spec = GenSpec::new(seed, Preset::Mixed, count, build);
    spec.size = Some(SizeRange::AbsoluteMm { min, max });
    pn_engine::gen::generate_job(&spec).0
}

fn part(kind: ShapeKind, size: f64, seed: u64, copies: u32) -> PartEntry {
    let (mesh, rep) = pn_io::import_raw(&pn_gen::make_shape(kind, size, seed), 1.0, &pn_io::ImportOptions::default()).unwrap();
    let mut p = PartEntry::new("part", mesh, rep);
    p.quantity = copies;
    p
}

fn run(job: &Job, p: &Params) -> NestOutcome {
    let out = nest(job, p, &PrinterProfile::builtin(), &NestOptions { measure_energy: false, ..Default::default() }).unwrap();
    assert!(out.verify.pass, "verifier: {:?}", out.verify.violations);
    assert!(out.warnings.is_empty(), "the packer's layout needed repair: {:?}", out.warnings);
    assert_eq!(out.layout.placements.len() + out.layout.unplaced.len(), job.instance_count());
    out
}

fn floor_of(job: &Job, p: &Params) -> i64 {
    height_floor(&pn_engine::prep::prepare(job, p, Arc::new(ShapeCache::new())))
}

#[test]
fn a_sparse_job_is_finished_on_the_coarse_grid_at_the_height_floor() {
    let build = [50.0, 50.0, 50.0];
    for (seed, margin) in [(5, 0), (6, 7)] {
        let job = random_job(seed, 14, build, 4.0, 14.0);
        let (mut on, mut off) = (params(build, true), params(build, false));
        on.wall_margin_voxels = margin;
        off.wall_margin_voxels = margin;
        let a = run(&job, &on);
        let b = run(&job, &off);
        let floor = floor_of(&job, &on);
        let g = a.metrics.packing_grid.clone().unwrap();
        assert!(g.coarse_attempt && g.reason.starts_with("coarse grid"), "{g:?}");
        assert_eq!(g.height_floor_voxels, floor);
        assert_eq!(a.metrics.build_height_voxels, floor);
        assert!(a.layout.unplaced.is_empty());
        assert!(b.metrics.build_height_voxels >= floor, "a layout beat the height floor");
        // Same inputs, another thread count: the same layout and choice.
        on.threads = Some(2);
        let c = run(&job, &on);
        assert_eq!(a.layout, c.layout, "the layout depends on the thread count");
        assert_eq!(c.metrics.packing_grid, Some(g));
    }
}

#[test]
fn a_dense_job_gets_the_same_layout_as_without_the_switch() {
    let build = [30.0, 30.0, 60.0];
    // Too many parts for one layer, but not so many that the attempt is
    // skipped: it is made, fails and must leave no trace in the layout.
    let job = random_job(11, 90, build, 2.0, 5.0);
    let a = run(&job, &params(build, true));
    let b = run(&job, &params(build, false));
    assert!(b.metrics.build_height_voxels > floor_of(&job, &params(build, false)));
    let g = a.metrics.packing_grid.unwrap();
    assert!(g.coarse_attempt && g.reason.starts_with("planned grid"), "{g:?}");
    assert_eq!(a.layout, b.layout);
    assert_eq!(a.metrics.search_rounds, b.metrics.search_rounds);
    assert_eq!(b.metrics.packing_grid, None);
}

#[test]
fn a_job_too_full_for_one_layer_skips_the_attempt() {
    let build = [20.0, 20.0, 60.0];
    let job = Job { parts: vec![part(ShapeKind::Box, 6.0, 3, 12)] };
    let mut p = params(build, true);
    p.rotation_mode = RotationMode::None;
    let out = run(&job, &p);
    let g = out.metrics.packing_grid.unwrap();
    assert!(!g.coarse_attempt && g.reason.contains('%'), "{g:?}");
}

#[test]
fn cancelling_during_the_attempt_returns_a_valid_partial_layout() {
    let build = [50.0, 50.0, 50.0];
    let job = random_job(5, 14, build, 4.0, 14.0);
    let opts = NestOptions { measure_energy: false, ..Default::default() };
    opts.cancel.store(true, Ordering::Relaxed);
    let out = nest(&job, &params(build, true), &PrinterProfile::builtin(), &opts).unwrap();
    assert!(out.verify.pass);
    assert_eq!(out.stop_reason, StopReason::Cancelled);
    assert!(out.layout.unplaced.iter().all(|u| u.reason == UnplacedReason::NotAttempted));
    assert_eq!(out.layout.placements.len() + out.layout.unplaced.len(), job.instance_count());
}

#[test]
fn records_written_before_the_switches_existed_replay_without_them() {
    let mut p = Params::from_profile(&PrinterProfile::builtin());
    assert!(p.tuning.adaptive_grid && p.tuning.local_update && p.tuning.local_all_jobs && p.tuning.lateral_refine);
    let mut v = serde_json::to_value(&p).unwrap();
    let t = v["tuning"].as_object_mut().unwrap();
    for name in ["adaptive_grid", "probe_cells_target", "local_update", "local_all_jobs", "local_other_cells", "lateral_refine", "lateral_rounds", "multi_step_removal", "multi_step_moves"] {
        assert!(t.remove(name).is_some(), "{name}");
    }
    p.tuning.adaptive_grid = false;
    p.tuning.local_update = false;
    p.tuning.local_all_jobs = false;
    p.tuning.lateral_refine = false;
    assert_eq!(serde_json::from_value::<Params>(v).unwrap(), p);
    // Without the switch the metrics are written exactly as before.
    let m = serde_json::to_value(Metrics::default()).unwrap();
    assert!(m.get("packing_grid").is_none());
    assert_eq!(serde_json::from_value::<Metrics>(m).unwrap(), Metrics::default());
}
