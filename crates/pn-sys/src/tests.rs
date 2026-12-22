//! Unit tests. Tests that hold for any machine run by default; the ones with
//! the exact expectations for the development workstation (Core Ultra 5 225F,
//! 16 GB, RTX 5060 8 GB, Windows 11) are `#[ignore]`d and run with `--ignored`.
//!
//! Several tests measure process CPU time or energy, which other tests running
//! in parallel would disturb, so every test takes the `serial()` lock.

use std::hint::black_box;
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::meter::{
    domain, energy_counter_tracks_power, CpuCounter, CpuSample, Domain, GpuCounter, JOULES_PER_PWH,
};
use crate::*;

#[cfg(windows)]
const GIB: f64 = (1u64 << 30) as f64;

fn serial() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Keep one core busy for `d` (test workload only; the library never spins).
fn burn(d: Duration) -> u64 {
    let end = Instant::now() + d;
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    while Instant::now() < end {
        for _ in 0..10_000 {
            x = black_box(x ^ (x << 13));
            x = black_box(x ^ (x >> 7));
            x = black_box(x ^ (x << 17));
        }
    }
    x
}

fn info(logical: usize, physical: usize, performance: Vec<usize>, efficiency: Vec<usize>) -> SystemInfo {
    SystemInfo {
        os: String::new(),
        cpu: CpuInfo { name: String::new(), logical, physical, performance, efficiency },
        total_ram_bytes: 16 << 30,
        available_ram_bytes: 8 << 30,
        gpus: Vec::new(),
    }
}

// ------------------------------------------------------------- detection ---

#[test]
fn detect_is_consistent() {
    let _g = serial();
    let s = detect();
    println!("{s:?}");
    assert!(s.cpu.logical >= 1);
    assert!(s.cpu.physical >= 1 && s.cpu.physical <= s.cpu.logical);
    assert!(!s.cpu.performance.is_empty());
    // performance + efficiency partition 0..logical.
    let mut all: Vec<usize> = s.cpu.performance.iter().chain(&s.cpu.efficiency).copied().collect();
    all.sort_unstable();
    assert_eq!(all, (0..s.cpu.logical).collect::<Vec<_>>());
    assert!(s.cpu.performance.windows(2).all(|w| w[0] < w[1]));
    assert!(s.cpu.efficiency.windows(2).all(|w| w[0] < w[1]));
    assert!(s.available_ram_bytes <= s.total_ram_bytes);
    for g in &s.gpus {
        assert!(g.source == "nvml" || g.source == "dxgi", "{g:?}");
    }
    let threads = default_threads(&s);
    assert!(threads >= 1 && threads <= s.cpu.performance.len());
    assert_eq!(default_memory_budget_bytes(&s), s.total_ram_bytes / 2);
    // Serde round trip.
    let json = serde_json::to_string(&s).expect("serialize");
    let back: SystemInfo = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back.cpu.performance, s.cpu.performance);
    assert_eq!(back.total_ram_bytes, s.total_ram_bytes);
}

#[cfg(windows)]
#[test]
fn detect_reports_windows_basics() {
    let _g = serial();
    let s = detect();
    assert!(s.os.starts_with("Windows"), "{}", s.os);
    assert!(!s.cpu.name.is_empty());
    assert!(s.total_ram_bytes > 0);
    let avail = available_ram_bytes();
    assert!(avail > 0 && avail <= s.total_ram_bytes);
}

