//! NVIDIA Management Library, loaded at run time so that the application has
//! no link-time dependency and works without an NVIDIA GPU.
//!
//! The library is loaded and initialised once per process and then kept: NVML
//! initialisation is slow, and the meter needs the device handles for as long
//! as the process runs. `nvmlShutdown` is therefore only called when
//! initialisation is abandoned half-way.
//!
//! `nvmlDeviceGetTotalEnergyConsumption` is not trusted blindly. On the
//! development workstation (RTX 5060) it over-counts: every query adds energy
//! for a look-back window of up to about a second, so polling it at 10 Hz on
//! an idle 10.6 W card reported about 80 W, and even two queries 10 s apart
//! were one step (about 10 J) too high. The counter is therefore used only if
//! it passes a one-time check against the power reading
//! (`meter::energy_counter_tracks_power`); otherwise the meter integrates
//! sampled power, which matched `nvidia-smi`.

use std::ffi::{c_char, c_void, CStr};
#[cfg(windows)]
use std::path::PathBuf;
use std::ptr::null_mut;
use std::sync::OnceLock;

use crate::meter::{energy_counter_tracks_power, GpuCounter};
use crate::imp::Library;

const NVML_SUCCESS: i32 = 0;
/// NVML_DEVICE_NAME_V2_BUFFER_SIZE.
const NAME_LEN: usize = 96;

type Device = *mut c_void;
type FnVoid = unsafe extern "C" fn() -> i32;
type FnCount = unsafe extern "C" fn(*mut u32) -> i32;
type FnHandle = unsafe extern "C" fn(u32, *mut Device) -> i32;
type FnName = unsafe extern "C" fn(Device, *mut c_char, u32) -> i32;
type FnMemory = unsafe extern "C" fn(Device, *mut Memory) -> i32;
type FnU32 = unsafe extern "C" fn(Device, *mut u32) -> i32;
type FnU64 = unsafe extern "C" fn(Device, *mut u64) -> i32;

/// nvmlMemory_t (bytes).
#[repr(C)]
#[derive(Default)]
struct Memory {
    total: u64,
    free: u64,
    used: u64,
}

pub(crate) struct Nvml {
    /// Keeps the library loaded for as long as the function pointers exist.
    _lib: Library,
    get_name: FnName,
    get_memory: FnMemory,
    get_power: FnU32,
    get_energy: Option<FnU64>,
    /// Result of the one-time energy-counter check (see the module docs).
    energy_ok: OnceLock<bool>,
    /// Opaque device handles, stored as integers so the struct is Send + Sync.
    /// NVML is thread-safe and the handles stay valid until nvmlShutdown,
    /// which is never called once this struct exists.
    devices: Vec<usize>,
}

/// The process-wide NVML instance, or None if there is no usable NVIDIA GPU.
pub(crate) fn get() -> Option<&'static Nvml> {
    static NVML: OnceLock<Option<Nvml>> = OnceLock::new();
    NVML.get_or_init(load).as_ref()
}

#[cfg(not(windows))]
fn load_library() -> Option<Library> {
    Library::system("libnvidia-ml.so.1")
}

#[cfg(windows)]
fn load_library() -> Option<Library> {
    if let Some(lib) = Library::system("nvml.dll") {
        return Some(lib);
    }
    // Older drivers install it next to nvidia-smi instead of in System32.
    let base = std::env::var_os("ProgramW6432").or_else(|| std::env::var_os("ProgramFiles"))?;
    let path = PathBuf::from(base).join("NVIDIA Corporation").join("NVSMI").join("nvml.dll");
    Library::absolute(&path)
}

