//! Windows implementation: CPU topology, memory, process statistics, thread
//! pinning, plus the small FFI helpers shared by the other Windows modules.
//!
//! All `unsafe` here is FFI; each block is a single call (or a single buffer
//! walk) with its invariant stated next to it.

use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{CloseHandle, FreeLibrary, FILETIME, HANDLE, HMODULE};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows_sys::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows_sys::Win32::System::Registry::{
    RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
};
use windows_sys::Win32::System::SystemInformation::{
    CpuSetInformation, GetSystemCpuSetInformation, GlobalMemoryStatusEx, MEMORYSTATUSEX,
    SYSTEM_CPU_SET_INFORMATION,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThread, GetProcessTimes, SetThreadAffinityMask,
    SetThreadSelectedCpuSets,
};

use crate::meter::{CpuCounter, GpuCounter};
use crate::{CpuInfo, GpuInfo, ProcessStats, SystemInfo};

// ---------------------------------------------------------------- helpers ---

/// NUL-terminated UTF-16 copy of `s`.
pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// UTF-16 up to the first NUL, lossily decoded.
pub(crate) fn from_wide(w: &[u16]) -> String {
    let end = w.iter().position(|&c| c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..end]).trim().to_string()
}

/// An owned kernel handle, stored as an integer so that owners stay `Send`.
pub(crate) struct OwnedHandle(isize);

impl OwnedHandle {
    /// Takes ownership of `h`; None for a null or invalid handle.
    pub(crate) fn new(h: HANDLE) -> Option<OwnedHandle> {
        let v = h as isize;
        (v != 0 && v != -1).then_some(OwnedHandle(v))
    }
    pub(crate) fn raw(&self) -> HANDLE {
        self.0 as HANDLE
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: the handle is valid and owned by this value alone.
        unsafe { CloseHandle(self.raw()) };
    }
}

/// A DLL loaded at run time (freed on drop).
pub(crate) struct Library(isize);

impl Library {
    /// Load a DLL by bare name from System32 only (no search-path planting).
    pub(crate) fn system(name: &str) -> Option<Library> {
        let w = wide(name);
        // SAFETY: `w` is a NUL-terminated UTF-16 string that outlives the call.
        let h = unsafe { LoadLibraryExW(w.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        // `then`, not `then_some`: a `Library` holding a null handle must never
        // exist, because dropping it would close that handle.
        (!h.is_null()).then(|| Library(h as isize))
    }

    /// Load a DLL from an absolute path.
    pub(crate) fn absolute(path: &std::path::Path) -> Option<Library> {
        if !path.is_absolute() || !path.is_file() {
            return None;
        }
        let w = wide(&path.to_string_lossy());
        // SAFETY: as above; flags 0 with an absolute path loads exactly that file.
        let h = unsafe { LoadLibraryExW(w.as_ptr(), null_mut(), 0) };
        (!h.is_null()).then(|| Library(h as isize))
    }

    fn raw(&self) -> HMODULE {
        self.0 as HMODULE
    }

    /// Look up an exported function.
    ///
    /// # Safety
    /// `T` must be a function-pointer type whose signature and calling
    /// convention match the export named `name` (which must end in NUL), and
    /// the returned pointer must not be called after `self` is dropped.
    pub(crate) unsafe fn symbol<T: Copy>(&self, name: &[u8]) -> Option<T> {
        if name.last() != Some(&0) || size_of::<T>() != size_of::<usize>() {
            return None;
        }
        let f = GetProcAddress(self.raw(), name.as_ptr())?;
        Some(std::mem::transmute_copy::<_, T>(&f))
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: the module handle came from LoadLibraryExW and is owned here.
        unsafe { FreeLibrary(self.raw()) };
    }
}

fn reg_sz(key: &str, value: &str) -> Option<String> {
    let (k, v) = (wide(key), wide(value));
    let mut buf = [0u16; 256];
    let mut bytes = (buf.len() * 2) as u32;
    // SAFETY: all pointers reference live locals; `bytes` is the buffer size in bytes.
    let rc = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            k.as_ptr(),
            v.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast::<c_void>(),
            &mut bytes,
        )
    };
    if rc != 0 {
        return None;
    }
    let s = from_wide(&buf);
    (!s.is_empty()).then_some(s)
}

fn reg_dword(key: &str, value: &str) -> Option<u32> {
    let (k, v) = (wide(key), wide(value));
    let mut out = 0u32;
    let mut bytes = size_of::<u32>() as u32;
    // SAFETY: `out` is a 4-byte buffer and `bytes` says so.
    let rc = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            k.as_ptr(),
            v.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut out as *mut u32).cast::<c_void>(),
            &mut bytes,
        )
    };
    (rc == 0).then_some(out)
}

// --------------------------------------------------------------- topology ---

#[derive(Clone, Copy, Debug)]
struct CpuSet {
    id: u32,
    group: u16,
    lp: u8,
    core: u8,
    efficiency_class: u8,
}