#[cfg(windows)]
#[test]
#[ignore = "exact expectations for the development workstation"]
fn workstation_detect() {
    let _g = serial();
    let s = detect();
    println!("{s:#?}");
    assert!(s.os.starts_with("Windows 11"), "{}", s.os);
    assert!(s.cpu.name.contains("Ultra 5 225F"), "{}", s.cpu.name);
    assert_eq!(s.cpu.logical, 10);
    assert_eq!(s.cpu.physical, 10);
    assert_eq!(s.cpu.performance, vec![0, 5, 6, 7, 8, 9]);
    assert_eq!(s.cpu.efficiency, vec![1, 2, 3, 4]);
    assert_eq!(default_threads(&s), 6);
    let ram_gib = s.total_ram_bytes as f64 / GIB;
    assert!((15.0..=16.5).contains(&ram_gib), "RAM {ram_gib} GiB");
    assert_eq!(default_memory_budget_bytes(&s), s.total_ram_bytes / 2);
    let gpu = s.gpus.iter().find(|g| g.name.contains("RTX 5060")).expect("RTX 5060 listed");
    assert_eq!(gpu.source, "nvml");
    let vram_gib = gpu.vram_bytes as f64 / GIB;
    assert!((7.5..=8.5).contains(&vram_gib), "VRAM {vram_gib} GiB");
    assert_eq!(s.gpus.len(), 1, "the NVML GPU must not be listed a second time by DXGI");
}

/// The DXGI fallback must give the same answer as NVML on this machine.
#[cfg(windows)]
#[test]
#[ignore = "exact expectations for the development workstation"]
fn workstation_dxgi_fallback() {
    let _g = serial();
    let adapters = crate::dxgi::adapters();
    for a in &adapters {
        println!("dxgi: {} vendor {:#06x} vram {:.3} GiB", a.name, a.vendor, a.vram_bytes as f64 / GIB);
    }
    let a = adapters.iter().find(|a| a.name.contains("RTX 5060")).expect("RTX 5060 from DXGI");
    assert_eq!(a.vendor, 0x10DE);
    let vram_gib = a.vram_bytes as f64 / GIB;
    assert!((7.5..=8.5).contains(&vram_gib), "VRAM {vram_gib} GiB");
    assert!(adapters.iter().all(|a| !a.name.contains("Basic Render")), "software adapter listed");
}

#[test]
fn default_threads_counts_performance_cores() {
    let _g = serial();
    // Hybrid without SMT (this workstation).
    assert_eq!(default_threads(&info(10, 10, vec![0, 5, 6, 7, 8, 9], vec![1, 2, 3, 4])), 6);
    // Non-hybrid without SMT.
    assert_eq!(default_threads(&info(8, 8, (0..8).collect(), vec![])), 8);
    // Non-hybrid with SMT: 8 cores / 16 threads.
    assert_eq!(default_threads(&info(16, 8, (0..16).collect(), vec![])), 8);
    // Hybrid, SMT on the performance cores only: 8P (16 threads) + 16E.
    assert_eq!(default_threads(&info(32, 24, (0..16).collect(), (16..32).collect())), 8);
    // Hybrid, SMT everywhere: 4P + 8E cores, 24 threads.
    assert_eq!(default_threads(&info(24, 12, (0..8).collect(), (8..24).collect())), 4);
    // Degenerate inputs never give zero.
    assert_eq!(default_threads(&info(0, 0, vec![], vec![])), 1);
    assert_eq!(default_threads(&info(4, 0, (0..4).collect(), vec![])), 4);
    assert_eq!(default_memory_budget_bytes(&info(1, 1, vec![0], vec![])), 8 << 30);
}

/// A machine without the NVIDIA driver: a library that is not there is None,
/// and probing for it does not crash.
#[cfg(any(windows, target_os = "linux"))]
#[test]
fn a_missing_library_is_none() {
    assert!(crate::imp::Library::system("pn-sys-no-such-library").is_none());
}

// ---------------------------------------------------------- process stats ---

#[test]
fn process_stats_track_cpu_and_memory() {
    let _g = serial();
    let a = process_stats();
    black_box(burn(Duration::from_millis(200)));
    let b = process_stats();
    println!("{a:?}\n{b:?}");
    if cfg!(any(windows, target_os = "linux", target_os = "macos")) {
        let d = b.cpu_time_s - a.cpu_time_s;
        assert!((0.1..2.0).contains(&d), "cpu time grew by {d} s");
        assert!(b.working_set_bytes > 0);
        assert!(b.peak_working_set_bytes >= b.working_set_bytes);
        assert!(b.private_bytes > 0);
    } else {
        assert!(b.cpu_time_s >= a.cpu_time_s);
    }
}

