//! The nesting pipeline: validate, prepare, pack, refine, verify, measure.
//!
//! This is the engine's public entry point. Nothing here knows about the
//! user interface or any machine; the hardware is only consulted to derive
//! default thread and memory limits.

use crate::grid_choice::GridChoice;
use crate::metrics::{layout_metrics, EnergyMetrics, Metrics};
use crate::prep::prepare;
use crate::shapes::ShapeCache;
use pn_model::{BuildGrid, FieldError, Job, Layout, Params, PrinterProfile, UnplacedPart, UnplacedReason};
use pn_verify::{VerifyOptions, VerifyReport};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PackerKind {
    #[serde(rename = "true_shape")]
    TrueShape,
    #[serde(rename = "bounding_box")]
    BoundingBox,
}

impl PackerKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            PackerKind::TrueShape => "true_shape",
            PackerKind::BoundingBox => "bounding_box",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stage {
    Prepare,
    Pack,
    Refine,
    Verify,
    Done,
}

/// A progress report. `placed`, `height_mm` and `density` describe the best
/// layout held so far.
#[derive(Clone, Debug)]
pub struct Progress {
    pub stage: Stage,
    /// 0..1 within the whole run (an estimate).
    pub fraction: f32,
    pub message: String,
    pub placed: usize,
    pub requested: usize,
    pub height_mm: f64,
    pub density: f64,
    pub round: u32,
    pub elapsed_s: f64,
}

pub type ProgressFn = Arc<dyn Fn(&Progress) + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StopReason {
    /// The packer makes a single pass and has no search to converge.
    #[serde(rename = "single_pass")]
    SinglePass,
    /// The search stopped because further rounds brought no improvement.
    #[serde(rename = "converged")]
    Converged,
    /// Every part is placed and, on the packing grid, the build is as low
    /// as its tallest part allows, so no search can lower it.
    #[serde(rename = "height_floor")]
    HeightFloor,
    #[serde(rename = "round_limit")]
    RoundLimit,
    #[serde(rename = "time_budget")]
    TimeBudget,
    #[serde(rename = "cancelled")]
    Cancelled,
}

impl StopReason {
    pub fn as_str(&self) -> &'static str {
        match self {
            StopReason::SinglePass => "single_pass",
            StopReason::Converged => "converged",
            StopReason::HeightFloor => "height_floor",
            StopReason::RoundLimit => "round_limit",
            StopReason::TimeBudget => "time_budget",
            StopReason::Cancelled => "cancelled",
        }
    }
    pub fn describe(&self) -> &'static str {
        match self {
            StopReason::SinglePass => "finished in a single pass",
            StopReason::Converged => "stopped early: further search brought no improvement",
            StopReason::HeightFloor => "stopped early: the build is as low as its tallest part allows",
            StopReason::RoundLimit => "stopped at the round limit",
            StopReason::TimeBudget => "stopped at the time budget",
            StopReason::Cancelled => "cancelled by the operator",
        }
    }
}

#[derive(Clone)]
pub struct NestOptions {
    pub packer: PackerKind,
    pub cancel: Arc<AtomicBool>,
    pub progress: Option<ProgressFn>,
    pub measure_energy: bool,
    pub measure_gaps: bool,
    /// Voxelization cache to reuse across runs (the application keeps one).
    pub cache: Option<Arc<ShapeCache>>,
}

impl Default for NestOptions {
    fn default() -> Self {
        NestOptions { packer: PackerKind::TrueShape, cancel: Arc::new(AtomicBool::new(false)), progress: None, measure_energy: true, measure_gaps: true, cache: None }
    }
}

#[derive(Clone, Debug)]
pub struct NestOutcome {
    pub layout: Layout,
    pub metrics: Metrics,
    pub verify: VerifyReport,
    /// The parameters actually used, with the automatic thread and memory
    /// defaults filled in.
    pub params: Params,
    pub grid: BuildGrid,
    pub packer: PackerKind,
    pub stop_reason: StopReason,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug)]
