//! Text formats and counter arithmetic of the Linux probe. Free of system
//! calls, so it is compiled and tested on every platform.

use std::path::PathBuf;

/// Value of a `Key:   1234 kB` line (as in /proc/meminfo and /proc/self/status), in bytes.
pub(crate) fn kb_field(text: &str, key: &str) -> Option<u64> {
    text.lines().find_map(|line| {
        let rest = line.strip_prefix(key)?.strip_prefix(':')?;
        let kb: u64 = rest.split_whitespace().next()?.parse().ok()?;
        kb.checked_mul(1024)
    })
}

/// First non-empty value of `key <sep> value`, without surrounding quotes.
pub(crate) fn key_value(text: &str, key: &str, sep: char) -> Option<String> {
    text.lines().find_map(|line| {
        let (k, v) = line.split_once(sep)?;
        let v = v.trim().trim_matches('"').trim();
        (k.trim() == key && !v.is_empty()).then(|| v.to_string())
    })
}

/// A kernel CPU list such as `0-5,8,10-11`. Malformed entries are skipped.
pub(crate) fn cpu_list(text: &str) -> Vec<usize> {
    let mut out = Vec::new();
    for item in text.trim().split(',') {
        let (a, b) = item.split_once('-').unwrap_or((item, item));
        if let (Ok(a), Ok(b)) = (a.trim().parse::<usize>(), b.trim().parse::<usize>()) {
            if a <= b && b < 65_536 {
                out.extend(a..=b);
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// One RAPL zone: turns a counter that wraps at `range` into a running total
/// of the microjoules used since the zone was first read.
pub(crate) struct RaplDomain {
    pub package: bool,
    pub path: PathBuf,
    range: u64,
    last: Option<u64>,
    total: u64,
}

impl RaplDomain {
    pub(crate) fn new(package: bool, path: PathBuf, range: u64) -> RaplDomain {
        RaplDomain { package, path, range, last: None, total: 0 }
    }

    pub(crate) fn advance(&mut self, uj: u64) -> u64 {
        if let Some(last) = self.last {
            self.total += if uj >= last { uj - last } else { (self.range + uj).saturating_sub(last) };
        }
        self.last = Some(uj);
        self.total
    }
}
