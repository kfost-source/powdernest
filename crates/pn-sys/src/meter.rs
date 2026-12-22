//! Platform-neutral energy meter. The platform module supplies the counters
//! through the two small traits below; this file owns the bookkeeping, the
//! sampling thread and the arithmetic.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::{imp, EnergyReading, EnergySource};

/// EMI energy unit: 1 picowatt-hour = 3.6e-9 J.
pub(crate) const JOULES_PER_PWH: f64 = 3.6e-9;

/// Interval between GPU power samples when the GPU has no energy counter.
const SAMPLE_PERIOD: Duration = Duration::from_secs(1);

/// A delta implying more than this average power is a counter reset or a
/// wrap glitch, not a measurement.
const MAX_PLAUSIBLE_WATTS: f64 = 100_000.0;

/// One snapshot of the cumulative CPU energy counters, in picowatt-hours,
/// summed over all packages (wrapping).
#[derive(Clone, Copy, Debug)]
pub(crate) struct CpuSample {
    pub pkg_pwh: u64,
    pub pp0_pwh: Option<u64>,
}

/// Cumulative CPU energy counter (RAPL through EMI, PDH or powercap).
pub(crate) trait CpuCounter: Send {
    /// "emi", "pdh" or "powercap".
    fn method(&self) -> &'static str;
    fn read(&mut self) -> Option<CpuSample>;
}

/// GPU energy source (NVML).
pub(crate) trait GpuCounter: Send + Sync {
    /// Cumulative energy of all GPUs in millijoules; None if the GPU has no
    /// energy counter or the counter is not trustworthy.
    fn energy_mj(&self) -> Option<u64>;
    /// Instantaneous power of all GPUs in watts.
    fn power_w(&self) -> Option<f64>;
}

/// One-time sanity check of a GPU energy counter (millijoules) against the
/// GPU power reading (watts): over three 100 ms steps the energy it reports
/// must lie between half and twice power x time. A counter that over-counts
/// when it is queried, one that only moves in coarse steps and one that is
/// stuck all fail; the meter then integrates sampled power instead, which is
/// always valid. Blocks (sleeping) for about 0.3 s.
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
pub(crate) fn energy_counter_tracks_power(
    power_w: impl Fn() -> Option<f64>,
    energy_mj: impl Fn() -> Option<u64>,
) -> bool {
    const STEPS: u32 = 3;
    const STEP: Duration = Duration::from_millis(100);
    let (Some(p0), Some(e0)) = (power_w(), energy_mj()) else { return false };
    let t0 = Instant::now();
    let mut last = e0;
    for _ in 0..STEPS {
        thread::sleep(STEP);
        match energy_mj() {
            Some(e) if e >= last => last = e,
            _ => return false,
        }
    }
    let dt = t0.elapsed().as_secs_f64();
    let Some(p1) = power_w() else { return false };
    let joules = (last - e0) as f64 / 1000.0;
    joules >= 0.5 * p0.min(p1) * dt && joules <= 2.0 * p0.max(p1) * dt
}

/// Which RAPL domain an energy-meter channel / counter instance measures.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Domain {
    Package,
    Cores,
    Other,
}

