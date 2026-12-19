//! CPU energy through the Energy Meter Interface (emi.h): device interface
//! `GUID_DEVICE_ENERGY_METER`, read with `IOCTL_EMI_GET_*`. Energy is
//! cumulative picowatt-hours, time is in 100 ns units.
//!
//! The ioctls are METHOD_BUFFERED, so the replies are parsed from plain byte
//! buffers with explicit offsets instead of casting to the C structs.

use std::ffi::c_void;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_Device_Interface_ListW, CM_Get_Device_Interface_List_SizeW,
    CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CR_SUCCESS,
};
use windows_sys::Win32::Foundation::{GetLastError, GENERIC_READ};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::Power::{
    EmiMeasurementUnitPicowattHours, EMI_VERSION_V1, EMI_VERSION_V2, GUID_DEVICE_ENERGY_METER,
    IOCTL_EMI_GET_MEASUREMENT, IOCTL_EMI_GET_METADATA, IOCTL_EMI_GET_METADATA_SIZE,
    IOCTL_EMI_GET_VERSION,
};
use windows_sys::Win32::System::IO::DeviceIoControl;

use crate::meter::{domain, CpuCounter, CpuSample, Domain};
use crate::win::{from_wide, OwnedHandle};

/// Size of one EMI_CHANNEL_MEASUREMENT_DATA { AbsoluteEnergy: u64, AbsoluteTime: u64 }.
const MEASUREMENT_SIZE: usize = 16;
/// Upper bound accepted for a metadata reply.
const MAX_METADATA: usize = 1 << 20;

/// One channel of an EMI device.
#[derive(Clone, Debug)]
pub(crate) struct Channel {
    /// Kept for diagnostics; only the derived `domain` drives the meter.
    #[cfg_attr(not(test), allow(dead_code))]
    pub name: String,
    pub domain: Domain,
    /// False if the channel does not count picowatt-hours.
    pub pwh: bool,
}

struct Device {
    handle: OwnedHandle,
    channels: Vec<Channel>,
    buf: Vec<u8>,
}

/// All energy-meter devices that expose a RAPL package channel.
pub(crate) struct Emi {
    devices: Vec<Device>,
}

fn u16_at(b: &[u8], off: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(off..off + 2)?.try_into().ok()?))
}

fn i32_at(b: &[u8], off: usize) -> Option<i32> {
    Some(i32::from_le_bytes(b.get(off..off + 4)?.try_into().ok()?))
}

fn u64_at(b: &[u8], off: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(off..off + 8)?.try_into().ok()?))
}

fn utf16_at(b: &[u8], off: usize, bytes: usize) -> Option<String> {
    let raw = b.get(off..off.checked_add(bytes)?)?;
    let w: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
    Some(from_wide(&w))
}

fn channel(name: String, unit: i32) -> Channel {
    Channel { domain: domain(&name), name, pwh: unit == EmiMeasurementUnitPicowattHours }
}

/// EMI_METADATA_V2: HardwareOEM[16], HardwareModel[16] (UTF-16), then
/// HardwareRevision u16 @64, ChannelCount u16 @66, and from @68 the channels:
/// { MeasurementUnit i32, ChannelNameSize u16 (bytes), ChannelName[] }, each
/// immediately followed by the next (EMI_CHANNEL_V2_NEXT_CHANNEL).
pub(crate) fn parse_metadata_v2(b: &[u8]) -> Option<Vec<Channel>> {
    let count = u16_at(b, 66)? as usize;
    let mut off = 68usize;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let unit = i32_at(b, off)?;
        let name_bytes = u16_at(b, off + 4)? as usize;
        out.push(channel(utf16_at(b, off + 6, name_bytes)?, unit));
        off += 6 + name_bytes;
    }
    Some(out)
}

/// EMI_METADATA_V1: MeasurementUnit i32 @0, HardwareOEM[16] @4,
/// HardwareModel[16] @36, HardwareRevision u16 @68,
/// MeteredHardwareNameSize u16 @70 (bytes), MeteredHardwareName[] @72.
pub(crate) fn parse_metadata_v1(b: &[u8]) -> Option<Vec<Channel>> {
    let unit = i32_at(b, 0)?;
    let name_bytes = u16_at(b, 70)? as usize;
    Some(vec![channel(utf16_at(b, 72, name_bytes)?, unit)])
}

/// Device interface paths of all present energy meters.
fn interface_paths() -> Vec<Vec<u16>> {
    let mut len = 0u32;
    // SAFETY: `len` is a live out-parameter; a null device id means "all devices".
    let rc = unsafe {
        CM_Get_Device_Interface_List_SizeW(
            &mut len,
            &GUID_DEVICE_ENERGY_METER,
            null(),
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        )
    };
    if rc != CR_SUCCESS || len < 2 {
        return Vec::new();
    }
    let mut buf = vec![0u16; len as usize];
    // SAFETY: `buf` holds `len` UTF-16 units, as the size query asked for.
    let rc = unsafe {
        CM_Get_Device_Interface_ListW(
            &GUID_DEVICE_ENERGY_METER,
            null(),
            buf.as_mut_ptr(),
            len,
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        )
    };
    if rc != CR_SUCCESS {
        return Vec::new();
    }
    // REG_MULTI_SZ: NUL-separated strings, terminated by an empty one.
    buf.split(|&c| c == 0)
        .filter(|s| !s.is_empty())
        .map(|s| s.iter().copied().chain(std::iter::once(0)).collect())
        .collect()
}

