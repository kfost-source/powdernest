//! Fallback for platforms other than Windows. It uses `std` only: the core
//! count comes from `available_parallelism`, and where a Linux-style `/proc`
//! exists the memory and CPU-time figures are read from it. Everything else is
//! reported as unknown (zero / empty), and no energy counter is offered, so
//! `EnergyMeter` reports `CpuTimeProxy`.
//!
//! The module is also compiled into Windows test builds to keep it checked.

use crate::meter::{CpuCounter, GpuCounter};
use crate::{CpuInfo, ProcessStats, SystemInfo};

/// Clock ticks per second of `/proc/<pid>/stat` (USER_HZ, 100 on Linux).
const USER_HZ: f64 = 100.0;

fn read(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// Value of a `Key:   1234 kB` line (as in /proc/meminfo and /proc/self/status), in bytes.
pub(crate) fn kb_field(text: &str, key: &str) -> Option<u64> {
    text.lines().find_map(|line| {
        let rest = line.strip_prefix(key)?.strip_prefix(':')?;
        let kb: u64 = rest.split_whitespace().next()?.parse().ok()?;
        kb.checked_mul(1024)
    })
}

/// utime + stime of a `/proc/<pid>/stat` line, in seconds.
pub(crate) fn stat_cpu_seconds(stat: &str) -> Option<f64> {
    // The command name (field 2) may contain spaces; fields resume after the last ')'.
    let rest = &stat[stat.rfind(')')? + 1..];
    let mut fields = rest.split_whitespace();
    // `rest` starts at field 3 (state); utime and stime are fields 14 and 15.
    let utime: u64 = fields.nth(11)?.parse().ok()?;
    let stime: u64 = fields.next()?.parse().ok()?;
    Some((utime + stime) as f64 / USER_HZ)
}

pub(crate) fn detect() -> SystemInfo {
    let logical = std::thread::available_parallelism().map_or(1, |n| n.get());
    let meminfo = read("/proc/meminfo").unwrap_or_default();
    SystemInfo {
        os: std::env::consts::OS.to_string(),
        cpu: CpuInfo {
            name: String::new(),
            logical,
            physical: logical,
            performance: (0..logical).collect(),
            efficiency: Vec::new(),
        },
        total_ram_bytes: kb_field(&meminfo, "MemTotal").unwrap_or(0),
        available_ram_bytes: kb_field(&meminfo, "MemAvailable").unwrap_or(0),
        gpus: Vec::new(),
    }
}

pub(crate) fn available_ram_bytes() -> u64 {
    read("/proc/meminfo").and_then(|m| kb_field(&m, "MemAvailable")).unwrap_or(0)
}

pub(crate) fn process_stats() -> ProcessStats {
    let status = read("/proc/self/status").unwrap_or_default();
    ProcessStats {
        cpu_time_s: read("/proc/self/stat").and_then(|s| stat_cpu_seconds(&s)).unwrap_or(0.0),
        working_set_bytes: kb_field(&status, "VmRSS").unwrap_or(0),
        peak_working_set_bytes: kb_field(&status, "VmHWM").unwrap_or(0),
        private_bytes: kb_field(&status, "RssAnon").unwrap_or(0),
    }
}

/// Thread pinning is not implemented off Windows.
pub(crate) fn pin_current_thread(_logical: &[usize]) -> bool {
    false
}

pub(crate) fn cpu_counter() -> Option<Box<dyn CpuCounter>> {
    None
}

pub(crate) fn gpu_counter() -> Option<&'static dyn GpuCounter> {
    None
}