#[test]
fn pinning() {
    let _g = serial();
    // On a scratch thread so the test harness thread keeps its affinity.
    let (first, bad, empty) = thread::spawn(|| {
        (pin_current_thread(&[0]), pin_current_thread(&[usize::MAX]), pin_current_thread(&[]))
    })
    .join()
    .expect("pin thread");
    // macOS has no thread affinity.
    assert_eq!(first, cfg!(any(windows, target_os = "linux")));
    assert!(!bad);
    assert!(!empty);
}

/// A pinned thread really runs where it was told to.
#[cfg(windows)]
#[test]
fn pinning_takes_effect() {
    use windows_sys::Win32::System::Threading::GetCurrentProcessorNumber;
    let _g = serial();
    let s = detect();
    let target = *s.cpu.performance.last().expect("a performance core");
    if s.cpu.logical > 64 {
        return; // processor numbers are group-relative beyond 64
    }
    let seen = thread::spawn(move || {
        assert!(pin_current_thread(&[target]));
        (0..50)
            .map(|_| {
                black_box(burn(Duration::from_millis(1)));
                // SAFETY: no arguments, no preconditions.
                unsafe { GetCurrentProcessorNumber() as usize }
            })
            .collect::<Vec<_>>()
    })
    .join()
    .expect("pinned thread");
    assert!(seen.iter().all(|&p| p == target), "ran on {seen:?}, wanted {target}");
}

// ----------------------------------------------------------------- energy ---

#[test]
fn domains_are_classified_by_suffix() {
    let _g = serial();
    assert_eq!(domain("RAPL_Package0_PKG"), Domain::Package);
    assert_eq!(domain("rapl_package1_pkg\0"), Domain::Package);
    assert_eq!(domain("RAPL_Package0_PP0"), Domain::Cores);
    assert_eq!(domain("RAPL_Package0_PP1"), Domain::Other);
    assert_eq!(domain("RAPL_Package0_DRAM"), Domain::Other);
    assert_eq!(domain(""), Domain::Other);
}

#[test]
fn meter_runs_everywhere() {
    let _g = serial();
    let m = EnergyMeter::start();
    thread::sleep(Duration::from_millis(300));
    let r = m.stop();
    println!("{r:?}");
    assert!((0.29..0.6).contains(&r.duration_s), "duration {}", r.duration_s);
    assert!(r.cpu_time_s >= 0.0);
    assert_eq!(r.total_j.is_some(), r.cpu_package_j.is_some());
    assert_eq!(r.source == EnergySource::Measured, r.cpu_package_j.is_some());
    assert_eq!(r.cpu_method == "none", r.cpu_package_j.is_none());
    assert_eq!(r.gpu_method == "none", r.gpu_j.is_none());
    assert!(["emi", "pdh", "none"].contains(&r.cpu_method.as_str()));
    assert!(["nvml-energy", "nvml-power-sampled", "none"].contains(&r.gpu_method.as_str()));
    if let (Some(t), Some(p)) = (r.total_j, r.cpu_package_j) {
        assert!((t - (p + r.gpu_j.unwrap_or(0.0))).abs() < 1e-9);
    }
    let json = serde_json::to_string(&r).expect("serialize");
    let back: EnergyReading = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back.source, r.source);
    // A meter may be started on one thread and stopped on another.
    fn assert_send<T: Send>() {}
    assert_send::<EnergyMeter>();
    // A meter that is dropped instead of stopped must clean up quietly.
    drop(EnergyMeter::start());
    // Nonsense durations are rejected without sleeping or panicking.
    assert_eq!(idle_power(0.0), (None, None));
    assert_eq!(idle_power(-1.0), (None, None));
    assert_eq!(idle_power(f64::NAN), (None, None));
}

struct FakeCpu {
    pkg: u64,
    pp0: u64,
}

impl CpuCounter for FakeCpu {
    fn method(&self) -> &'static str {
        "emi"
    }
    fn read(&mut self) -> Option<CpuSample> {
        let s = CpuSample { pkg_pwh: self.pkg, pp0_pwh: Some(self.pp0) };
        // 36 J and 18 J per read; the package counter wraps on the way.
        self.pkg = self.pkg.wrapping_add(10_000_000_000);
        self.pp0 = self.pp0.wrapping_add(5_000_000_000);
        Some(s)
    }
}

