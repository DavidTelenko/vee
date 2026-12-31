use std::ffi::OsStr;
use std::fmt::{self, Write as _};
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, Once, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use tracing::field::{Field, Visit};
use tracing::metadata::LevelFilter;
use tracing::subscriber::Interest;
use tracing::{Event, Level, Metadata, Subscriber, span};

/// Default rotation threshold for `vee.log` (5 MiB).
pub const DEFAULT_MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;

/// Configurable verbosity level for unified `vee` logging.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(u8)]
pub enum LogLevel {
    Off = 0,
    Error = 1,
    Warn = 2,
    #[default]
    Info = 3,
    Debug = 4,
    Trace = 5,
}

impl LogLevel {
    /// Parses a verbosity string case-insensitively (supports `"WARNING"`, `"warn"`, `"error"`, etc.).
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" | "none" | "disabled" => Some(Self::Off),
            "error" | "err" => Some(Self::Error),
            "warn" | "warning" => Some(Self::Warn),
            "info" => Some(Self::Info),
            "debug" => Some(Self::Debug),
            "trace" => Some(Self::Trace),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Error => "error",
            Self::Warn => "warn",
            Self::Info => "info",
            Self::Debug => "debug",
            Self::Trace => "trace",
        }
    }

    const fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Off,
            1 => Self::Error,
            2 => Self::Warn,
            3 => Self::Info,
            4 => Self::Debug,
            _ => Self::Trace,
        }
    }

    const fn rank_of_tracing_level(level: Level) -> u8 {
        match level {
            Level::ERROR => Self::Error as u8,
            Level::WARN => Self::Warn as u8,
            Level::INFO => Self::Info as u8,
            Level::DEBUG => Self::Debug as u8,
            Level::TRACE => Self::Trace as u8,
        }
    }

    /// Returns `true` if an event with `target` and `level` should be emitted at `self`.
    ///
    /// All `vee*` workspace crates honor the full configured verbosity. Third-party crates
    /// (e.g. `fff_search`, `ureq`, `rustls`, `notify`) are capped at `WARN` so `DEBUG`/`TRACE`
    /// never floods `vee.log` with external noise.
    #[inline]
    pub fn allows_target(self, target: &str, level: Level) -> bool {
        let max_rank = self as u8;
        if max_rank == 0 {
            return false;
        }
        let event_rank = Self::rank_of_tracing_level(level);
        if target.starts_with("vee") {
            event_rank <= max_rank
        } else {
            event_rank <= max_rank.min(Self::Warn as u8)
        }
    }
}

/// Pure helper for resolving the OS data directory (`$XDG_DATA_HOME/vee`, `%LOCALAPPDATA%\vee`,
/// or `$HOME/.local/share/vee`).
pub fn vee_data_dir_from(
    xdg_data_home: Option<&OsStr>,
    local_app_data: Option<&OsStr>,
    home: Option<&OsStr>,
    is_windows: bool,
) -> Option<PathBuf> {
    if let Some(xdg) = xdg_data_home.filter(|v| !v.is_empty()) {
        return Some(crate::path::join_path(Path::new(xdg), "vee"));
    }
    if is_windows && let Some(local) = local_app_data.filter(|v| !v.is_empty()) {
        return Some(crate::path::join_path(Path::new(local), "vee"));
    }
    home.filter(|v| !v.is_empty())
        .map(Path::new)
        .map(|h| crate::path::join_path(h, ".local/share/vee"))
}

/// Standard OS data directory for `vee`:
/// - Linux/macOS: `$XDG_DATA_HOME/vee` (default `~/.local/share/vee`)
/// - Windows: `%LOCALAPPDATA%\vee` (or `$XDG_DATA_HOME/vee` if explicitly set)
pub fn vee_data_dir() -> Option<PathBuf> {
    let xdg = std::env::var_os("XDG_DATA_HOME");
    let local = std::env::var_os("LOCALAPPDATA");
    let home = std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE"));
    vee_data_dir_from(
        xdg.as_deref(),
        local.as_deref(),
        home.as_deref(),
        cfg!(windows),
    )
}

/// Default unified log file path:
/// - Linux/macOS: `$XDG_DATA_HOME/vee/vee.log` (default `~/.local/share/vee/vee.log`)
/// - Windows: `%LOCALAPPDATA%\vee\vee.log`
pub fn default_log_path() -> Option<PathBuf> {
    vee_data_dir().map(|d| crate::path::join_path(d, "vee.log"))
}

/// Reads an optional environment override (`VEE_LOG` or `VEE_LOG_LEVEL`).
pub fn env_log_level() -> Option<LogLevel> {
    std::env::var("VEE_LOG")
        .ok()
        .or_else(|| std::env::var("VEE_LOG_LEVEL").ok())
        .and_then(|v| LogLevel::parse(&v))
}

