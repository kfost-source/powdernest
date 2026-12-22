//! Linux implementation: `/proc`, `/sys`, `sched_setaffinity`, RAPL through
//! the powercap interface and NVML.
//!
//! CPU energy needs read access to `/sys/class/powercap/intel-rapl:*/energy_uj`
//! (Intel and AMD both use that name). Since Linux 5.10 the kernel lets only
//! root read it; without access the meter reports the CPU-time proxy.

use std::collections::BTreeSet;
use std::ffi::{c_void, CString};
use std::path::{Path, PathBuf};

use crate::meter::{CpuCounter, CpuSample, GpuCounter};
use crate::parse::{cpu_list, key_value, kb_field, RaplDomain};
use crate::{posix, CpuInfo, GpuInfo, ProcessStats, SystemInfo};

fn read(path: impl AsRef<Path>) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// A shared library loaded at run time (closed on drop).
pub(crate) struct Library(usize);

impl Library {
    /// Load a library by soname through the system's normal search path.
    pub(crate) fn system(name: &str) -> Option<Library> {
        let c = CString::new(name).ok()?;
        // SAFETY: `c` is a NUL-terminated string that outlives the call.
        let h = unsafe { libc::dlopen(c.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        // `then`, not `then_some`: a `Library` holding a null handle must never
        // exist, because dropping it would close that handle.
        (!h.is_null()).then(|| Library(h as usize))
    }

    /// Look up an exported function.
    ///
    /// # Safety
    /// `T` must be a function-pointer type whose signature and calling
    /// convention match the export named `name` (which must end in NUL), and
    /// the returned pointer must not be called after `self` is dropped.
    pub(crate) unsafe fn symbol<T: Copy>(&self, name: &[u8]) -> Option<T> {
        if name.last() != Some(&0) || size_of::<T>() != size_of::<*mut c_void>() {
            return None;
        }
        let f = libc::dlsym(self.0 as *mut c_void, name.as_ptr().cast());
        if f.is_null() {
            return None;
        }
        Some(std::mem::transmute_copy::<_, T>(&f))
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: the handle came from dlopen and is owned here.
        unsafe { libc::dlclose(self.0 as *mut c_void) };
    }
}

/// Number of distinct physical cores among `cpus` (0 if unknown).
fn physical_cores(cpus: &[usize]) -> usize {
    let mut cores = BTreeSet::new();
    for c in cpus {
        let topo = PathBuf::from(format!("/sys/devices/system/cpu/cpu{c}/topology"));
        let id = |f: &str| read(topo.join(f)).and_then(|t| t.trim().parse::<i64>().ok());
        match (id("physical_package_id"), id("core_id")) {
            // On some ARM systems every core reports the same id; the sibling
            // list identifies a core reliably everywhere.
            (Some(_), Some(_)) => {
                let sib = read(topo.join("thread_siblings_list")).unwrap_or_else(|| c.to_string());
                cores.insert(sib.trim().to_string());
            }
            _ => return 0,
        }
    }
    cores.len()
}

/// Efficiency cores: listed by the kernel on Intel hybrid CPUs; on ARM, the
/// CPUs whose relative capacity is below the largest.
fn efficiency_cpus(cpus: &[usize]) -> Vec<usize> {
    if let Some(atom) = read("/sys/devices/cpu_atom/cpus") {
        let atom = cpu_list(&atom);
        return cpus.iter().copied().filter(|c| atom.contains(c)).collect();
    }
    let cap: Vec<Option<u32>> = cpus.iter().map(|c| read(format!("/sys/devices/system/cpu/cpu{c}/cpu_capacity")).and_then(|t| t.trim().parse().ok())).collect();
    if cap.iter().any(Option::is_none) {
        return Vec::new();
    }
    let max = cap.iter().flatten().max().copied().unwrap_or(0);
    cpus.iter().zip(&cap).filter(|(_, c)| c.unwrap_or(max) < max).map(|(i, _)| *i).collect()
}

fn cpu_name() -> String {
    let info = read("/proc/cpuinfo").unwrap_or_default();
    ["model name", "Model", "Hardware", "cpu model"].iter().find_map(|k| key_value(&info, k, ':')).unwrap_or_else(|| std::env::consts::ARCH.to_string())
}

fn cpu() -> CpuInfo {
    let name = cpu_name();
    let usable = std::thread::available_parallelism().map_or(1, |n| n.get());
    let online = cpu_list(&read("/sys/devices/system/cpu/online").unwrap_or_default());
    // Under a container CPU limit, a restricted affinity mask or with CPUs
    // taken offline, processor numbers say nothing useful: report only as
    // many processors as may be used, all alike. (Nothing is pinned then.)
    if online.len() != usable || online.iter().enumerate().any(|(i, c)| i != *c) {
        return CpuInfo { name, logical: usable, physical: usable, performance: (0..usable).collect(), efficiency: Vec::new() };
    }
    let mut efficiency = efficiency_cpus(&online);
    if efficiency.len() == online.len() {
        efficiency.clear();
    }
    let performance = online.iter().copied().filter(|c| !efficiency.contains(c)).collect();
    let physical = match physical_cores(&online) {
        0 => usable,
        n => n,
    };
    CpuInfo { name, logical: usable, physical, performance, efficiency }
}

pub(crate) fn detect() -> SystemInfo {
    let meminfo = read("/proc/meminfo").unwrap_or_default();
    let os = read("/etc/os-release").and_then(|t| key_value(&t, "PRETTY_NAME", '=')).unwrap_or_else(|| "Linux".into());
    let gpus = crate::nvml::get().map(|n| n.gpus()).unwrap_or_default();
    SystemInfo {
        os,
        cpu: cpu(),
        total_ram_bytes: kb_field(&meminfo, "MemTotal").unwrap_or(0),
        available_ram_bytes: kb_field(&meminfo, "MemAvailable").unwrap_or(0),
        gpus: gpus.into_iter().map(|(name, vram_bytes)| GpuInfo { name, vram_bytes, source: "nvml".into() }).collect(),
    }
}

pub(crate) fn available_ram_bytes() -> u64 {
    read("/proc/meminfo").and_then(|m| kb_field(&m, "MemAvailable")).unwrap_or(0)
}

pub(crate) fn process_stats() -> ProcessStats {
    let status = read("/proc/self/status").unwrap_or_default();
    let (cpu_time_s, max_kib) = posix::rusage().unwrap_or((0.0, 0));
    let working_set_bytes = kb_field(&status, "VmRSS").unwrap_or(0);
    ProcessStats {
        cpu_time_s,
        working_set_bytes,
        // The kernel batches RSS updates, so the peak can lag the current value.
        peak_working_set_bytes: kb_field(&status, "VmHWM").unwrap_or(max_kib * 1024).max(working_set_bytes),
        private_bytes: kb_field(&status, "RssAnon").unwrap_or(0),
    }
}

pub(crate) fn pin_current_thread(logical: &[usize]) -> bool {
    if logical.is_empty() || logical.iter().any(|c| *c >= libc::CPU_SETSIZE as usize) {
        return false;
    }
    // SAFETY: an all-zero cpu_set_t is a valid empty set; every index was
    // checked against CPU_SETSIZE; the pointer and size describe `set`.
    unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        for &c in logical {
            libc::CPU_SET(c, &mut set);
        }
        libc::sched_setaffinity(0, size_of::<libc::cpu_set_t>(), &set) == 0
    }
}

/// CPU package energy from the powercap interface.
struct Rapl {
    zones: Vec<RaplDomain>,
}

impl Rapl {
    fn open() -> Option<Rapl> {
        let mut zones = Vec::new();
        for e in std::fs::read_dir("/sys/class/powercap").ok()?.flatten() {
            let file = e.file_name().to_string_lossy().into_owned();
            // "intel-rapl:0" is a package, "intel-rapl:0:0" a domain inside it.
            // The parallel "intel-rapl-mmio:*" zones count the same energy again.
            if !file.starts_with("intel-rapl:") {
                continue;
            }
            let name = read(e.path().join("name")).unwrap_or_default();
            let package = match name.trim() {
                n if n.starts_with("package") => true,
                "core" => false,
                _ => continue,
            };
            let range = read(e.path().join("max_energy_range_uj")).and_then(|t| t.trim().parse().ok()).unwrap_or(0);
            zones.push(RaplDomain::new(package, e.path().join("energy_uj"), range));
        }
        let mut r = Rapl { zones };
        r.read().map(|_| r)
    }
}

impl CpuCounter for Rapl {
    fn method(&self) -> &'static str {
        "powercap"
    }

    fn read(&mut self) -> Option<CpuSample> {
        let (mut pkg, mut cores) = (None::<u64>, None::<u64>);
        for z in &mut self.zones {
            let uj: u64 = read(&z.path)?.trim().parse().ok()?;
            let slot = if z.package { &mut pkg } else { &mut cores };
            *slot = Some(slot.unwrap_or(0).wrapping_add(z.advance(uj)));
        }
        // 1 µJ = 1e6 / 3600 pWh; the running totals start at zero, so the
        // product stays far below 2^64.
        let pwh = |uj: u64| (uj as f64 * (1e6 / 3600.0)) as u64;
        Some(CpuSample { pkg_pwh: pwh(pkg?), pp0_pwh: cores.map(pwh) })
    }
}

pub(crate) fn cpu_counter() -> Option<Box<dyn CpuCounter>> {
    Rapl::open().map(|r| Box::new(r) as Box<dyn CpuCounter>)
}

pub(crate) fn gpu_counter() -> Option<&'static dyn GpuCounter> {
    crate::nvml::get().map(|n| n as &'static dyn GpuCounter)
}