/// 100 W, no energy counter.
struct FakeGpu;

impl GpuCounter for FakeGpu {
    fn energy_mj(&self) -> Option<u64> {
        None
    }
    fn power_w(&self) -> Option<f64> {
        Some(100.0)
    }
}

static FAKE_GPU: FakeGpu = FakeGpu;

/// Arithmetic of the meter with synthetic counters: unit conversion, counter
/// wrap, power integration and a prompt stop of the sampling thread.
#[test]
fn meter_arithmetic_with_fake_counters() {
    let _g = serial();
    let cpu = FakeCpu { pkg: u64::MAX - 1_000, pp0: 7 };
    let m = EnergyMeter::start_with(Some(Box::new(cpu)), Some(&FAKE_GPU), false, Duration::from_secs(60));
    thread::sleep(Duration::from_millis(400));
    let t = Instant::now();
    let r = m.stop();
    let stop_took = t.elapsed();
    println!("{r:?} (stop took {stop_took:?})");
    assert!(stop_took < Duration::from_millis(250), "sampler did not wake promptly: {stop_took:?}");
    assert_eq!(r.source, EnergySource::Measured);
    assert_eq!(r.cpu_method, "emi");
    assert_eq!(r.gpu_method, "nvml-power-sampled");
    assert!((r.cpu_package_j.unwrap() - 36.0).abs() < 1e-6);
    assert!((r.cpu_cores_j.unwrap() - 18.0).abs() < 1e-6);
    assert!((1e10 * JOULES_PER_PWH - 36.0).abs() < 1e-9);
    let gpu = r.gpu_j.unwrap();
    assert!((gpu - 100.0 * r.duration_s).abs() < 2.0, "gpu {gpu} J over {} s", r.duration_s);
    assert!((r.total_j.unwrap() - (36.0 + gpu)).abs() < 1e-9);
    // The injected counter must not leak into the pool used by `start()`.
    let m = EnergyMeter::start();
    thread::sleep(Duration::from_millis(50));
    let real = m.stop();
    assert!(real.cpu_package_j.is_none_or(|j| (j - 36.0).abs() > 1e-6), "fake counter reused: {real:?}");
}

/// A GPU with a (trusted) energy counter: 2.5 J per query, so one start/stop
/// pair must report exactly 2.5 J.
struct FakeGpuCounter(AtomicU64);

impl GpuCounter for FakeGpuCounter {
    fn energy_mj(&self) -> Option<u64> {
        Some(self.0.fetch_add(2_500, Ordering::SeqCst))
    }
    fn power_w(&self) -> Option<f64> {
        None // would make sampling impossible; the counter path must not need it
    }
}

static FAKE_GPU_COUNTER: FakeGpuCounter = FakeGpuCounter(AtomicU64::new(1_000_000));

#[test]
fn meter_uses_a_gpu_energy_counter() {
    let _g = serial();
    let m = EnergyMeter::start_with(None, Some(&FAKE_GPU_COUNTER), false, Duration::from_secs(1));
    thread::sleep(Duration::from_millis(20));
    let r = m.stop();
    println!("{r:?}");
    assert_eq!(r.gpu_method, "nvml-energy");
    assert!((r.gpu_j.unwrap() - 2.5).abs() < 1e-9);
    // GPU energy alone does not make a total: the package is missing.
    assert!(r.total_j.is_none());
    assert_eq!(r.source, EnergySource::CpuTimeProxy);
    // Forcing sampling on a GPU without a power reading degrades to "none".
    let m = EnergyMeter::start_with(None, Some(&FAKE_GPU_COUNTER), true, Duration::from_secs(1));
    let r = m.stop();
    assert_eq!((r.gpu_method.as_str(), r.gpu_j), ("none", None));
}