/// Open a device interface for reading; Err is the Win32 error code.
fn open_path(path: &[u16]) -> Result<OwnedHandle, u32> {
    if path.last() != Some(&0) {
        return Err(0);
    }
    // SAFETY: `path` is NUL-terminated (checked above) and outlives the call.
    let h = unsafe {
        CreateFileW(
            path.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            null_mut(),
        )
    };
    // SAFETY: reads the calling thread's last-error value; no preconditions.
    OwnedHandle::new(h).ok_or_else(|| unsafe { GetLastError() })
}

/// Run an output-only ioctl; returns the number of bytes written to `out`.
fn ioctl(h: &OwnedHandle, code: u32, out: &mut [u8]) -> Option<usize> {
    let mut returned = 0u32;
    // SAFETY: `out` is writable for `out.len()` bytes; the EMI ioctls take no
    // input buffer and are synchronous on a handle opened without OVERLAPPED.
    let ok = unsafe {
        DeviceIoControl(
            h.raw(),
            code,
            null(),
            0,
            out.as_mut_ptr().cast::<c_void>(),
            out.len() as u32,
            &mut returned,
            null_mut(),
        )
    };
    (ok != 0).then_some((returned as usize).min(out.len()))
}

/// Version, metadata size and metadata of one device; None if any step fails
/// or the device speaks an unknown EMI version.
fn read_channels(h: &OwnedHandle) -> Option<Vec<Channel>> {
    let mut v = [0u8; 2];
    if ioctl(h, IOCTL_EMI_GET_VERSION, &mut v)? != 2 {
        return None;
    }
    let version = u32::from(u16::from_le_bytes(v));
    let mut sz = [0u8; 4];
    if ioctl(h, IOCTL_EMI_GET_METADATA_SIZE, &mut sz)? != 4 {
        return None;
    }
    let size = u32::from_le_bytes(sz) as usize;
    if size == 0 || size > MAX_METADATA {
        return None;
    }
    let mut meta = vec![0u8; size];
    let n = ioctl(h, IOCTL_EMI_GET_METADATA, &mut meta)?;
    let parsed = match version {
        EMI_VERSION_V1 => parse_metadata_v1(&meta[..n]),
        EMI_VERSION_V2 => parse_metadata_v2(&meta[..n]),
        _ => None,
    };
    parsed.filter(|c| !c.is_empty())
}

/// Channels of one interface (None: unreadable metadata), or the Win32 error
/// from opening it.
#[cfg(test)]
pub(crate) type ProbeResult = Result<Option<Vec<Channel>>, u32>;

/// Diagnostic listing for the tests: every energy-meter interface with its
/// channels, or the Win32 error that prevented opening it.
#[cfg(test)]
pub(crate) fn probe() -> Vec<(String, ProbeResult)> {
    interface_paths()
        .iter()
        .map(|p| (from_wide(p), open_path(p).map(|h| read_channels(&h))))
        .collect()
}

impl Emi {
    /// Open every energy meter that has a package channel. None if no device
    /// can be opened (typically access denied) or none measures a package.
    pub(crate) fn open() -> Option<Emi> {
        let mut devices = Vec::new();
        for path in interface_paths() {
            let Ok(handle) = open_path(&path) else { continue };
            let Some(channels) = read_channels(&handle) else { continue };
            if channels.iter().any(|c| c.pwh && c.domain != Domain::Other) {
                let buf = vec![0u8; channels.len() * MEASUREMENT_SIZE];
                devices.push(Device { handle, channels, buf });
            }
        }
        let mut emi = Emi { devices };
        // Usable only if a first measurement actually works.
        emi.read()?;
        Some(emi)
    }
}

impl CpuCounter for Emi {
    fn method(&self) -> &'static str {
        "emi"
    }

    fn read(&mut self) -> Option<CpuSample> {
        let (mut pkg, mut pp0) = (0u64, 0u64);
        let (mut have_pkg, mut have_pp0) = (false, false);
        for d in &mut self.devices {
            let n = ioctl(&d.handle, IOCTL_EMI_GET_MEASUREMENT, &mut d.buf)?;
            if n < d.channels.len() * MEASUREMENT_SIZE {
                return None;
            }
            for (i, c) in d.channels.iter().enumerate() {
                if !c.pwh {
                    continue;
                }
                let energy = u64_at(&d.buf, i * MEASUREMENT_SIZE)?;
                match c.domain {
                    Domain::Package => {
                        pkg = pkg.wrapping_add(energy);
                        have_pkg = true;
                    }
                    Domain::Cores => {
                        pp0 = pp0.wrapping_add(energy);
                        have_pp0 = true;
                    }
                    Domain::Other => {}
                }
            }
        }
        have_pkg.then_some(CpuSample { pkg_pwh: pkg, pp0_pwh: have_pp0.then_some(pp0) })
    }
}
