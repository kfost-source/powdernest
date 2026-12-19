//! GPU enumeration through DXGI (`IDXGIFactory1::EnumAdapters1`), the fallback
//! when NVML is not available. `DedicatedVideoMemory` is a SIZE_T, so unlike
//! WMI's AdapterRAM it is not capped at 4 GB.
//!
//! windows-sys has no COM bindings, so the two interfaces are called through
//! their vtables directly; dxgi.dll is loaded at run time.

use std::ffi::c_void;
use std::mem::zeroed;
use std::ptr::null_mut;

use windows_sys::core::GUID;

use crate::win::{from_wide, Library};

/// IID of IDXGIFactory1.
const IID_IDXGI_FACTORY1: GUID = GUID::from_u128(0x770aae78_f26f_4dba_a829_253c83d1b387);
const DXGI_ADAPTER_FLAG_SOFTWARE: u32 = 2;

// Vtable slots (IUnknown 0-2, IDXGIObject 3-6, then the interface itself).
const SLOT_RELEASE: usize = 2;
/// IDXGIFactory 7-11, IDXGIFactory1::EnumAdapters1 = 12.
const SLOT_ENUM_ADAPTERS1: usize = 12;
/// IDXGIAdapter 7-9, IDXGIAdapter1::GetDesc1 = 10.
const SLOT_GET_DESC1: usize = 10;

type CreateFactory = unsafe extern "system" fn(*const GUID, *mut *mut c_void) -> i32;
type Release = unsafe extern "system" fn(*mut c_void) -> u32;
type EnumAdapters1 = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
type GetDesc1 = unsafe extern "system" fn(*mut c_void, *mut AdapterDesc1) -> i32;

/// DXGI_ADAPTER_DESC1.
#[repr(C)]
struct AdapterDesc1 {
    description: [u16; 128],
    vendor_id: u32,
    device_id: u32,
    sub_sys_id: u32,
    revision: u32,
    dedicated_video_memory: usize,
    dedicated_system_memory: usize,
    shared_system_memory: usize,
    adapter_luid: [u32; 2],
    flags: u32,
}

pub(crate) struct Adapter {
    pub name: String,
    pub vram_bytes: u64,
    pub vendor: u32,
}

/// Hardware adapters (software rasterizers are skipped). Empty on any failure.
pub(crate) fn adapters() -> Vec<Adapter> {
    let Some(lib) = Library::system("dxgi.dll") else { return Vec::new() };
    // SAFETY: CreateDXGIFactory1 has exactly this signature (dxgi.h); the
    // pointer is used only while `lib` is alive (it is dropped at the end).
    let Some(create) = (unsafe { lib.symbol::<CreateFactory>(b"CreateDXGIFactory1\0") }) else {
        return Vec::new();
    };
    let mut factory: *mut c_void = null_mut();
    // SAFETY: valid IID and out-pointer; on success `factory` is an owned
    // IDXGIFactory1 reference.
    if unsafe { create(&IID_IDXGI_FACTORY1, &mut factory) } < 0 || factory.is_null() {
        return Vec::new();
    }
    // SAFETY: `factory` is a live IDXGIFactory1 until released below.
    let out = unsafe { enumerate(factory) };
    // SAFETY: releases the reference obtained from CreateDXGIFactory1.
    unsafe { release(factory) };
    out
}

/// Read vtable slot `slot` of a COM object as a function pointer of type `T`.
///
/// # Safety
/// `obj` must be a live COM interface pointer whose vtable has more than
/// `slot` entries, and `T` must be the `extern "system"` signature of that slot.
unsafe fn vtable_slot<T: Copy>(obj: *mut c_void, slot: usize) -> T {
    let vtable = *(obj as *const *const *const c_void);
    std::mem::transmute_copy::<*const c_void, T>(&*vtable.add(slot))
}

/// # Safety
/// `obj` must be a live COM interface pointer holding a reference we own.
unsafe fn release(obj: *mut c_void) {
    let f: Release = vtable_slot(obj, SLOT_RELEASE);
    f(obj);
}

/// # Safety
/// `factory` must be a live IDXGIFactory1 pointer.
unsafe fn enumerate(factory: *mut c_void) -> Vec<Adapter> {
    let enum_adapters: EnumAdapters1 = vtable_slot(factory, SLOT_ENUM_ADAPTERS1);
    let mut out = Vec::new();
    for index in 0..64 {
        let mut adapter: *mut c_void = null_mut();
        // Fails with DXGI_ERROR_NOT_FOUND after the last adapter.
        if enum_adapters(factory, index, &mut adapter) < 0 || adapter.is_null() {
            break;
        }
        let get_desc: GetDesc1 = vtable_slot(adapter, SLOT_GET_DESC1);
        let mut desc: AdapterDesc1 = zeroed();
        if get_desc(adapter, &mut desc) >= 0 && desc.flags & DXGI_ADAPTER_FLAG_SOFTWARE == 0 {
            out.push(Adapter {
                name: from_wide(&desc.description),
                vram_bytes: desc.dedicated_video_memory as u64,
                vendor: desc.vendor_id,
            });
        }
        release(adapter);
    }
    out
}