/// The check that decides whether a GPU energy counter may be used.
#[test]
fn gpu_energy_counter_validation() {
    let _g = serial();
    let power = || Some(50.0);
    // A counter that integrates the same 50 W passes.
    let t0 = Instant::now();
    assert!(energy_counter_tracks_power(power, || Some((t0.elapsed().as_secs_f64() * 50_000.0) as u64)));
    // One that adds a second's worth of energy on every query (the behaviour
    // seen on the RTX 5060) fails ...
    let e = Cell::new(0u64);
    let overcounting = || {
        e.set(e.get() + 50_000);
        Some(e.get())
    };
    assert!(!energy_counter_tracks_power(power, overcounting));
    // ... and so do a stuck counter, one running backwards and missing readings.
    assert!(!energy_counter_tracks_power(power, || Some(123)));
    let e = Cell::new(1_000_000u64);
    assert!(!energy_counter_tracks_power(power, || {
        e.set(e.get() - 5_000);
        Some(e.get())
    }));
    assert!(!energy_counter_tracks_power(power, || None));
    assert!(!energy_counter_tracks_power(|| None, || Some(1)));
}

/// The sampling thread sleeps between samples: over 3 s it must not use
/// measurable CPU. Sampling is forced so that this path is exercised even
/// where the GPU has an energy counter (without a GPU there is no thread, and
/// the assertion still holds).
#[test]
fn sampling_thread_uses_no_cpu() {
    let _g = serial();
    let before = process_stats().cpu_time_s;
    let m = EnergyMeter::start_with(None, crate::imp::gpu_counter(), true, Duration::from_secs(1));
    thread::sleep(Duration::from_secs(3));
    let r = m.stop();
    let grew = process_stats().cpu_time_s - before;
    println!("{r:?}; process CPU time grew by {:.1} ms", grew * 1e3);
    assert!((2.99..3.5).contains(&r.duration_s), "duration {}", r.duration_s);
    assert!(r.cpu_time_s < 0.050, "meter interval used {} s of CPU", r.cpu_time_s);
    assert!(grew < 0.050, "process CPU time grew by {grew} s");
}

/// Same check for the public constructor (whatever method it selects).
#[test]
fn idle_meter_uses_no_cpu() {
    let _g = serial();
    let m = EnergyMeter::start();
    let before = process_stats().cpu_time_s;
    thread::sleep(Duration::from_secs(3));
    let grew = process_stats().cpu_time_s - before;
    let r = m.stop();
    println!("{r:?}; process CPU time grew by {:.1} ms", grew * 1e3);
    assert!(grew < 0.050, "process CPU time grew by {grew} s");
    assert!(r.cpu_time_s < 0.050, "meter interval used {} s of CPU", r.cpu_time_s);
}

#[cfg(windows)]
#[test]
#[ignore = "exact expectations for the development workstation"]
fn workstation_energy_busy_loop() {
    let _g = serial();
    let m = EnergyMeter::start();
    black_box(burn(Duration::from_secs(2)));
    let r = m.stop();
    println!("{r:#?}");
    assert_eq!(r.source, EnergySource::Measured);
    assert!((1.99..2.3).contains(&r.duration_s), "duration {}", r.duration_s);
    let pkg = r.cpu_package_j.expect("package energy");
    assert!((6.0..=600.0).contains(&pkg), "package {pkg} J");
    let cores = r.cpu_cores_j.expect("PP0 energy");
    assert!(cores > 0.0 && cores <= pkg, "cores {cores} J vs package {pkg} J");
    assert!((1.8..2.5).contains(&r.cpu_time_s), "cpu time {}", r.cpu_time_s);
    assert!(r.cpu_method == "emi" || r.cpu_method == "pdh");
    let gpu = r.gpu_j.expect("GPU energy");
    assert!((1.0..=700.0).contains(&gpu), "gpu {gpu} J");
    assert_eq!(r.gpu_method, "nvml-power-sampled");
    assert!((r.total_j.unwrap() - (pkg + gpu)).abs() < 1e-9);
}