/// All CPU sets of the system, sorted by (group, logical processor index).
/// The position in this list is the crate's logical processor index.
fn cpu_sets() -> &'static [CpuSet] {
    static SETS: OnceLock<Vec<CpuSet>> = OnceLock::new();
    SETS.get_or_init(query_cpu_sets)
}

fn query_cpu_sets() -> Vec<CpuSet> {
    let mut len = 0u32;
    // SAFETY: a null buffer of length 0 only asks for the required size.
    unsafe { GetSystemCpuSetInformation(null_mut(), 0, &mut len, GetCurrentProcess(), 0) };
    if len == 0 {
        return Vec::new();
    }
    // u64 backing store: the entries contain a u64 and want 8-byte alignment.
    let mut buf = vec![0u64; (len as usize).div_ceil(8)];
    let cap = (buf.len() * 8) as u32;
    // SAFETY: `buf` is writable for `cap` bytes.
    let ok = unsafe {
        GetSystemCpuSetInformation(buf.as_mut_ptr().cast(), cap, &mut len, GetCurrentProcess(), 0)
    };
    if ok == 0 {
        return Vec::new();
    }
    let bytes = (len as usize).min(buf.len() * 8);
    let entry = size_of::<SYSTEM_CPU_SET_INFORMATION>();
    let mut out = Vec::new();
    let mut off = 0usize;
    while off + entry <= bytes {
        // SAFETY: `off + entry <= bytes` keeps the read inside the buffer the
        // kernel just filled; read_unaligned makes no alignment assumption.
        let info = unsafe {
            buf.as_ptr().cast::<u8>().add(off).cast::<SYSTEM_CPU_SET_INFORMATION>().read_unaligned()
        };
        if info.Type == CpuSetInformation {
            // SAFETY: `Type == CpuSetInformation` selects the `CpuSet` union arm.
            let c = unsafe { info.Anonymous.CpuSet };
            out.push(CpuSet {
                id: c.Id,
                group: c.Group,
                lp: c.LogicalProcessorIndex,
                core: c.CoreIndex,
                efficiency_class: c.EfficiencyClass,
            });
        }
        if (info.Size as usize) < entry {
            break;
        }
        off += info.Size as usize;
    }
    out.sort_by_key(|c| (c.group, c.lp));
    out
}

fn cpu_info() -> CpuInfo {
    let name = reg_sz(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString")
        .unwrap_or_default();
    let sets = cpu_sets();
    if sets.is_empty() {
        let logical = std::thread::available_parallelism().map_or(1, |n| n.get());
        return CpuInfo {
            name,
            logical,
            physical: logical,
            performance: (0..logical).collect(),
            efficiency: Vec::new(),
        };
    }
    let mut cores: Vec<(u16, u8)> = sets.iter().map(|c| (c.group, c.core)).collect();
    cores.sort_unstable();
    cores.dedup();
    // The highest efficiency class is the performance tier; on a non-hybrid
    // CPU every processor has the same class and lands there.
    let top = sets.iter().map(|c| c.efficiency_class).max().unwrap_or(0);
    let (mut performance, mut efficiency) = (Vec::new(), Vec::new());
    for (i, c) in sets.iter().enumerate() {
        if c.efficiency_class == top {
            performance.push(i);
        } else {
            efficiency.push(i);
        }
    }
    CpuInfo { name, logical: sets.len(), physical: cores.len(), performance, efficiency }
}

fn os_name() -> String {
    const KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let build = reg_sz(KEY, "CurrentBuildNumber").unwrap_or_default();
    let mut product = reg_sz(KEY, "ProductName").unwrap_or_else(|| "Windows".to_string());
    // Windows 11 still says "Windows 10" in ProductName; the build number is
    // the documented way to tell them apart.
    if build.parse::<u32>().is_ok_and(|b| b >= 22000) {
        product = product.replacen("Windows 10", "Windows 11", 1);
    }
    let mut s = product;
    if let Some(display) = reg_sz(KEY, "DisplayVersion") {
        s.push(' ');
        s.push_str(&display);
    }
    if !build.is_empty() {
        let major = reg_dword(KEY, "CurrentMajorVersionNumber").unwrap_or(10);
        let minor = reg_dword(KEY, "CurrentMinorVersionNumber").unwrap_or(0);
        s.push_str(&format!(" ({major}.{minor}.{build}"));
        if let Some(ubr) = reg_dword(KEY, "UBR") {
            s.push_str(&format!(".{ubr}"));
        }
        s.push(')');
    }
    s
}

// ----------------------------------------------------------------- memory ---

fn memory_status() -> Option<MEMORYSTATUSEX> {
    // SAFETY: MEMORYSTATUSEX is plain integers; all-zero is a valid value.
    let mut m: MEMORYSTATUSEX = unsafe { zeroed() };
    m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    // SAFETY: `m` is a correctly sized, writable MEMORYSTATUSEX.
    (unsafe { GlobalMemoryStatusEx(&mut m) } != 0).then_some(m)
}

pub(crate) fn available_ram_bytes() -> u64 {
    memory_status().map_or(0, |m| m.ullAvailPhys)
}

// -------------------------------------------------------------------- GPU ---

/// PCI vendor id of NVIDIA, used to avoid listing an NVML GPU twice.
const VENDOR_NVIDIA: u32 = 0x10DE;

fn gpus() -> Vec<GpuInfo> {
    let mut out: Vec<GpuInfo> = crate::nvml::get()
        .map(|n| n.gpus())
        .unwrap_or_default()
        .into_iter()
        .map(|(name, vram_bytes)| GpuInfo { name, vram_bytes, source: "nvml".to_string() })
        .collect();
    let have_nvml = !out.is_empty();
    for a in crate::dxgi::adapters() {
        if have_nvml && a.vendor == VENDOR_NVIDIA {
            continue;
        }
        out.push(GpuInfo { name: a.name, vram_bytes: a.vram_bytes, source: "dxgi".to_string() });
    }
    out
}

pub(crate) fn detect() -> SystemInfo {
    let mem = memory_status();
    SystemInfo {
        os: os_name(),
        cpu: cpu_info(),
        total_ram_bytes: mem.map_or(0, |m| m.ullTotalPhys),
        available_ram_bytes: mem.map_or(0, |m| m.ullAvailPhys),
        gpus: gpus(),
    }
}

// ---------------------------------------------------------------- process ---

fn filetime_100ns(t: FILETIME) -> u64 {
    (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
}

pub(crate) fn process_stats() -> ProcessStats {
    let mut stats = ProcessStats::default();
    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: the pseudo-handle is always valid; the four out-pointers are live locals.
    let ok = unsafe {
        GetProcessTimes(GetCurrentProcess(), &mut created, &mut exited, &mut kernel, &mut user)
    };
    if ok != 0 {
        stats.cpu_time_s = (filetime_100ns(kernel) + filetime_100ns(user)) as f64 * 1e-7;
    }
    // SAFETY: PROCESS_MEMORY_COUNTERS_EX is plain integers; all-zero is valid.
    let mut pmc: PROCESS_MEMORY_COUNTERS_EX = unsafe { zeroed() };
    let cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    pmc.cb = cb;
    // SAFETY: the API accepts the EX layout when `cb` is its size (it is a
    // prefix-compatible extension of PROCESS_MEMORY_COUNTERS).
    let ok = unsafe {
        K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&mut pmc as *mut PROCESS_MEMORY_COUNTERS_EX).cast::<PROCESS_MEMORY_COUNTERS>(),
            cb,
        )
    };
    if ok != 0 {
        stats.working_set_bytes = pmc.WorkingSetSize as u64;
        stats.peak_working_set_bytes = pmc.PeakWorkingSetSize as u64;
        stats.private_bytes = pmc.PrivateUsage as u64;
    }
    stats
}

