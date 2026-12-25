use std::path::{Path, PathBuf};

/// Default unified log file path:
/// - Linux/macOS: `$XDG_DATA_HOME/vee/vee.log` (default `~/.local/share/vee/vee.log`)
/// - Windows: `%LOCALAPPDATA%\vee\vee.log`
pub fn default_log_path() -> Option<PathBuf> {
    vee_core::default_log_path()
}

/// Logs an informational message via unified `vee` tracing (`target: "vee_spell"`).
pub fn log_info(message: impl AsRef<str>) {
    tracing::info!(target: "vee_spell", "{}", message.as_ref());
}

/// Logs a warning message via unified `vee` tracing (`target: "vee_spell"`).
pub fn log_warn(message: impl AsRef<str>) {
    tracing::warn!(target: "vee_spell", "{}", message.as_ref());
}

/// Logs an error message via unified `vee` tracing (`target: "vee_spell"`).
pub fn log_error(message: impl AsRef<str>) {
    tracing::error!(target: "vee_spell", "{}", message.as_ref());
}

/// Appends a single timestamped log line to `path`, creating parent directories
/// and rotating to `<path>.old` if the file exceeds the default limit.
pub fn append_log_to(path: &Path, level: &str, message: &str) {
    append_log_with_limit(
        path,
        level,
        message,
        vee_core::logging::DEFAULT_MAX_LOG_BYTES,
    );
}

pub fn append_log_with_limit(path: &Path, level: &str, message: &str, max_bytes: u64) {
    vee_core::logging::append_log_with_limit(path, level, message, max_bytes);
}