/// Unit check against an independent source: the energy delta of whichever
/// CPU method is in use, divided by the time, must agree with the cooked PDH
/// `Power` counter (milliwatts) over the same interval.
#[cfg(windows)]
#[test]
#[ignore = "exact expectations for the development workstation"]
fn workstation_energy_matches_pdh_power() {
    let _g = serial();
    let power = crate::pdh::power::PdhPower::open().expect("PDH Power counter");
    let m = EnergyMeter::start();
    black_box(burn(Duration::from_millis(1000)));
    thread::sleep(Duration::from_millis(1000));
    let r = m.stop();
    let reference_w = power.package_watts().expect("PDH package power");
    let pkg_w = r.cpu_package_j.expect("package energy") / r.duration_s;
    println!("method {}: {pkg_w:.2} W; PDH Power counter: {reference_w:.2} W", r.cpu_method);
    assert!((3.0..=300.0).contains(&pkg_w), "implausible package power {pkg_w} W");
    let ratio = pkg_w / reference_w;
    assert!((0.5..=2.0).contains(&ratio), "{pkg_w} W vs PDH {reference_w} W");
}

/// Both CPU back ends, read side by side, must report the same energy.
#[cfg(windows)]
#[test]
#[ignore = "exact expectations for the development workstation"]
fn workstation_cpu_backends() {
    let _g = serial();
    for (path, result) in crate::emi::probe() {
        println!("EMI {path}: {result:?}");
        assert!(matches!(result, Ok(Some(_))), "EMI device not readable without elevation");
    }
    fn read(c: &mut Option<Box<dyn CpuCounter>>) -> Option<CpuSample> {
        c.as_mut()?.read()
    }
    let mut emi: Option<Box<dyn CpuCounter>> = crate::emi::Emi::open().map(|e| Box::new(e) as _);
    let mut pdh: Option<Box<dyn CpuCounter>> = crate::pdh::PdhEnergy::open().map(|p| Box::new(p) as _);
    println!("EMI usable: {}, PDH usable: {}", emi.is_some(), pdh.is_some());
    assert!(emi.is_some() || pdh.is_some(), "no CPU energy source");
    let t = Instant::now();
    let (e0, p0) = (read(&mut emi), read(&mut pdh));
    black_box(burn(Duration::from_secs(2)));
    let (e1, p1) = (read(&mut emi), read(&mut pdh));
    let dt = t.elapsed().as_secs_f64();
    let watts = |a: Option<CpuSample>, b: Option<CpuSample>| {
        Some(b?.pkg_pwh.wrapping_sub(a?.pkg_pwh) as f64 * JOULES_PER_PWH / dt)
    };
    let (we, wp) = (watts(e0, e1), watts(p0, p1));
    println!("package power over {dt:.2} s: EMI {we:?} W, PDH {wp:?} W");
    for w in [we, wp].into_iter().flatten() {
        assert!((3.0..=300.0).contains(&w), "implausible package power {w} W");
    }
    if let (Some(a), Some(b)) = (we, wp) {
        assert!((a / b - 1.0).abs() < 0.1, "EMI {a} W vs PDH {b} W");
    }
    // The meter on top of the PDH fallback.
    let m = EnergyMeter::start_with(pdh, None, false, Duration::from_secs(1));
    black_box(burn(Duration::from_millis(500)));
    let r = m.stop();
    println!("{r:?}");
    assert_eq!((r.cpu_method.as_str(), r.source), ("pdh", EnergySource::Measured));
    let w = r.cpu_package_j.expect("package energy") / r.duration_s;
    assert!((3.0..=300.0).contains(&w), "implausible package power {w} W");
    assert!(r.cpu_cores_j.is_some_and(|c| c > 0.0 && c <= r.cpu_package_j.unwrap()));
}

