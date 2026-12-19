//! CPU energy through the "Energy Meter" performance counter set, which
//! exposes the EMI channels to unelevated processes. The raw `Energy` value
//! is cumulative picowatt-hours, exactly as in EMI.
//!
//! One wildcard counter (`\Energy Meter(*)\Energy`) is added with
//! `PdhAddEnglishCounterW`, so neither the instance names nor the localized
//! object name are hard-coded; instances are classified by their suffix.

use std::mem::size_of;
use std::ptr::{null, null_mut};

use windows_sys::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetRawCounterArrayW,
    PdhOpenQueryW, PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_HCOUNTER, PDH_HQUERY,
    PDH_MORE_DATA, PDH_RAW_COUNTER_ITEM_W,
};

use crate::meter::{domain, CpuCounter, CpuSample, Domain};
use crate::win::wide;

const ERROR_SUCCESS: u32 = 0;

/// A PDH query holding one (usually wildcard) counter. Handles are stored as
/// integers so the owner stays `Send`; PDH queries are not thread-affine.
pub(crate) struct Query {
    query: isize,
    counter: isize,
}

impl Query {
    pub(crate) fn open(english_path: &str) -> Option<Query> {
        let mut q: PDH_HQUERY = null_mut();
        // SAFETY: a null data source selects live data; `q` is a live out-parameter.
        if unsafe { PdhOpenQueryW(null(), 0, &mut q) } != ERROR_SUCCESS || q.is_null() {
            return None;
        }
        // From here on the query is owned (and closed on drop).
        let mut query = Query { query: q as isize, counter: 0 };
        let path = wide(english_path);
        let mut c: PDH_HCOUNTER = null_mut();
        // SAFETY: `q` is the open query; `path` is NUL-terminated and outlives the call.
        if unsafe { PdhAddEnglishCounterW(q, path.as_ptr(), 0, &mut c) } != ERROR_SUCCESS || c.is_null() {
            return None;
        }
        query.counter = c as isize;
        Some(query)
    }

    fn collect(&self) -> bool {
        // SAFETY: `self.query` is an open query handle.
        unsafe { PdhCollectQueryData(self.query as PDH_HQUERY) == ERROR_SUCCESS }
    }

    /// Collect once and return `(instance name, raw value)` for every instance
    /// with valid data.
    pub(crate) fn raw(&self) -> Option<Vec<(String, i64)>> {
        if !self.collect() {
            return None;
        }
        let counter = self.counter as PDH_HCOUNTER;
        for _ in 0..3 {
            let (mut bytes, mut count) = (0u32, 0u32);
            // SAFETY: a null buffer with size 0 only asks for the required size.
            let rc = unsafe { PdhGetRawCounterArrayW(counter, &mut bytes, &mut count, null_mut()) };
            if rc != PDH_MORE_DATA || bytes == 0 {
                return None;
            }
            // u64 backing store gives the pointer-bearing items their alignment.
            let mut buf = vec![0u64; (bytes as usize).div_ceil(8)];
            bytes = (buf.len() * 8) as u32;
            // SAFETY: `buf` is writable for `bytes` bytes and suitably aligned.
            let rc = unsafe {
                PdhGetRawCounterArrayW(counter, &mut bytes, &mut count, buf.as_mut_ptr().cast())
            };
            if rc == PDH_MORE_DATA {
                continue; // an instance appeared between the two calls
            }
            if rc != ERROR_SUCCESS {
                return None;
            }
            return Some(parse_raw_items(&buf, count as usize));
        }
        None
    }
}

impl Drop for Query {
    fn drop(&mut self) {
        // SAFETY: the query handle is open and owned; closing it also frees its counters.
        unsafe { PdhCloseQuery(self.query as PDH_HQUERY) };
    }
}

/// Decode the item array PDH wrote into `buf`: `count` items at the start,
/// followed by the instance-name strings the items point to.
fn parse_raw_items(buf: &[u64], count: usize) -> Vec<(String, i64)> {
    let item = size_of::<PDH_RAW_COUNTER_ITEM_W>();
    let total = buf.len() * 8;
    let mut out = Vec::new();
    for i in 0..count {
        if (i + 1) * item > total {
            break;
        }
        // SAFETY: item `i` lies inside `buf` (checked above); `buf` is 8-byte
        // aligned, which is the item's alignment.
        let it = unsafe { buf.as_ptr().cast::<PDH_RAW_COUNTER_ITEM_W>().add(i).read() };
        let status = it.RawValue.CStatus;
        if status != PDH_CSTATUS_VALID_DATA && status != PDH_CSTATUS_NEW_DATA {
            continue;
        }
        if let Some(name) = name_at(buf, it.szName as usize) {
            out.push((name, it.RawValue.FirstValue));
        }
    }
    out
}