/// Classify a channel name such as `RAPL_Package0_PKG` or `RAPL_Package1_PP0`.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn domain(name: &str) -> Domain {
    let n = name.trim_end_matches('\0').trim().to_ascii_uppercase();
    if n.ends_with("_PKG") {
        Domain::Package
    } else if n.ends_with("_PP0") {
        Domain::Cores
    } else {
        Domain::Other
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Opening the CPU counter costs real time (device enumeration, or loading the
/// performance-counter providers for PDH), so opened counters are kept and
/// reused by later meters. A failed probe is remembered as well.
struct CpuPool {
    unavailable: bool,
    idle: Vec<Box<dyn CpuCounter>>,
}

static CPU_POOL: Mutex<CpuPool> = Mutex::new(CpuPool { unavailable: false, idle: Vec::new() });

fn take_cpu_counter() -> Option<Box<dyn CpuCounter>> {
    {
        let mut pool = lock(&CPU_POOL);
        if pool.unavailable {
            return None;
        }
        if let Some(c) = pool.idle.pop() {
            return Some(c);
        }
    }
    // Probe outside the lock: it can take a while.
    let c = imp::cpu_counter();
    if c.is_none() {
        lock(&CPU_POOL).unavailable = true;
    }
    c
}

fn return_cpu_counter(c: Box<dyn CpuCounter>) {
    let mut pool = lock(&CPU_POOL);
    if pool.idle.len() < 8 {
        pool.idle.push(c);
    }
}

/// Background GPU power integrator. The thread blocks on a condition variable
/// with a timeout, so it costs nothing between samples and returns as soon as
/// `finish` is called.
struct Sampler {
    stop: Arc<(Mutex<bool>, Condvar)>,
    thread: Option<JoinHandle<f64>>,
}

impl Sampler {
    fn start(gpu: &'static dyn GpuCounter, period: Duration) -> Option<Sampler> {
        let p0 = gpu.power_w()?;
        let t0 = Instant::now();
        let stop = Arc::new((Mutex::new(false), Condvar::new()));
        let stop2 = Arc::clone(&stop);
        let thread = thread::Builder::new()
            .name("pn-sys-gpu-power".into())
            .spawn(move || sample_loop(gpu, &stop2, period, t0, p0))
            .ok()?;
        Some(Sampler { stop, thread: Some(thread) })
    }

    /// Stop the thread and return the integrated energy in joules.
    fn finish(&mut self) -> Option<f64> {
        let thread = self.thread.take()?;
        *lock(&self.stop.0) = true;
        self.stop.1.notify_all();
        thread.join().ok()
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

/// Trapezoidal integration of the sampled power. A failed sample holds the
/// previous value.
fn sample_loop(
    gpu: &'static dyn GpuCounter,
    stop: &(Mutex<bool>, Condvar),
    period: Duration,
    mut t_prev: Instant,
    mut p_prev: f64,
) -> f64 {
    let mut joules = 0.0;
    loop {
        let stopping = {
            let guard = lock(&stop.0);
            let (guard, _) = stop
                .1
                .wait_timeout_while(guard, period, |stopped| !*stopped)
                .unwrap_or_else(PoisonError::into_inner);
            *guard
        };
        let now = Instant::now();
        let p = gpu.power_w().unwrap_or(p_prev);
        joules += 0.5 * (p_prev + p) * now.duration_since(t_prev).as_secs_f64();
        t_prev = now;
        p_prev = p;
        if stopping {
            return joules;
        }
    }
}

enum Gpu {
    None,
    Counter { gpu: &'static dyn GpuCounter, start_mj: u64 },
    Sampled(Sampler),
}

/// Measures the energy used between [`EnergyMeter::start`] and
/// [`EnergyMeter::stop`]. Dropping a meter without stopping it is fine.
pub struct EnergyMeter {
    started: Instant,
    cpu_time_start: f64,
    cpu: Option<(Box<dyn CpuCounter>, CpuSample)>,
    /// True if the CPU counter came from (and goes back to) `CPU_POOL`.
    cpu_pooled: bool,
    gpu: Gpu,
}

impl EnergyMeter {
    /// Snapshot the counters. If GPU energy has to be sampled, this starts a
    /// background thread that reads the GPU power about once per second
    /// (asleep in between, woken at once by `stop`).
    ///
    /// The first call in a process is slower than later ones: it opens the
    /// CPU energy meter and loads NVML, and if the GPU has an energy counter
    /// it checks that counter against the power reading for about 0.3 s.
    /// None of that is billed to the measured interval.
    pub fn start() -> EnergyMeter {
        let mut meter = Self::start_with(take_cpu_counter(), imp::gpu_counter(), false, SAMPLE_PERIOD);
        meter.cpu_pooled = true;
        meter
    }

    /// Start a meter on explicit counters (the tests use it to force a path
    /// or to inject synthetic counters). Such counters are never pooled.
    pub(crate) fn start_with(
        cpu: Option<Box<dyn CpuCounter>>,
        gpu: Option<&'static dyn GpuCounter>,
        force_sampling: bool,
        period: Duration,
    ) -> EnergyMeter {
        let gpu = match gpu {
            None => Gpu::None,
            Some(g) => match g.energy_mj().filter(|_| !force_sampling) {
                Some(start_mj) => Gpu::Counter { gpu: g, start_mj },
                None => Sampler::start(g, period).map_or(Gpu::None, Gpu::Sampled),
            },
        };
        // The CPU snapshots come last so that the set-up above is not billed
        // to the measured interval.
        let cpu = cpu.and_then(|mut c| c.read().map(|s| (c, s)));
        EnergyMeter {
            started: Instant::now(),
            cpu_time_start: imp::process_stats().cpu_time_s,
            cpu,
            cpu_pooled: false,
            gpu,
        }
    }

    pub fn stop(self) -> EnergyReading {
        let cpu_time_s = (imp::process_stats().cpu_time_s - self.cpu_time_start).max(0.0);
        let duration_s = self.started.elapsed().as_secs_f64();
        let plausible = |joules: f64| joules >= 0.0 && joules <= MAX_PLAUSIBLE_WATTS * duration_s.max(1.0);

        let mut cpu_package_j = None;
        let mut cpu_cores_j = None;
        let mut cpu_method = "none";
        if let Some((mut counter, start)) = self.cpu {
            if let Some(end) = counter.read() {
                let pkg = end.pkg_pwh.wrapping_sub(start.pkg_pwh) as f64 * JOULES_PER_PWH;
                if plausible(pkg) {
                    cpu_package_j = Some(pkg);
                    cpu_method = counter.method();
                    cpu_cores_j = match (start.pp0_pwh, end.pp0_pwh) {
                        (Some(a), Some(b)) => Some(b.wrapping_sub(a) as f64 * JOULES_PER_PWH).filter(|&j| plausible(j)),
                        _ => None,
                    };
                }
                if self.cpu_pooled {
                    return_cpu_counter(counter);
                }
            }
        }

        let (gpu_j, gpu_method) = match self.gpu {
            Gpu::None => (None, "none"),
            Gpu::Counter { gpu, start_mj } => match gpu.energy_mj() {
                Some(end_mj) if end_mj >= start_mj => {
                    let j = (end_mj - start_mj) as f64 / 1000.0;
                    if plausible(j) {
                        (Some(j), "nvml-energy")
                    } else {
                        (None, "none")
                    }
                }
                _ => (None, "none"),
            },
            Gpu::Sampled(mut sampler) => match sampler.finish() {
                Some(j) if plausible(j) => (Some(j), "nvml-power-sampled"),
                _ => (None, "none"),
            },
        };

        let total_j = cpu_package_j.map(|p| p + gpu_j.unwrap_or(0.0));
        EnergyReading {
            duration_s,
            cpu_package_j,
            cpu_cores_j,
            gpu_j,
            total_j,
            cpu_time_s,
            source: if total_j.is_some() { EnergySource::Measured } else { EnergySource::CpuTimeProxy },
            cpu_method: cpu_method.to_string(),
            gpu_method: gpu_method.to_string(),
        }
    }
}

/// Measure idle power for `seconds` (the caller ensures the machine is idle):
/// returns `(cpu_package_watts, gpu_watts)`. The calling thread sleeps for the
/// whole interval. A non-finite or non-positive duration yields `(None, None)`;
/// durations above one hour are clamped.
pub fn idle_power(seconds: f64) -> (Option<f64>, Option<f64>) {
    if !seconds.is_finite() || seconds <= 0.0 {
        return (None, None);
    }
    let Ok(wait) = Duration::try_from_secs_f64(seconds.min(3600.0)) else {
        return (None, None);
    };
    let meter = EnergyMeter::start();
    thread::sleep(wait);
    let r = meter.stop();
    if r.duration_s <= 0.0 {
        return (None, None);
    }
    (r.cpu_package_j.map(|j| j / r.duration_s), r.gpu_j.map(|j| j / r.duration_s))
}