// ---------------------------------------------------------------- pinning ---

pub(crate) fn pin_current_thread(logical: &[usize]) -> bool {
    let sets = cpu_sets();
    if logical.is_empty() {
        return false;
    }
    if sets.is_empty() {
        // Topology unknown: a plain affinity mask still works for the first 64.
        let mut mask = 0usize;
        for &i in logical {
            if i >= usize::BITS as usize {
                return false;
            }
            mask |= 1 << i;
        }
        return set_affinity_mask(mask);
    }
    if logical.iter().any(|&i| i >= sets.len()) {
        return false;
    }
    let single_group = sets.iter().all(|c| c.group == sets[0].group);
    if single_group && sets.len() <= usize::BITS as usize {
        // One processor group: a hard affinity mask.
        let mask = logical.iter().fold(0usize, |m, &i| m | (1usize << sets[i].lp));
        if set_affinity_mask(mask) {
            return true;
        }
    }
    // Several processor groups (or the mask was refused): CPU sets can span groups.
    let ids: Vec<u32> = logical.iter().map(|&i| sets[i].id).collect();
    // SAFETY: `ids` is a live slice of `ids.len()` CPU-set ids; the thread
    // pseudo-handle is always valid.
    unsafe { SetThreadSelectedCpuSets(GetCurrentThread(), ids.as_ptr(), ids.len() as u32) != 0 }
}

fn set_affinity_mask(mask: usize) -> bool {
    // SAFETY: the pseudo-handle is always valid; the call returns the previous
    // mask, or 0 on failure.
    mask != 0 && unsafe { SetThreadAffinityMask(GetCurrentThread(), mask) } != 0
}

// ----------------------------------------------------------------- energy ---

/// EMI device ioctls first; the unelevated performance-counter view of the
/// same meters second.
pub(crate) fn cpu_counter() -> Option<Box<dyn CpuCounter>> {
    if let Some(emi) = crate::emi::Emi::open() {
        return Some(Box::new(emi));
    }
    crate::pdh::PdhEnergy::open().map(|p| Box::new(p) as Box<dyn CpuCounter>)
}

pub(crate) fn gpu_counter() -> Option<&'static dyn GpuCounter> {
    crate::nvml::get().map(|n| n as &'static dyn GpuCounter)
}