static GLOBAL_LOG_LEVEL: OnceLock<Arc<AtomicU8>> = OnceLock::new();
static ACTIVE_LOG_PATH: OnceLock<PathBuf> = OnceLock::new();
static PANIC_HOOK_ONCE: Once = Once::new();

fn global_level_atomic() -> &'static Arc<AtomicU8> {
    GLOBAL_LOG_LEVEL.get_or_init(|| Arc::new(AtomicU8::new(LogLevel::Info as u8)))
}

/// Returns the current global log level.
pub fn current_log_level() -> LogLevel {
    LogLevel::from_u8(global_level_atomic().load(Ordering::Relaxed))
}

/// Returns the active global log file path if [`init_file_logger`] has succeeded.
pub fn active_log_path() -> Option<&'static Path> {
    ACTIVE_LOG_PATH.get().map(PathBuf::as_path)
}

/// Dynamically updates the global log verbosity and invalidates `tracing`'s callsite interest cache
/// so live config reloads take effect immediately.
pub fn set_log_level(level: LogLevel) {
    global_level_atomic().store(level as u8, Ordering::Relaxed);
    tracing::callsite::rebuild_interest_cache();
}

/// Initializes the global `tracing` file subscriber writing to `path` (or [`default_log_path`]).
///
/// Honors `VEE_LOG` / `VEE_LOG_LEVEL` if set. Safe to call once at process startup; subsequent
/// calls only update the active log level. Never writes to stdout/stderr.
pub fn init_file_logger(path: Option<PathBuf>, level: LogLevel, max_bytes: u64) -> Option<PathBuf> {
    let effective_level = env_log_level().unwrap_or(level);
    let level_atomic = global_level_atomic().clone();
    level_atomic.store(effective_level as u8, Ordering::Relaxed);

    let resolved_path = path.or_else(default_log_path)?;
    let subscriber = FileLogSubscriber::with_shared_level(
        resolved_path.clone(),
        level_atomic,
        max_bytes.max(1024),
    );
    if tracing::subscriber::set_global_default(subscriber).is_ok() {
        let _ = ACTIVE_LOG_PATH.set(resolved_path.clone());
    }
    tracing::callsite::rebuild_interest_cache();
    Some(resolved_path)
}

/// Installs a panic hook that logs panics to `vee.log` at `ERROR` before delegating to the
/// previously registered hook. Idempotent.
pub fn install_panic_hook() {
    PANIC_HOOK_ONCE.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let location = info
                .location()
                .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
                .unwrap_or_else(|| "<unknown>".to_string());
            let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = info.payload().downcast_ref::<String>() {
                s.clone()
            } else {
                "<non-string panic payload>".to_string()
            };
            let thread_name = std::thread::current()
                .name()
                .unwrap_or("unnamed")
                .to_string();
            tracing::error!(
                target: "vee::panic",
                thread = %thread_name,
                location = %location,
                "panic: {payload}"
            );
            prev(info);
        }));
    });
}

/// Lightweight, TUI-safe `tracing::Subscriber` that writes structured UTC-timestamped lines
/// to an append-only rotating log file.
pub struct FileLogSubscriber {
    path: PathBuf,
    level: Arc<AtomicU8>,
    max_bytes: u64,
    write_lock: Mutex<()>,
}

impl FileLogSubscriber {
    /// Creates an isolated subscriber backed by its own atomic level (ideal for tests).
    pub fn new(path: PathBuf, level: LogLevel, max_bytes: u64) -> (Self, Arc<AtomicU8>) {
        let atomic = Arc::new(AtomicU8::new(level as u8));
        (
            Self::with_shared_level(path, atomic.clone(), max_bytes.max(64)),
            atomic,
        )
    }

    fn with_shared_level(path: PathBuf, level: Arc<AtomicU8>, max_bytes: u64) -> Self {
        Self {
            path,
            level,
            max_bytes,
            write_lock: Mutex::new(()),
        }
    }

    #[inline]
    fn current_level(&self) -> LogLevel {
        LogLevel::from_u8(self.level.load(Ordering::Relaxed))
    }
}

