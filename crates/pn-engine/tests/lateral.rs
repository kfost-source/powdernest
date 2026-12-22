//! The `lateral_refine` switch, end to end. `nest` checks every layout with
//! the independent verifier; here no layout may have needed repair.

use pn_engine::pipeline::{estimate_memory, nest, NestOptions, PackerKind};
use pn_engine::NestOutcome;
use pn_gen::{GenSpec, Preset, SizeRange};
use pn_model::{Job, Params, PrinterProfile, RotationMode, SearchTuning};

fn params(voxel_um: u32, build_mm: [f64; 3], gaps: (u32, u32), margin: u32, seed: u64) -> Params {
    let mut p = Params::from_profile(&PrinterProfile::builtin());
    p.voxel_size_um = voxel_um;
    p.build_volume_mm = build_mm;
    (p.gap_linear_voxels, p.gap_diagonal_voxels) = gaps;
    p.wall_margin_voxels = margin;
    p.seed = seed;
    p.time_budget_s = 600.0;
    p.tuning.max_rounds = Some(2);
    p.tuning.packing_cells_target = 100_000;
    for name in ["adaptive_grid", "local_update", "lateral_refine"] {
        p.tuning.set(name, "false").unwrap();
    }
    p.threads = Some(4);
    p
}

fn job(seed: u64, preset: Preset, count: usize, build: [f64; 3], size: (f64, f64)) -> Job {
    let mut spec = GenSpec::new(seed, preset, count, build);
    spec.size = Some(SizeRange::AbsoluteMm { min: size.0, max: size.1 });
    pn_engine::gen::generate_job(&spec).0
}

fn run(job: &Job, p: &Params) -> NestOutcome {
    let out = nest(job, p, &PrinterProfile::builtin(), &NestOptions { measure_energy: false, ..Default::default() }).unwrap_or_else(|e| panic!("nest failed: {e}"));
    assert!(out.verify.pass, "verifier: {:?}", out.verify.violations);
    assert!(out.warnings.is_empty(), "the packer's layout needed repair: {:?}", out.warnings);
    out
}

fn with(p: &Params) -> Params {
    let mut q = p.clone();
    q.tuning.set("lateral_refine", "true").unwrap();
    q
}

#[test]
fn layouts_verify_and_no_part_is_lost_across_settings() {
    let cases: Vec<(u32, [f64; 3], (u32, u32), u32, Preset, usize, (f64, f64), RotationMode, bool)> = vec![
        (100, [30.0, 30.0, 60.0], (20, 20), 0, Preset::Mixed, 40, (4.0, 12.0), RotationMode::Ortho24, true),
        (100, [25.0, 25.0, 60.0], (0, 0), 0, Preset::Adversarial, 30, (4.0, 14.0), RotationMode::Ortho24, true),
        (50, [12.0, 12.0, 20.0], (7, 3), 4, Preset::ManySmall, 60, (1.5, 5.0), RotationMode::Ortho24, true),
        (50, [18.0, 18.0, 40.0], (3, 9), 0, Preset::Adversarial, 30, (3.0, 10.0), RotationMode::Ortho24, true),
        (10, [3.0, 3.0, 6.0], (20, 20), 2, Preset::Mixed, 30, (0.5, 1.6), RotationMode::None, true),
        (100, [40.0, 40.0, 60.0], (30, 30), 10, Preset::LargeWithFiller, 40, (3.0, 20.0), RotationMode::Ortho24, true),
        (73, [15.0, 15.0, 40.0], (5, 5), 1, Preset::Mixed, 24, (3.0, 9.0), RotationMode::Fine45, true),
        (100, [25.0, 25.0, 60.0], (5, 5), 0, Preset::Adversarial, 24, (4.0, 14.0), RotationMode::Ortho24, false),
    ];
    let mut lower = 0;
    for (i, (voxel, build, gaps, margin, preset, count, size, rot, concave)) in cases.into_iter().enumerate() {
        let mut p = params(voxel, build, gaps, margin, 300 + i as u64);
        p.rotation_mode = rot;
        p.nest_in_concavities = concave;
        let job = job(p.seed, preset, count, build, size);
        let (off, on) = (run(&job, &p), run(&job, &with(&p)));
        assert_eq!(on.metrics.parts_placed, off.metrics.parts_placed, "case {i}");
        assert!(on.metrics.min_gap_linear.is_none_or(|g| g >= gaps.0) && on.metrics.min_gap_diagonal.is_none_or(|g| g >= gaps.1), "case {i}");
        eprintln!(
            "case {i}: height {} -> {} voxels, mean {:.3} -> {:.3} mm",
            off.metrics.build_height_voxels, on.metrics.build_height_voxels, off.metrics.mean_part_height_mm, on.metrics.mean_part_height_mm
        );
        // Refinement keeps the plain result unless the other one is better.
        let score = |o: &NestOutcome| (o.metrics.build_height_voxels, o.metrics.mean_part_height_mm);
        assert!(score(&on) <= score(&off), "case {i}: the switch made the layout worse");
        lower += (on.metrics.build_height_voxels < off.metrics.build_height_voxels) as usize;
    }
    assert!(lower >= 2, "the switch lowered only {lower} of the builds");
}

