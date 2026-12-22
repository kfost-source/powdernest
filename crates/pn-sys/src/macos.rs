//! macOS implementation: `sysctl`, Mach host and task statistics, `getrusage`.
//!
//! macOS offers neither CPU affinity nor a public whole-package energy
//! counter that works without administrator rights, so threads are not pinned
//! and the energy meter reports the CPU-time proxy.

// libc marks its Mach bindings deprecated in favour of the `mach2` crate;
// three calls do not justify another dependency.
#![allow(deprecated)]

use std::ffi::{c_void, CString};
use std::ptr::null_mut;

use crate::meter::{CpuCounter, GpuCounter};
use crate::{posix, CpuInfo, ProcessStats, SystemInfo};

fn sysctl_bytes(name: &str) -> Option<Vec<u8>> {
    let c = CString::new(name).ok()?;
    let mut len = 0usize;
    // SAFETY: a null buffer asks for the size only; `len` is live.
    if unsafe { libc::sysctlbyname(c.as_ptr(), null_mut(), &mut len, null_mut(), 0) } != 0 || len == 0 || len > 4096 {
        return None;
    }
    let mut buf = vec![0u8; len];
    // SAFETY: `buf` is writable for `len` bytes, which is what `len` says.
    if unsafe { libc::sysctlbyname(c.as_ptr(), buf.as_mut_ptr().cast::<c_void>(), &mut len, null_mut(), 0) } != 0 {
        return None;
    }
    buf.truncate(len);
    Some(buf)
}

fn sysctl_str(name: &str) -> Option<String> {
    let b = sysctl_bytes(name)?;
    let s = String::from_utf8_lossy(&b).trim_end_matches('\0').trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn sysctl_int(name: &str) -> Option<u64> {
    let b = sysctl_bytes(name)?;
    match b.len() {
        4 => Some(u32::from_ne_bytes(b.try_into().ok()?) as u64),
        8 => Some(u64::from_ne_bytes(b.try_into().ok()?)),
        _ => None,
    }
}

fn cpu() -> CpuInfo {
    let logical = sysctl_int("hw.logicalcpu").map_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()), |n| n as usize).max(1);
    let physical = sysctl_int("hw.physicalcpu").map_or(logical, |n| n as usize).clamp(1, logical);
    // Apple Silicon: performance level 0 is the fastest cluster. Which
    // processor numbers belong to it is not published and does not matter,
    // because threads cannot be pinned; only the counts are used.
    let fast = match sysctl_int("hw.nperflevels") {
        Some(n) if n > 1 => sysctl_int("hw.perflevel0.logicalcpu").map_or(logical, |n| n as usize).clamp(1, logical),
        _ => logical,
    };
    CpuInfo {
        name: sysctl_str("machdep.cpu.brand_string").unwrap_or_else(|| std::env::consts::ARCH.to_string()),
        logical,
        physical,
        performance: (0..fast).collect(),
        efficiency: (fast..logical).collect(),
    }
}

pub(crate) fn detect() -> SystemInfo {
    SystemInfo {
        os: format!("macOS {}", sysctl_str("kern.osproductversion").unwrap_or_default()).trim().to_string(),
        cpu: cpu(),
        total_ram_bytes: sysctl_int("hw.memsize").unwrap_or(0),
        available_ram_bytes: available_ram_bytes(),
        gpus: Vec::new(),
    }
}

/// Memory that can be handed out without swapping: free, speculative (already
/// part of the free count), inactive and purgeable pages.
pub(crate) fn available_ram_bytes() -> u64 {
    // SAFETY: plain integer structure, valid when zeroed.
    let mut vm: libc::vm_statistics64 = unsafe { std::mem::zeroed() };
    let mut count = (size_of::<libc::vm_statistics64>() / size_of::<libc::integer_t>()) as libc::mach_msg_type_number_t;
    // SAFETY: `vm` is writable for `count` integers.
    let rc = unsafe { libc::host_statistics64(libc::mach_host_self(), libc::HOST_VM_INFO64, (&mut vm as *mut libc::vm_statistics64).cast(), &mut count) };
    if rc != libc::KERN_SUCCESS {
        return 0;
    }
    // SAFETY: sysconf has no preconditions.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(0) as u64;
    let pages = vm.free_count as u64 + vm.inactive_count as u64 + vm.purgeable_count as u64;
    (pages * page).min(sysctl_int("hw.memsize").unwrap_or(u64::MAX))
}

pub(crate) fn process_stats() -> ProcessStats {
    let (cpu_time_s, max_rss) = posix::rusage().unwrap_or((0.0, 0));
    // SAFETY: plain integer structure, valid when zeroed.
    let mut info: libc::mach_task_basic_info = unsafe { std::mem::zeroed() };
    let mut count = (size_of::<libc::mach_task_basic_info>() / size_of::<libc::natural_t>()) as libc::mach_msg_type_number_t;
    // SAFETY: `info` is writable for `count` integers and matches the flavour.
    let rc = unsafe { libc::task_info(libc::mach_task_self(), libc::MACH_TASK_BASIC_INFO, (&mut info as *mut libc::mach_task_basic_info).cast(), &mut count) };
    let resident = if rc == libc::KERN_SUCCESS { info.resident_size } else { 0 };
    ProcessStats { cpu_time_s, working_set_bytes: resident, peak_working_set_bytes: max_rss.max(resident), private_bytes: resident }
}

/// macOS has no thread affinity; the scheduler places threads by itself.
pub(crate) fn pin_current_thread(_logical: &[usize]) -> bool {
    false
}

pub(crate) fn cpu_counter() -> Option<Box<dyn CpuCounter>> {
    None
}

pub(crate) fn gpu_counter() -> Option<&'static dyn GpuCounter> {
    None
}