pub enum NestError {
    InvalidParams(Vec<FieldError>),
    EmptyJob,
    /// The run would not fit in memory; nothing was allocated.
    Memory { needed_bytes: u64, budget_bytes: u64, available_bytes: u64 },
    Internal(String),
}

impl std::fmt::Display for NestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let gb = |b: u64| b as f64 / (1u64 << 30) as f64;
        match self {
            NestError::InvalidParams(e) => {
                write!(f, "invalid parameters: ")?;
                for (i, x) in e.iter().enumerate() {
                    write!(f, "{}{}", if i > 0 { " " } else { "" }, x.message)?;
                }
                Ok(())
            }
            NestError::EmptyJob => write!(f, "there are no parts to nest; add files or generate random parts first"),
            NestError::Memory { needed_bytes, budget_bytes, available_bytes } => {
                if needed_bytes > budget_bytes {
                    write!(
                        f,
                        "this job needs about {:.1} GB but the memory budget is {:.1} GB. Raise the budget, use a larger voxel size, or reduce the number of parts.",
                        gb(*needed_bytes),
                        gb(*budget_bytes)
                    )
                } else {
                    write!(
                        f,
                        "this job needs about {:.1} GB but only {:.1} GB of physical memory is free. Close other applications and try again.",
                        gb(*needed_bytes),
                        gb(*available_bytes)
                    )
                }
            }
            NestError::Internal(m) => write!(f, "internal error: {m}"),
        }
    }
}

impl std::error::Error for NestError {}

/// What a packer is given to observe cancellation, time and progress.
pub struct Control<'a> {
    pub cancel: &'a AtomicBool,
    pub progress: Option<&'a ProgressFn>,
    pub start: Instant,
    pub time_budget_s: f64,
    pub requested: usize,
}

impl Control<'_> {
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
    pub fn elapsed(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }
    pub fn out_of_time(&self) -> bool {
        self.elapsed() >= self.time_budget_s
    }
    #[allow(clippy::too_many_arguments)]
    pub fn report(&self, stage: Stage, fraction: f32, message: &str, placed: usize, height_mm: f64, density: f64, round: u32) {
        if let Some(p) = self.progress {
            p(&Progress { stage, fraction, message: message.to_string(), placed, requested: self.requested, height_mm, density, round, elapsed_s: self.elapsed() });
        }
    }
}

pub struct PackResult {
    pub layout: Layout,
    pub rounds: u32,
    pub stop_reason: StopReason,
    pub pack_seconds: f64,
    pub refine_seconds: f64,
    /// Set when the packing grid was chosen per job.
    pub grid: Option<GridChoice>,
}

/// The detected hardware (probed once per process).
pub fn system() -> &'static pn_sys::SystemInfo {
    static S: OnceLock<pn_sys::SystemInfo> = OnceLock::new();
    S.get_or_init(pn_sys::detect)
}

/// Fill in the automatic thread count and memory budget.
pub fn resolve_params(params: &Params) -> Params {
    let sys = system();
    let mut p = params.clone();
    if p.threads.is_none() {
        p.threads = Some(pn_sys::default_threads(sys) as u32);
    }
    if p.memory_budget_gb.is_none() {
        p.memory_budget_gb = Some(pn_sys::default_memory_budget_bytes(sys) as f64 / (1u64 << 30) as f64);
    }
    p
}

/// Estimate of the memory a run needs, in bytes, before anything large is
/// allocated.
pub fn estimate_memory(job: &Job, params: &Params, packer: PackerKind) -> u64 {
    let mesh_bytes: u64 = job.parts.iter().map(|p| (p.mesh.vertices.len() * 12 + p.mesh.triangles.len() * 12) as u64).sum();
    // rotated solids cache + verifier brick cache + working copies of meshes
    let base = 3 * mesh_bytes + (768u64 << 20) + (256u64 << 20);
    match packer {
        PackerKind::BoundingBox => base,
        PackerKind::TrueShape => base + crate::pack::estimate_grid_bytes(job, params) + if params.tuning.lateral_refine { crate::lateral::MEMORY_BYTES } else { 0 },
    }
}

