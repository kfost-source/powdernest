//! The direct search for jobs of many small parts (`local_update`), end to
//! end. That its placements are the exact optimum of the score is tested
//! next to the packer; here the whole pipeline must accept its layouts, and
//! nothing may change for other jobs.

use pn_engine::pipeline::{nest, NestOptions};
use pn_gen::{GenSpec, Preset, SizeRange};
use pn_model::{Job, Params, PrinterProfile, RotationMode};

fn params(build: f64, threads: u32) -> Params {
    let mut p = Params::from_profile(&PrinterProfile::builtin());
    p.voxel_size_um = 100;
    p.build_volume_mm = [build; 3];
    p.time_budget_s = 600.0;
    p.threads = Some(threads);
    p.seed = 31;
    p.tuning.packing_cells_target = 250_000;
    // Only the direct search, and only for jobs of many small parts.
    p.tuning.adaptive_grid = false;
    p.tuning.lateral_refine = false;
    p.tuning.local_all_jobs = false;
    p.tuning.local_update = true;
    p
}

fn job(preset: Preset, count: usize, build: f64, size: (f64, f64)) -> Job {
    let mut spec = GenSpec::new(31, preset, count, [build; 3]);
    spec.size = Some(SizeRange::AbsoluteMm { min: size.0, max: size.1 });
    pn_engine::gen::generate_job(&spec).0
}

fn run(job: &Job, p: &Params) -> pn_engine::NestOutcome {
    let opts = NestOptions { measure_energy: false, ..Default::default() };
    let out = nest(job, p, &PrinterProfile::builtin(), &opts).unwrap_or_else(|e| panic!("nest failed: {e}"));
    assert!(out.verify.pass, "verifier: {:?}", out.verify.violations);
    assert!(out.warnings.is_empty(), "the packer's layout needed repair: {:?}", out.warnings);
    assert_eq!(out.layout.placements.len() + out.layout.unplaced.len(), job.instance_count());
    out
}

#[test]
fn small_part_jobs_verify_and_do_not_depend_on_the_thread_count() {
    let job = job(Preset::ManySmall, 260, 40.0, (1.5, 3.8));
    let one = run(&job, &params(40.0, 1));
    let four = run(&job, &params(40.0, 4));
    assert_eq!(one.layout, four.layout);
    assert_eq!(one.metrics.parts_placed, 260);
    // It must be the direct search that ran, and be no worse than the other.
    let mut p = params(40.0, 4);
    p.tuning.local_update = false;
    let off = run(&job, &p);
    assert_ne!(one.layout, off.layout);
    eprintln!("build height: {} voxels with the direct search, {} without", one.metrics.build_height_voxels, off.metrics.build_height_voxels);
    assert!(one.metrics.build_height_voxels <= off.metrics.build_height_voxels);
}

#[test]
fn unusual_gaps_margins_and_rotations_verify() {
    for (gl, gd, margin, rot, hollow) in [(0, 0, 0, RotationMode::Ortho24, true), (7, 3, 4, RotationMode::Ortho24, true), (3, 9, 0, RotationMode::None, true), (20, 20, 10, RotationMode::Ortho24, false)] {
        let mut p = params(30.0, 4);
        p.gap_linear_voxels = gl;
        p.gap_diagonal_voxels = gd;
        p.wall_margin_voxels = margin;
        p.rotation_mode = rot;
        p.nest_in_concavities = hollow;
        run(&job(Preset::ManySmall, 220, 30.0, (1.0, 2.8)), &p);
    }
}

#[test]
fn a_build_that_is_too_small_reports_the_parts_left_over() {
    let mut p = params(30.0, 4);
    p.build_volume_mm[2] = 27.0;
    p.gap_linear_voxels = 40;
    p.gap_diagonal_voxels = 40;
    let out = run(&job(Preset::ManySmall, 700, 30.0, (1.0, 2.6)), &p);
    assert!(!out.layout.unplaced.is_empty());
    assert!(out.metrics.parts_placed > 100);
}

#[test]
fn other_jobs_are_touched_only_with_local_all_jobs() {
    let large = job(Preset::Mixed, 40, 40.0, (3.0, 12.0));
    let few = job(Preset::ManySmall, 60, 40.0, (1.5, 3.8));
    for job in [large, few] {
        let on = params(40.0, 4);
        let mut off = on.clone();
        off.tuning.local_update = false;
        let off = run(&job, &off);
        assert_eq!(run(&job, &on).layout, off.layout);
        let mut all = on.clone();
        all.tuning.local_all_jobs = true;
        let all = run(&job, &all);
        assert_ne!(all.layout, off.layout);
        assert_eq!(all.metrics.parts_placed, job.instance_count());
    }
}

/// With `adaptive_grid` the coarse attempt may not place anything above the
/// height floor, whichever search does the placing.
#[test]
fn the_direct_search_respects_the_height_floor() {
    let job = job(Preset::ManySmall, 220, 60.0, (1.5, 3.0));
    let mut p = params(60.0, 4);
    p.gap_linear_voxels = 10;
    p.gap_diagonal_voxels = 10;
    let plain = run(&job, &p);
    p.tuning.adaptive_grid = true;
    let both = run(&job, &p);
    let grid = both.metrics.packing_grid.as_ref().unwrap();
    eprintln!("floor {}, build {} ({}), without the attempt {}", grid.height_floor_voxels, both.metrics.build_height_voxels, grid.reason, plain.metrics.build_height_voxels);
    assert!(grid.coarse_attempt && grid.reason.starts_with("coarse grid"));
    assert_eq!(both.metrics.build_height_voxels, grid.height_floor_voxels);
    assert!(both.metrics.build_height_voxels <= plain.metrics.build_height_voxels);
}