impl Subscriber for FileLogSubscriber {
    fn register_callsite(&self, metadata: &'static Metadata<'static>) -> Interest {
        if self.enabled(metadata) {
            Interest::always()
        } else {
            Interest::never()
        }
    }

    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        self.current_level()
            .allows_target(metadata.target(), *metadata.level())
    }

    fn max_level_hint(&self) -> Option<LevelFilter> {
        // Return `None` so dynamic `set_log_level` + `rebuild_interest_cache()` can always
        // increase verbosity at runtime (e.g. WARN -> DEBUG on config reload).
        None
    }

    fn new_span(&self, _span: &span::Attributes<'_>) -> span::Id {
        span::Id::from_u64(1)
    }

    fn record(&self, _span: &span::Id, _values: &span::Record<'_>) {}

    fn record_follows_from(&self, _span: &span::Id, _follows: &span::Id) {}

    fn event(&self, event: &Event<'_>) {
        let meta = event.metadata();
        if !self.enabled(meta) {
            return;
        }
        let mut visitor = FieldVisitor::default();
        event.record(&mut visitor);

        let ts = format_utc_now_millis();
        let lvl = level_label(*meta.level());
        let pid = std::process::id();
        let target = meta.target();

        let mut body = String::new();
        if let Some(msg) = &visitor.message {
            body.push_str(msg);
        }
        if !visitor.fields.is_empty() {
            if !body.is_empty() {
                body.push(' ');
            }
            body.push_str(&visitor.fields);
        }

        let mut payload = String::with_capacity(body.len() + 64);
        if body.is_empty() {
            let _ = writeln!(payload, "[{ts}] [{lvl}] [pid:{pid}] [{target}]");
        } else {
            for line in body.lines() {
                let _ = writeln!(payload, "[{ts}] [{lvl}] [pid:{pid}] [{target}] {line}");
            }
        }

        let _guard = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        write_with_rotation(&self.path, self.max_bytes, payload.as_bytes());
    }

    fn enter(&self, _span: &span::Id) {}

    fn exit(&self, _span: &span::Id) {}
}

#[derive(Default)]
struct FieldVisitor {
    message: Option<String>,
    fields: String,
}

impl FieldVisitor {
    fn push_field(&mut self, name: &str, value: fmt::Arguments<'_>) {
        if name == "message" {
            let mut msg = String::new();
            let _ = msg.write_fmt(value);
            self.message = Some(msg);
        } else {
            if !self.fields.is_empty() {
                self.fields.push(' ');
            }
            let _ = write!(self.fields, "{name}={value}");
        }
    }
}

impl Visit for FieldVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.push_field(field.name(), format_args!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message = Some(value.to_string());
        } else {
            self.push_field(field.name(), format_args!("{value}"));
        }
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.push_field(field.name(), format_args!("{value}"));
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.push_field(field.name(), format_args!("{value}"));
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.push_field(field.name(), format_args!("{value}"));
    }

    fn record_error(&mut self, field: &Field, value: &(dyn std::error::Error + 'static)) {
        self.push_field(field.name(), format_args!("{value}"));
    }
}

const fn level_label(level: Level) -> &'static str {
    match level {
        Level::ERROR => "ERROR",
        Level::WARN => "WARN",
        Level::INFO => "INFO",
        Level::DEBUG => "DEBUG",
        Level::TRACE => "TRACE",
    }
}

/// Appends timestamped log lines directly to `path` with size-based rotation to `<path>.old`.
pub fn append_log_with_limit(path: &Path, level: &str, message: &str, max_bytes: u64) {
    let ts = format_utc_now_millis();
    let mut payload = String::with_capacity(message.len() + 48);
    if message.is_empty() {
        let _ = writeln!(payload, "[{ts}] [{level}]");
    } else {
        for line in message.lines() {
            let _ = writeln!(payload, "[{ts}] [{level}] {line}");
        }
    }
    write_with_rotation(path, max_bytes, payload.as_bytes());
}

fn write_with_rotation(path: &Path, max_bytes: u64, bytes: &[u8]) {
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
    let _ = file.write_all(bytes);
}

fn format_utc_now_millis() -> String {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    format_utc_timestamp_millis(dur.as_secs(), dur.subsec_millis())
}

