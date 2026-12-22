//! pn-sys: hardware detection and time / memory / energy measurement for the
//! PowderNest benchmark harness.
//!
//! Every probe degrades gracefully: nothing in this crate panics, and a value
//! that cannot be measured is reported as `None`, `0` or an empty list.
//! Nothing polls: the only background thread (GPU power sampling, used when
//! the GPU has no energy counter) sleeps between samples and wakes at once
//! when the meter is stopped.
//!
//! Platform support: Windows (`win`, `emi`, `pdh`, `nvml`, `dxgi`), Linux
//! (`linux`, `nvml`) and macOS (`macos`) have their own implementations;
//! anything else uses `stub`, which only relies on `std`.

use serde::{Deserialize, Serialize};

mod meter;

#[cfg(windows)]
mod dxgi;
#[cfg(windows)]
mod emi;
#[cfg(any(windows, target_os = "linux"))]
mod nvml;
#[cfg(windows)]
mod pdh;
#[cfg(windows)]
mod win;
#[cfg(windows)]
use win as imp;

#[cfg(unix)]
mod posix;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as imp;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as imp;

// Text parsers for the Linux probe and the stub; tested on every platform.
#[cfg(any(not(any(windows, target_os = "macos")), test))]
mod parse;

// The stub is also compiled into test builds so that it stays type-checked
// and tested.
#[cfg(any(not(any(windows, target_os = "linux", target_os = "macos")), test))]
mod stub;
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
use stub as imp;

#[cfg(test)]
mod tests;

pub use meter::{idle_power, EnergyMeter};

/// Processor description. `performance` and `efficiency` hold logical
/// processor indices and together partition `0..logical`. On a non-hybrid CPU
/// every logical processor is in `performance`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CpuInfo {
    pub name: String,
    pub logical: usize,
    pub physical: usize,
    pub performance: Vec<usize>,
    pub efficiency: Vec<usize>,
}

/// One hardware graphics adapter. `source` is `"nvml"` or `"dxgi"`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GpuInfo {
    pub name: String,
    pub vram_bytes: u64,
    pub source: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SystemInfo {
    pub os: String,
    pub cpu: CpuInfo,
    pub total_ram_bytes: u64,
    pub available_ram_bytes: u64,
    pub gpus: Vec<GpuInfo>,
}

/// Detect the hardware. GPU memory comes from NVML when it is available and
/// from DXGI (`DedicatedVideoMemory`, a 64-bit value) otherwise.
pub fn detect() -> SystemInfo {
    imp::detect()
}

/// Physical memory currently available to processes, in bytes (0 if unknown).
pub fn available_ram_bytes() -> u64 {
    imp::available_ram_bytes()
}

/// Default memory budget: half of the installed RAM.
pub fn default_memory_budget_bytes(info: &SystemInfo) -> u64 {
    info.total_ram_bytes / 2
}

/// Default worker count: the number of performance cores (at least 1). The
/// caller may override it after measuring.
///
/// `CpuInfo::performance` lists logical processors, so SMT siblings are folded
/// back into cores using the logical / physical counts.
pub fn default_threads(info: &SystemInfo) -> usize {
    let cpu = &info.cpu;
    let p_logical = cpu.performance.len();
    if p_logical == 0 {
        return cpu.physical.max(1);
    }
    let cores = if cpu.physical == 0 || cpu.logical <= cpu.physical {
        // No SMT (or unknown): one logical processor per core.
        p_logical
    } else if cpu.efficiency.is_empty() {
        cpu.physical
    } else if cpu.logical.is_multiple_of(cpu.physical) {
        // Uniform SMT on every core.
        p_logical / (cpu.logical / cpu.physical)
    } else {
        // SMT on the performance cores only: each efficiency entry is a core.
        match cpu.physical.checked_sub(cpu.efficiency.len()) {
            Some(n) if n >= 1 && n <= p_logical => n,
            _ => p_logical,
        }
    };
    cores.clamp(1, p_logical)
}

/// Whole-process resource usage. `cpu_time_s` is kernel + user time summed
/// over all threads (and therefore over all cores).
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct ProcessStats {
    pub cpu_time_s: f64,
    pub working_set_bytes: u64,
    pub peak_working_set_bytes: u64,
    pub private_bytes: u64,
}

/// Resource usage of the current process (all zero if it cannot be read).
pub fn process_stats() -> ProcessStats {
    imp::process_stats()
}

/// Pin the calling thread to the given logical processors (indices as in
/// [`CpuInfo`]). Returns false if it failed, including for an empty or
/// out-of-range list.
pub fn pin_current_thread(logical: &[usize]) -> bool {
    imp::pin_current_thread(logical)
}

/// Whether an [`EnergyReading`] holds measured energy or only the CPU-time
/// proxy. `Measured` means the CPU package energy was measured, i.e.
/// `total_j` is `Some`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EnergySource {
    Measured,
    CpuTimeProxy,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EnergyReading {
    pub duration_s: f64,
    /// RAPL package energy over the interval.
    pub cpu_package_j: Option<f64>,
    /// RAPL PP0 (cores) energy if available.
    pub cpu_cores_j: Option<f64>,
    /// Integrated NVML power, or the delta of NVML's total-energy counter.
    pub gpu_j: Option<f64>,
    /// Package + GPU when at least the package is measured.
    pub total_j: Option<f64>,
    /// Process CPU time over the interval (the proxy when nothing is measured).
    pub cpu_time_s: f64,
    pub source: EnergySource,
    /// "emi", "pdh" or "none".
    pub cpu_method: String,
    /// "nvml-energy", "nvml-power-sampled" or "none".
    pub gpu_method: String,
}