/// GPU energy on this machine. NVML's total-energy counter over-counts here
/// (see nvml.rs), so the consistency check must reject it and the meter must
/// integrate sampled power, which has to agree with the power reading itself.
#[cfg(windows)]
#[test]
#[ignore = "exact expectations for the development workstation"]
fn workstation_gpu_energy() {
    let _g = serial();
    let nvml = crate::nvml::get().expect("NVML");
    let gpu = crate::imp::gpu_counter().expect("NVML");
    let p0 = gpu.power_w().expect("GPU power");
    let raw0 = nvml.raw_energy_mj();
    println!("raw energy counter: {raw0:?} mJ, validated: {:?}, power: {p0} W", gpu.energy_mj());
    assert!(gpu.energy_mj().is_none(), "the over-counting energy counter passed validation");
    let m = EnergyMeter::start_with(None, Some(gpu), false, Duration::from_secs(1));
    thread::sleep(Duration::from_secs(4));
    let r = m.stop();
    let p1 = gpu.power_w().expect("GPU power");
    let watts = r.gpu_j.expect("GPU energy") / r.duration_s;
    println!("{}: {watts:.2} W over {:.2} s; power reading {p0} W before, {p1} W after", r.gpu_method, r.duration_s);
    if let (Some(a), Some(b)) = (raw0, nvml.raw_energy_mj()) {
        println!("raw energy counter over the same interval: {:.2} W", (b - a) as f64 / 1000.0 / r.duration_s);
    }
    assert_eq!(r.gpu_method, "nvml-power-sampled");
    assert!((1.0..=350.0).contains(&watts), "implausible GPU power {watts} W");
    assert!(watts >= 0.5 * p0.min(p1) && watts <= 2.0 * p0.max(p1), "{watts} W vs {p0} / {p1} W");
}

#[cfg(windows)]
#[test]
#[ignore = "exact expectations for the development workstation"]
fn workstation_idle_power() {
    let _g = serial();
    let (cpu, gpu) = idle_power(3.0);
    println!("idle power: cpu package {cpu:?} W, gpu {gpu:?} W");
    let cpu = cpu.expect("package power");
    assert!((1.0..=150.0).contains(&cpu), "package {cpu} W");
    let gpu = gpu.expect("gpu power");
    assert!((1.0..=350.0).contains(&gpu), "gpu {gpu} W");
}

// ------------------------------------------------------------------- stub ---

/// The non-Windows fallback, exercised here so it cannot rot.
#[test]
fn stub_fallback() {
    let _g = serial();
    let s = crate::stub::detect();
    assert!(s.cpu.logical >= 1);
    assert_eq!(s.cpu.performance, (0..s.cpu.logical).collect::<Vec<_>>());
    assert!(s.cpu.efficiency.is_empty());
    assert!(s.gpus.is_empty());
    assert_eq!(default_threads(&s), s.cpu.logical);
    let _ = crate::stub::available_ram_bytes();
    let p = crate::stub::process_stats();
    assert!(p.cpu_time_s >= 0.0);
    assert!(!crate::stub::pin_current_thread(&[0]));
    // With the stub's (absent) counters the meter reports the CPU-time proxy.
    let m = EnergyMeter::start_with(crate::stub::cpu_counter(), crate::stub::gpu_counter(), false, Duration::from_secs(1));
    black_box(burn(Duration::from_millis(50)));
    let r = m.stop();
    assert_eq!(r.source, EnergySource::CpuTimeProxy);
    assert_eq!((r.cpu_method.as_str(), r.gpu_method.as_str()), ("none", "none"));
    assert!(r.cpu_package_j.is_none() && r.gpu_j.is_none() && r.total_j.is_none());
    assert!(r.duration_s >= 0.05);
}

#[test]
fn stub_proc_parsers() {
    let _g = serial();
    let status = "Name:\tcat\nVmHWM:\t    2048 kB\nVmRSS:\t    1024 kB\nRssAnon:\t     512 kB\n";
    assert_eq!(crate::parse::kb_field(status, "VmRSS"), Some(1024 * 1024));
    assert_eq!(crate::parse::kb_field(status, "VmHWM"), Some(2048 * 1024));
    assert_eq!(crate::parse::kb_field(status, "RssAnon"), Some(512 * 1024));
    assert_eq!(crate::parse::kb_field(status, "Vm"), None);
    assert_eq!(crate::parse::kb_field("MemTotal:       16303428 kB\n", "MemTotal"), Some(16303428 * 1024));
    // pid (comm with spaces and parens) state ppid ... utime=250 stime=50 ...
    let stat = "1234 (my (odd) app) S 1 1234 1234 0 -1 4194304 100 0 0 0 250 50 0 0 20 0 4 0 100 1000 200";
    assert_eq!(crate::stub::stat_cpu_seconds(stat), Some(3.0));
    assert_eq!(crate::stub::stat_cpu_seconds("garbage"), None);
    assert_eq!(crate::stub::stat_cpu_seconds(""), None);
}

