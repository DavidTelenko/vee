use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::manager::vee_data_dir;

const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024; // 2 MiB

/// Default log file path for `vee-spell`:
/// - Linux/macOS: `$XDG_DATA_HOME/vee/spell/spell.log` (default `~/.local/share/vee/spell/spell.log`)
/// - Windows: `%LOCALAPPDATA%\vee\spell\spell.log`
pub fn default_log_path() -> Option<PathBuf> {
    vee_data_dir().map(|d| d.join("spell").join("spell.log"))
}

/// Logs an informational message to [`default_log_path()`].
pub fn log_info(message: impl AsRef<str>) {
    if let Some(path) = default_log_path() {
        append_log_to(&path, "INFO", message.as_ref());
    }
}

/// Logs a warning message to [`default_log_path()`].
pub fn log_warn(message: impl AsRef<str>) {
    if let Some(path) = default_log_path() {
        append_log_to(&path, "WARN", message.as_ref());
    }
}

/// Logs an error message to [`default_log_path()`].
pub fn log_error(message: impl AsRef<str>) {
    if let Some(path) = default_log_path() {
        append_log_to(&path, "ERROR", message.as_ref());
    }
}

/// Appends a single timestamped log line to `path`, creating parent directories
/// and rotating to `<path>.old` if the file exceeds `max_bytes`.
pub fn append_log_to(path: &Path, level: &str, message: &str) {
    append_log_with_limit(path, level, message, MAX_LOG_BYTES);
}

pub fn append_log_with_limit(path: &Path, level: &str, message: &str, max_bytes: u64) {
    if let Some(parent) = path.parent()
        && fs::create_dir_all(parent).is_err()
    {
        return;
    }

    if let Ok(meta) = fs::metadata(path)
        && meta.len() >= max_bytes
    {
        let mut rotated = path.as_os_str().to_os_string();
        rotated.push(".old");
        let _ = fs::rename(path, PathBuf::from(rotated));
    }

    let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) else {
        return;
    };

    let ts = format_utc_now();
    for line in message.lines() {
        let _ = writeln!(file, "[{ts}] [{level}] {line}");
    }
    if message.is_empty() {
        let _ = writeln!(file, "[{ts}] [{level}]");
    }
}

fn format_utc_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format_utc_timestamp(secs)
}

fn format_utc_timestamp(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let sod = unix_secs % 86_400;
    let hour = sod / 3_600;
    let min = (sod % 3_600) / 60;
    let sec = sod % 60;

    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);

    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}Z")
}