fn load() -> Option<Nvml> {
    let lib = load_library()?;
    // SAFETY: each type below is the documented C signature of the named NVML
    // export (nvml.h); the pointers are only used while `lib` is alive, which
    // the returned struct guarantees by owning it.
    let (init, shutdown, count, handle, get_name, get_memory, get_power, get_energy) = unsafe {
        (
            lib.symbol::<FnVoid>(b"nvmlInit_v2\0")?,
            lib.symbol::<FnVoid>(b"nvmlShutdown\0")?,
            lib.symbol::<FnCount>(b"nvmlDeviceGetCount_v2\0")?,
            lib.symbol::<FnHandle>(b"nvmlDeviceGetHandleByIndex_v2\0")?,
            lib.symbol::<FnName>(b"nvmlDeviceGetName\0")?,
            lib.symbol::<FnMemory>(b"nvmlDeviceGetMemoryInfo\0")?,
            lib.symbol::<FnU32>(b"nvmlDeviceGetPowerUsage\0")?,
            lib.symbol::<FnU64>(b"nvmlDeviceGetTotalEnergyConsumption\0"),
        )
    };
    // SAFETY: nvmlInit_v2 takes no arguments and may be called at any time.
    if unsafe { init() } != NVML_SUCCESS {
        return None;
    }
    let devices = enumerate(count, handle);
    if devices.is_empty() {
        // SAFETY: balances the successful nvmlInit_v2 above; no handles are kept.
        unsafe { shutdown() };
        return None;
    }
    Some(Nvml { _lib: lib, get_name, get_memory, get_power, get_energy, energy_ok: OnceLock::new(), devices })
}

fn enumerate(count: FnCount, handle: FnHandle) -> Vec<usize> {
    let mut n = 0u32;
    // SAFETY: NVML is initialised; `n` is a live out-parameter.
    if unsafe { count(&mut n) } != NVML_SUCCESS {
        return Vec::new();
    }
    (0..n.min(64))
        .filter_map(|i| {
            let mut dev: Device = null_mut();
            // SAFETY: `i` is below the reported device count; `dev` is a live out-parameter.
            let rc = unsafe { handle(i, &mut dev) };
            (rc == NVML_SUCCESS && !dev.is_null()).then_some(dev as usize)
        })
        .collect()
}

impl Nvml {
    fn name(&self, dev: usize) -> String {
        let mut buf = [0 as c_char; NAME_LEN];
        // SAFETY: `dev` is a live NVML handle; `buf` is writable for NAME_LEN chars.
        let rc = unsafe { (self.get_name)(dev as Device, buf.as_mut_ptr(), NAME_LEN as u32) };
        if rc != NVML_SUCCESS {
            return String::new();
        }
        buf[NAME_LEN - 1] = 0;
        // SAFETY: the buffer is NUL-terminated (forced on the line above).
        unsafe { CStr::from_ptr(buf.as_ptr()) }.to_string_lossy().trim().to_string()
    }

    fn total_memory(&self, dev: usize) -> u64 {
        let mut m = Memory::default();
        // SAFETY: `dev` is a live NVML handle; `m` matches nvmlMemory_t.
        let rc = unsafe { (self.get_memory)(dev as Device, &mut m) };
        if rc == NVML_SUCCESS {
            m.total
        } else {
            0
        }
    }

    /// `(name, total VRAM in bytes)` for every GPU.
    pub(crate) fn gpus(&self) -> Vec<(String, u64)> {
        self.devices.iter().map(|&d| (self.name(d), self.total_memory(d))).collect()
    }
}

impl Nvml {
    /// Sum of `nvmlDeviceGetTotalEnergyConsumption` (mJ since driver load);
    /// None unless every GPU supports it. Unvalidated: see `energy_mj`.
    pub(crate) fn raw_energy_mj(&self) -> Option<u64> {
        let get = self.get_energy?;
        let mut total = 0u64;
        for &d in &self.devices {
            let mut mj = 0u64;
            // SAFETY: `d` is a live NVML handle; `mj` is a live out-parameter.
            if unsafe { get(d as Device, &mut mj) } != NVML_SUCCESS {
                return None;
            }
            total = total.checked_add(mj)?;
        }
        Some(total)
    }
}

impl GpuCounter for Nvml {
    /// The total-energy counter, offered only if it passed the one-time
    /// consistency check (the first call runs it and sleeps for about 0.3 s).
    fn energy_mj(&self) -> Option<u64> {
        let check = || energy_counter_tracks_power(|| self.power_w(), || self.raw_energy_mj());
        if *self.energy_ok.get_or_init(check) {
            self.raw_energy_mj()
        } else {
            None
        }
    }

    /// Sum of `nvmlDeviceGetPowerUsage` (milliwatts), in watts.
    fn power_w(&self) -> Option<f64> {
        let mut total_mw = 0u64;
        for &d in &self.devices {
            let mut mw = 0u32;
            // SAFETY: `d` is a live NVML handle; `mw` is a live out-parameter.
            if unsafe { (self.get_power)(d as Device, &mut mw) } != NVML_SUCCESS {
                return None;
            }
            total_mw += u64::from(mw);
        }
        Some(total_mw as f64 / 1000.0)
    }
}
