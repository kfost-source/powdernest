//! Settings and logs live in the user's profile, never in the install
//! directory: `%LOCALAPPDATA%\PowderNest` on Windows,
//! `~/Library/Application Support/PowderNest` on macOS and
//! `$XDG_DATA_HOME/PowderNest` (default `~/.local/share/PowderNest`) on Linux.

use pn_model::Params;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::PathBuf;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Settings {
    pub params: Option<Params>,
    pub last_dir: Option<String>,
    pub units: Option<String>,
}

pub fn data_dir() -> PathBuf {
    // Relative paths are ignored, as the XDG specification requires.
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
    let base = if cfg!(windows) {
        var("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library").join("Application Support"))
    } else {
        var("XDG_DATA_HOME").or_else(|| var("HOME").map(|h| h.join(".local").join("share")))
    }
    .unwrap_or_else(std::env::temp_dir);
    base.join("PowderNest")
}

pub fn load() -> Settings {
    std::fs::read_to_string(data_dir().join("settings.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn save(s: &Settings) {
    let dir = data_dir();
    if std::fs::create_dir_all(&dir).is_ok() {
        if let Ok(text) = serde_json::to_string_pretty(s) {
            let _ = std::fs::write(dir.join("settings.json"), text);
        }
    }
}

/// Append a line to the application log.
pub fn log(line: &str) {
    let dir = data_dir().join("logs");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = dir.join("powdernest.log");
    // keep the log from growing without bound
    if std::fs::metadata(&path).map(|m| m.len() > 2_000_000).unwrap_or(false) {
        let _ = std::fs::rename(&path, dir.join("powdernest.old.log"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let _ = writeln!(f, "{secs} {line}");
    }
}