#[test]
fn linux_text_parsers() {
    use crate::parse::{cpu_list, key_value, RaplDomain};
    let _g = serial();
    assert_eq!(cpu_list("0-3,8,10-11\n"), vec![0, 1, 2, 3, 8, 10, 11]);
    assert_eq!(cpu_list("0\n"), vec![0]);
    assert!(cpu_list("").is_empty() && cpu_list("5-2,x,-").is_empty());
    let os = "NAME=\"Ubuntu\"\nPRETTY_NAME=\"Ubuntu 24.04.1 LTS\"\n";
    assert_eq!(key_value(os, "PRETTY_NAME", '=').as_deref(), Some("Ubuntu 24.04.1 LTS"));
    let cpu = "processor\t: 0\nmodel name\t: Some CPU @ 3.00GHz\n";
    assert_eq!(key_value(cpu, "model name", ':').as_deref(), Some("Some CPU @ 3.00GHz"));
    assert_eq!(key_value(cpu, "Model", ':'), None);
    // The counter wraps at 1000 uJ: 900 -> 100 is 200 uJ, not a huge value.
    let mut z = RaplDomain::new(true, "energy_uj".into(), 1000);
    assert!(z.package && z.path.ends_with("energy_uj"));
    assert_eq!([500, 900, 100, 100, 350].map(|v| z.advance(v)), [0, 400, 600, 600, 850]);
}

// -------------------------------------------------------------- EMI parse ---

#[cfg(windows)]
#[test]
fn emi_metadata_parsers() {
    let _g = serial();
    fn utf16(s: &str) -> Vec<u8> {
        s.encode_utf16().chain(std::iter::once(0)).flat_map(u16::to_le_bytes).collect()
    }
    // EMI_METADATA_V2 with two channels.
    let mut v2 = vec![0u8; 64];
    v2.extend_from_slice(&1u16.to_le_bytes()); // HardwareRevision
    v2.extend_from_slice(&2u16.to_le_bytes()); // ChannelCount
    for name in ["RAPL_Package0_PKG", "RAPL_Package0_PP0"] {
        let n = utf16(name);
        v2.extend_from_slice(&0i32.to_le_bytes());
        v2.extend_from_slice(&(n.len() as u16).to_le_bytes());
        v2.extend_from_slice(&n);
    }
    let ch = crate::emi::parse_metadata_v2(&v2).expect("v2 metadata");
    assert_eq!(ch.len(), 2);
    assert_eq!((ch[0].name.as_str(), ch[0].domain, ch[0].pwh), ("RAPL_Package0_PKG", Domain::Package, true));
    assert_eq!((ch[1].name.as_str(), ch[1].domain), ("RAPL_Package0_PP0", Domain::Cores));
    // Truncated replies are rejected, not read out of bounds.
    for cut in [0, 10, 67, 70, v2.len() - 1] {
        assert!(crate::emi::parse_metadata_v2(&v2[..cut]).is_none(), "cut at {cut}");
    }
    // EMI_METADATA_V1 with a non-pWh unit.
    let n = utf16("RAPL_Package0_PKG");
    let mut v1 = Vec::new();
    v1.extend_from_slice(&7i32.to_le_bytes());
    v1.extend_from_slice(&[0u8; 64]);
    v1.extend_from_slice(&1u16.to_le_bytes());
    v1.extend_from_slice(&(n.len() as u16).to_le_bytes());
    v1.extend_from_slice(&n);
    let ch = crate::emi::parse_metadata_v1(&v1).expect("v1 metadata");
    assert_eq!((ch.len(), ch[0].domain, ch[0].pwh), (1, Domain::Package, false));
    assert!(crate::emi::parse_metadata_v1(&v1[..40]).is_none());
}