fn format_utc_timestamp_millis(unix_secs: u64, millis: u32) -> String {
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

    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}.{millis:03}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_dir_resolution_unix_and_windows() {
        // Explicit XDG_DATA_HOME wins everywhere
        assert_eq!(
            vee_data_dir_from(
                Some(OsStr::new("/custom/xdg")),
                Some(OsStr::new("C:\\Users\\dev\\AppData\\Local")),
                Some(OsStr::new("/home/dev")),
                false,
            ),
            Some(PathBuf::from("/custom/xdg/vee"))
        );

        // Unix default falls back to ~/.local/share/vee
        assert_eq!(
            vee_data_dir_from(
                None,
                Some(OsStr::new("/ignored/on/unix")),
                Some(OsStr::new("/home/dev")),
                false,
            ),
            Some(PathBuf::from("/home/dev/.local/share/vee"))
        );

        // Windows uses %LOCALAPPDATA%\vee when XDG_DATA_HOME is unset
        assert_eq!(
            vee_data_dir_from(
                None,
                Some(OsStr::new("C:\\Users\\dev\\AppData\\Local")),
                Some(OsStr::new("C:\\Users\\dev")),
                true,
            ),
            Some(PathBuf::from("C:\\Users\\dev\\AppData\\Local").join("vee"))
        );

        // Windows falls back to %USERPROFILE%\.local\share\vee if LOCALAPPDATA missing
        assert_eq!(
            vee_data_dir_from(None, None, Some(OsStr::new("C:\\Users\\dev")), true),
            Some(PathBuf::from("C:\\Users\\dev/.local/share/vee"))
        );
    }

    #[test]
    fn log_level_parses_case_insensitively() {
        assert_eq!(LogLevel::parse("WARNING"), Some(LogLevel::Warn));
        assert_eq!(LogLevel::parse("warn"), Some(LogLevel::Warn));
        assert_eq!(LogLevel::parse("Error"), Some(LogLevel::Error));
        assert_eq!(LogLevel::parse("INFO"), Some(LogLevel::Info));
        assert_eq!(LogLevel::parse("debug"), Some(LogLevel::Debug));
        assert_eq!(LogLevel::parse("TRACE"), Some(LogLevel::Trace));
        assert_eq!(LogLevel::parse("off"), Some(LogLevel::Off));
        assert_eq!(LogLevel::parse("bogus"), None);
    }

    #[test]
    fn target_filtering_respects_vee_vs_external_crates() {
        // At DEBUG, vee targets allow DEBUG, external crates cap at WARN
        assert!(LogLevel::Debug.allows_target("vee_lsp", Level::DEBUG));
        assert!(LogLevel::Debug.allows_target("vee_editor::popup", Level::INFO));
        assert!(!LogLevel::Debug.allows_target("rustls::conn", Level::INFO));
        assert!(!LogLevel::Debug.allows_target("rustls::conn", Level::DEBUG));
        assert!(LogLevel::Debug.allows_target("rustls::conn", Level::WARN));
        assert!(LogLevel::Debug.allows_target("rustls::conn", Level::ERROR));

        // At WARN, only WARN and ERROR are allowed
        assert!(!LogLevel::Warn.allows_target("vee_editor", Level::INFO));
        assert!(LogLevel::Warn.allows_target("vee_editor", Level::WARN));
        assert!(LogLevel::Warn.allows_target("vee_editor", Level::ERROR));

        // At OFF, nothing is allowed
        assert!(!LogLevel::Off.allows_target("vee_editor", Level::ERROR));
    }

    #[test]
    fn file_subscriber_logs_filters_rotates_and_reloads_level() {
        let dir = tempfile::tempdir().unwrap();
        let log_file = dir.path().join("nested").join("vee.log");
        let (sub, level_atomic) = FileLogSubscriber::new(log_file.clone(), LogLevel::Warn, 4096);

        tracing::subscriber::with_default(sub, || {
            tracing::info!(target: "vee_test", "should be filtered at WARN");
            tracing::warn!(target: "vee_test", code = 42, "first warning\nsecond line");
            tracing::error!(target: "vee_test::popup", title = "Err", "boom");

            // Raise verbosity dynamically to DEBUG and invalidate callsite interest cache
            level_atomic.store(LogLevel::Debug as u8, Ordering::Relaxed);
            tracing::callsite::rebuild_interest_cache();
            tracing::debug!(target: "vee_test", "now visible at DEBUG");
            tracing::debug!(target: "external_crate", "external debug stays suppressed");
        });

        let contents = fs::read_to_string(&log_file).unwrap();
        assert!(!contents.contains("should be filtered at WARN"));
        assert!(contents.contains("[WARN]"));
        assert!(contents.contains("[vee_test] first warning"));
        assert!(contents.contains("[vee_test] second line code=42"));
        assert!(contents.contains("[ERROR]"));
        assert!(contents.contains("[vee_test::popup] boom title=Err"));
        assert!(contents.contains("[DEBUG]"));
        assert!(contents.contains("[vee_test] now visible at DEBUG"));
        assert!(!contents.contains("external debug stays suppressed"));
    }

    #[test]
    fn file_subscriber_rotates_when_limit_exceeded() {
        let dir = tempfile::tempdir().unwrap();
        let log_file = dir.path().join("vee.log");
        let (sub, _level) = FileLogSubscriber::new(log_file.clone(), LogLevel::Info, 80);

        tracing::subscriber::with_default(sub, || {
            tracing::warn!(target: "vee_test", "first entry exceeding eighty bytes of payload padding");
            tracing::warn!(target: "vee_test", "second entry after rotation");
        });

        let rotated = dir.path().join("vee.log.old");
        assert!(rotated.is_file(), "expected rotated vee.log.old");
        assert!(
            fs::read_to_string(&rotated)
                .unwrap()
                .contains("first entry exceeding")
        );
        assert!(
            fs::read_to_string(&log_file)
                .unwrap()
                .contains("second entry after rotation")
        );
    }
}
