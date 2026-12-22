//! Pieces shared by the Linux and macOS probes.

use std::mem::MaybeUninit;

/// User + system CPU time of this process, summed over all threads, and the
/// raw `ru_maxrss` (KiB on Linux, bytes on macOS).
pub(crate) fn rusage() -> Option<(f64, u64)> {
    let mut ru = MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: `ru` is a live, writable rusage; RUSAGE_SELF is a valid target.
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, ru.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: getrusage succeeded, so the structure is initialised.
    let ru = unsafe { ru.assume_init() };
    let s = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
    Some((s(ru.ru_utime) + s(ru.ru_stime), ru.ru_maxrss.max(0) as u64))
}