#[test]
fn the_layout_does_not_depend_on_the_thread_count() {
    let build = [40.0, 40.0, 40.0];
    let p = with(&params(100, build, (10, 10), 0, 7));
    let job = job(7, Preset::Mixed, 30, build, (3.0, 12.0));
    let a = run(&job, &p);
    for threads in [1, 3, 4] {
        let mut q = p.clone();
        q.threads = Some(threads);
        assert_eq!(a.layout, run(&job, &q).layout, "{threads} threads");
    }
}

#[test]
fn the_switch_is_on_by_default_and_its_memory_is_declared() {
    assert!(SearchTuning::default().lateral_refine);
    let p = params(100, [40.0; 3], (10, 10), 0, 1);
    let job = Job::default();
    let extra = estimate_memory(&job, &with(&p), PackerKind::TrueShape) - estimate_memory(&job, &p, PackerKind::TrueShape);
    assert_eq!(extra, pn_engine::lateral::MEMORY_BYTES);
}

/// The other experimental switches change what refinement starts from: a
/// coarser or finer packing grid, and a different search.
#[test]
fn works_together_with_the_other_switches() {
    let cases = [(Preset::ManySmall, 260, 30.0, (1.2, 2.9)), (Preset::Mixed, 40, 30.0, (3.0, 11.0)), (Preset::Adversarial, 30, 25.0, (4.0, 14.0)), (Preset::LargeWithFiller, 60, 40.0, (2.0, 18.0))];
    for (i, (preset, count, side, size)) in cases.into_iter().enumerate() {
        let build = [side, side, 60.0];
        let mut p = params(100, build, (10, 10), 0, 400 + i as u64);
        p.tuning.set("adaptive_grid", "true").unwrap();
        p.tuning.set("local_update", "true").unwrap();
        if i > 0 {
            // let the direct search take jobs of any kind
            p.tuning.set("local_max_size", "1").unwrap();
            p.tuning.set("local_min_parts", "1").unwrap();
            p.tuning.set("local_cells", "4").unwrap();
        }
        let job = job(p.seed, preset, count, build, size);
        let without = run(&job, &p);
        let all = run(&job, &with(&p));
        let mut one = with(&p);
        one.threads = Some(1);
        eprintln!("case {i}: height {} -> {} voxels, all {} parts", without.metrics.build_height_voxels, all.metrics.build_height_voxels, all.metrics.parts_placed);
        assert_eq!(all.metrics.parts_placed, job.instance_count(), "case {i}");
        assert!(all.metrics.build_height_voxels <= without.metrics.build_height_voxels, "case {i}");
        assert_eq!(all.layout, run(&job, &one).layout, "case {i}: depends on the thread count");
    }
}