/// Nest a job. Returns a layout only after the independent verifier has
/// passed it; parts the verifier objects to are withdrawn and listed as
/// unplaced.
pub fn nest(job: &Job, params: &Params, profile: &PrinterProfile, opts: &NestOptions) -> Result<NestOutcome, NestError> {
    let t_total = Instant::now();
    let errors = params.validate(profile);
    if !errors.is_empty() {
        return Err(NestError::InvalidParams(errors));
    }
    if job.instance_count() == 0 {
        return Err(NestError::EmptyJob);
    }
    let params = resolve_params(params);
    let threads = params.threads.unwrap_or(1).max(1) as usize;
    let budget = (params.memory_budget_gb.unwrap_or(8.0) * (1u64 << 30) as f64) as u64;
    let needed = estimate_memory(job, &params, opts.packer);
    let used_now = pn_sys::process_stats().working_set_bytes;
    let available = pn_sys::available_ram_bytes();
    if needed + used_now > budget || (available > 0 && needed > available) {
        return Err(NestError::Memory { needed_bytes: needed + used_now, budget_bytes: budget, available_bytes: available });
    }

    let sys = system();
    let perf = sys.cpu.performance.clone();
    let pin = threads <= perf.len() && !sys.cpu.efficiency.is_empty();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(|i| format!("nest-{i}"))
        .start_handler(move |_| {
            if pin {
                pn_sys::pin_current_thread(&perf);
            }
        })
        .build()
        .map_err(|e| NestError::Internal(format!("could not start worker threads: {e}")))?;

    let meter = opts.measure_energy.then(pn_sys::EnergyMeter::start);
    let stats0 = pn_sys::process_stats();
    let cache = opts.cache.clone().unwrap_or_else(|| Arc::new(ShapeCache::new()));
    let ctl = Control { cancel: &opts.cancel, progress: opts.progress.as_ref(), start: t_total, time_budget_s: params.time_budget_s, requested: job.instance_count() };

    let result = pool.install(|| -> Result<NestOutcome, NestError> {
        ctl.report(Stage::Prepare, 0.0, "Preparing parts", 0, 0.0, 0.0, 0);
        let t0 = Instant::now();
        let prep = prepare(job, &params, cache);
        let prepare_s = t0.elapsed().as_secs_f64();

        let mut packed = match opts.packer {
            PackerKind::BoundingBox => {
                let t = Instant::now();
                let layout = crate::baseline::pack(&prep);
                PackResult { layout, rounds: 1, stop_reason: StopReason::SinglePass, pack_seconds: t.elapsed().as_secs_f64(), refine_seconds: 0.0, grid: None }
            }
            PackerKind::TrueShape => crate::pack::run(&prep, &ctl),
        };
        packed.layout.unplaced.extend(prep.too_large.iter().cloned());
        if ctl.cancelled() {
            packed.stop_reason = StopReason::Cancelled;
        }

        // The verifier is the gate. Anything it objects to is withdrawn.
        let t0 = Instant::now();
        let mut warnings = Vec::new();
        let vopts = VerifyOptions { measure_gaps: opts.measure_gaps, cancel: None, ..VerifyOptions::default() };
        let mut layout = packed.layout;
        let mut report;
        let mut attempts = 0;
        loop {
            let m = layout_metrics(&prep, &layout);
            ctl.report(Stage::Verify, 0.95, "Verifying at print resolution", m.parts_placed, m.build_height_mm, m.packing_density, packed.rounds);
            report = pn_verify::verify(job, &params, &layout, &vopts);
            if report.pass {
                break;
            }
            attempts += 1;
            let withdraw: Vec<(u32, u32)> = if attempts <= 4 && !report.offenders.is_empty() && report.bookkeeping_ok {
                report.offenders.clone()
            } else {
                layout.placements.iter().map(|p| (p.part, p.copy)).collect()
            };
            if withdraw.is_empty() {
                return Err(NestError::Internal(format!(
                    "the verifier rejected an empty layout: {}",
                    report.violations.first().map(|v| v.message.as_str()).unwrap_or("no reason given")
                )));
            }
            warnings.push(format!(
                "the verifier rejected the packer's layout ({}); {} part(s) were withdrawn",
                report.violations.first().map(|v| v.message.as_str()).unwrap_or("no reason given"),
                withdraw.len()
            ));
            let reason = if report.spacing_ok && report.containment_ok { UnplacedReason::NotRemovable } else { UnplacedReason::NoSpace };
            layout.placements.retain(|p| !withdraw.contains(&(p.part, p.copy)));
            for (part, copy) in withdraw {
                layout.unplaced.push(UnplacedPart { part, copy, reason, detail: "withdrawn because the layout did not pass verification with it".into() });
            }
        }
        let verify_s = t0.elapsed().as_secs_f64();

        let mut metrics = layout_metrics(&prep, &layout);
        metrics.min_gap_linear = report.min_gap_linear;
        metrics.min_gap_diagonal = report.min_gap_diagonal;
        metrics.gap_search_extra = report.gap_search_extra;
        metrics.seconds.prepare = prepare_s;
        metrics.seconds.pack = packed.pack_seconds;
        metrics.seconds.refine = packed.refine_seconds;
        metrics.seconds.verify = verify_s;
        metrics.search_rounds = packed.rounds;
        metrics.packing_grid = packed.grid;
        metrics.stop_reason = packed.stop_reason.as_str().to_string();
        metrics.threads = threads;
        debug_assert_eq!(metrics.build_height_voxels, report.height_voxels);
        Ok(NestOutcome { grid: prep.grid, layout, metrics, verify: report, params: params.clone(), packer: opts.packer, stop_reason: packed.stop_reason, warnings })
    });
    drop(pool);

    let mut out = result?;
    let stats1 = pn_sys::process_stats();
    out.metrics.cpu_time_s = stats1.cpu_time_s - stats0.cpu_time_s;
    out.metrics.peak_memory_bytes = stats1.peak_working_set_bytes;
    if let Some(m) = meter {
        let r = m.stop();
        out.metrics.energy = Some(EnergyMetrics {
            source: match r.source {
                pn_sys::EnergySource::Measured => "measured".into(),
                pn_sys::EnergySource::CpuTimeProxy => "cpu_time_proxy".into(),
            },
            cpu_package_j: r.cpu_package_j,
            gpu_j: r.gpu_j,
            total_j: r.total_j,
            cpu_method: r.cpu_method,
            gpu_method: r.gpu_method,
        });
    }
    out.metrics.seconds.total = t_total.elapsed().as_secs_f64();
    ctl_done(opts, &out, t_total);
    Ok(out)
}

fn ctl_done(opts: &NestOptions, out: &NestOutcome, start: Instant) {
    if let Some(p) = &opts.progress {
        p(&Progress {
            stage: Stage::Done,
            fraction: 1.0,
            message: out.stop_reason.describe().to_string(),
            placed: out.metrics.parts_placed,
            requested: out.metrics.parts_requested,
            height_mm: out.metrics.build_height_mm,
            density: out.metrics.packing_density,
            round: out.metrics.search_rounds,
            elapsed_s: start.elapsed().as_secs_f64(),
        });
    }
}

/// Verify an existing layout with the same thread settings as `nest`.
pub fn verify_layout(job: &Job, params: &Params, layout: &Layout, measure_gaps: bool) -> VerifyReport {
    let params = resolve_params(params);
    let threads = params.threads.unwrap_or(1).max(1) as usize;
    match rayon::ThreadPoolBuilder::new().num_threads(threads).build() {
        Ok(pool) => pool.install(|| pn_verify::verify(job, &params, layout, &VerifyOptions { measure_gaps, ..VerifyOptions::default() })),
        Err(_) => pn_verify::verify(job, &params, layout, &VerifyOptions { measure_gaps, ..VerifyOptions::default() }),
    }
}