/// Decode the NUL-terminated UTF-16 string at address `addr`, which must lie
/// inside `buf` (PDH stores the instance names behind the items). Reads go
/// through the slice, so a bogus address yields None instead of a wild read.
fn name_at(buf: &[u64], addr: usize) -> Option<String> {
    let off = addr.checked_sub(buf.as_ptr() as usize)?;
    if off % 2 != 0 || off >= buf.len() * 8 {
        return None;
    }
    let unit = |byte: usize| (buf[byte / 8] >> ((byte % 8) * 8)) as u16;
    let units: Vec<u16> = (off..buf.len() * 8)
        .step_by(2)
        .map(unit)
        .take_while(|&c| c != 0)
        .collect();
    Some(String::from_utf16_lossy(&units).trim().to_string())
}

/// Sum the raw energy of all package / cores instances.
fn sum_domains(items: &[(String, i64)]) -> Option<CpuSample> {
    let (mut pkg, mut pp0) = (0u64, 0u64);
    let (mut have_pkg, mut have_pp0) = (false, false);
    for (name, value) in items {
        match domain(name) {
            Domain::Package => {
                pkg = pkg.wrapping_add(*value as u64);
                have_pkg = true;
            }
            Domain::Cores => {
                pp0 = pp0.wrapping_add(*value as u64);
                have_pp0 = true;
            }
            Domain::Other => {}
        }
    }
    have_pkg.then_some(CpuSample { pkg_pwh: pkg, pp0_pwh: have_pp0.then_some(pp0) })
}

/// The `Energy` counter of every energy-meter instance.
pub(crate) struct PdhEnergy {
    query: Query,
}

impl PdhEnergy {
    pub(crate) fn open() -> Option<PdhEnergy> {
        let mut p = PdhEnergy { query: Query::open(r"\Energy Meter(*)\Energy")? };
        p.read()?;
        Some(p)
    }
}

impl CpuCounter for PdhEnergy {
    fn method(&self) -> &'static str {
        "pdh"
    }

    fn read(&mut self) -> Option<CpuSample> {
        sum_domains(&self.query.raw()?)
    }
}

/// Test-only view of the cooked `Power` counter (milliwatts), the independent
/// reference the energy readings are validated against.
#[cfg(test)]
pub(crate) mod power {
    use super::*;
    use windows_sys::Win32::System::Performance::{
        PdhGetFormattedCounterArrayW, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE,
    };

    pub(crate) struct PdhPower {
        query: Query,
    }

    impl PdhPower {
        /// Opens the counter and takes the first collection; the next
        /// `package_watts` call covers the time since then.
        pub(crate) fn open() -> Option<PdhPower> {
            let query = Query::open(r"\Energy Meter(*)\Power")?;
            query.collect().then_some(PdhPower { query })
        }

        /// Collect and return `(instance, milliwatts)` for every instance.
        pub(crate) fn milliwatts(&self) -> Option<Vec<(String, f64)>> {
            if !self.query.collect() {
                return None;
            }
            let counter = self.query.counter as PDH_HCOUNTER;
            let (mut bytes, mut count) = (0u32, 0u32);
            // SAFETY: size query with a null buffer.
            let rc = unsafe {
                PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, null_mut())
            };
            if rc != PDH_MORE_DATA || bytes == 0 {
                return None;
            }
            let mut buf = vec![0u64; (bytes as usize).div_ceil(8)];
            bytes = (buf.len() * 8) as u32;
            // SAFETY: `buf` is writable for `bytes` bytes and 8-byte aligned.
            let rc = unsafe {
                PdhGetFormattedCounterArrayW(
                    counter,
                    PDH_FMT_DOUBLE,
                    &mut bytes,
                    &mut count,
                    buf.as_mut_ptr().cast(),
                )
            };
            if rc != ERROR_SUCCESS {
                return None;
            }
            let item = size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            let mut out = Vec::new();
            for i in 0..count as usize {
                if (i + 1) * item > buf.len() * 8 {
                    break;
                }
                // SAFETY: item `i` lies inside the aligned buffer (checked above).
                let it = unsafe { buf.as_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>().add(i).read() };
                let status = it.FmtValue.CStatus;
                if status != PDH_CSTATUS_VALID_DATA && status != PDH_CSTATUS_NEW_DATA {
                    continue;
                }
                // SAFETY: PDH_FMT_DOUBLE was requested, so `doubleValue` is the live arm.
                let value = unsafe { it.FmtValue.Anonymous.doubleValue };
                if let Some(name) = name_at(&buf, it.szName as usize) {
                    out.push((name, value));
                }
            }
            Some(out)
        }

        /// Average package power in watts since the previous collection.
        pub(crate) fn package_watts(&self) -> Option<f64> {
            let items = self.milliwatts()?;
            let pkg: Vec<f64> = items
                .iter()
                .filter(|(n, _)| domain(n) == Domain::Package)
                .map(|(_, mw)| mw / 1000.0)
                .collect();
            (!pkg.is_empty()).then(|| pkg.iter().sum())
        }
    }
}
