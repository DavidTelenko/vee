# Plan: Unified Log Collection for Core Editor and All Plugins

## Goal
Implement unified, low-overhead, persistent log collection across the core editor and every plugin crate (`vee`, `vee-core`, `vee-editor`, `vee-lsp`, `vee-syntax`, `vee-oil`, `vee-git`, `vee-finder`, `vee-format`, `vee-spell`, `vee-ui`), writing to:
- Linux/macOS: `$XDG_DATA_HOME/vee/vee.log` (default `~/.local/share/vee/vee.log`)
- Windows: `%LOCALAPPDATA%\vee\vee.log` (or `$XDG_DATA_HOME/vee/vee.log` if explicitly set)

With configurable log verbosity in `config.toml` (`[log] level = "..."`), set to `WARNING` in the user's personal config (`~/.configs/configs/vee/config.toml`), guaranteed logging of all popup messages, and comprehensive error/unexpected-branch logging across all crates.

## Design

### 1. Shared Logging Core (`crates/vee-core/src/logging.rs`)
- Canonical `vee_data_dir()` / `vee_data_dir_from(...)` and `default_log_path()` (`<vee_data_dir>/vee.log`), deduplicating data-dir helpers in `vee-editor`, `vee-syntax`, and `vee-spell`.
- `LogLevel` enum (`Off`, `Error`, `Warn`, `Info`, `Debug`, `Trace`) with case-insensitive parsing (`"WARNING"` / `"warn"`, `"ERROR"`, `"INFO"`, `"DEBUG"`, `"TRACE"`, `"OFF"`).
- Lightweight, allocation-conscious `tracing::Subscriber` (`FileLogSubscriber`):
  - Never writes to stdout/stderr (safe for TUI raw mode / alternate screen).
  - Atomic runtime `LogLevel` + `tracing::callsite::rebuild_interest_cache()` on `set_log_level(...)` so live config reload updates verbosity immediately while keeping filtered callsites at a 1-instruction fast path.
  - Filters all `vee*` targets at the configured level and caps third-party crate targets at `min(level, WARN)` so dependencies never flood `vee.log` at `DEBUG`/`TRACE`.
  - Formats complete lines into a single buffer before acquiring the write mutex and appending with `O_APPEND` so concurrent threads and subprocesses (`vee`, `vee --spell-lsp`, `vee --editor-shim`) never interleave lines, with automatic 5 MiB rotation to `vee.log.old`.
  - Never panics on I/O failures or poisoned locks.
  - `init_file_logger(...)` + `install_panic_hook()` (called in `src/main.rs`, never in `Editor::new` so unit tests never pollute user logs).
  - Optional env override via `VEE_LOG` / `VEE_LOG_LEVEL`.

### 2. Configuration (`crates/vee-editor/src/config.rs`, `examples/config/config.toml`, `~/.configs/configs/vee/config.toml`)
- Add `[log]` (`LogConfig`):
  - `level`: string (default `"info"`), parsed case-insensitively; invalid values warn and fall back to `Info`.
  - Optional `file`: custom log file path override (supports `~` and env vars).
  - Optional `max_size_bytes`: rotation threshold (default 5 MiB).
- Update `Editor::apply_config()` to dynamically apply `cfg.log.resolved_level()` on live config reload.
- Forward `--log-level <level>` when spawning `vee --spell-lsp`.
- Document `[log]` in `examples/config/config.toml` and set `[log] level = "WARNING"` in `~/.configs/configs/vee/config.toml`.

### 3. Comprehensive Instrumentation
- **`src/main.rs`**: Initialize logger for main editor, `--spell-lsp`, and `--editor-shim`; install panic hook; log startup, config load errors, initial file/oil open errors, restart failures, and shutdown.
- **All popups in `vee-editor`**:
  - `upsert_notification`: log every toast (`Error` -> `error!`, `Info`/`Progress`/`Success` -> `info!`).
  - `open_cursor_popup`: log every cursor popup (`title`, `kind`, body).
  - `set_popup_overlay` & `set_confirm_overlay` helpers: log every `Overlay::Popup` and `Overlay::Confirm` (oil error modals at `error!`, W12/WriteConflict prompts at `warn!`, info/help/confirm modals at `info!`).
- **Core editor & built-in plugins (`vee-editor`)**:
  - `set_status_error` / `set_status_warn` helpers used across `editor.rs`, `fugitive.rs`, `editor/prompt.rs`.
  - Log file open/read/write/reload errors, LSP spawn/request/applyEdit/notify errors, formatter failures, treesitter/spell failures, oil/archive errors, shell `!cmd` failures, `gx` errors, grapple load/save errors, clipboard tool/IO failures, quickfix errors, git_runner spawn/shim/exit errors, config theme fallback & import cycle warnings.
- **Plugin crates**:
  - `vee-lsp`: capture LSP `stderr` and log lines at `warn!`; handle `window/logMessage` & `window/showMessage` severities; log spawn/init/exit/protocol/parse/writer/RPC errors.
  - `vee-syntax`: log `dlopen`/`dlsym`/`LoadLibraryW` errors (including `dlerror`), query fallback warnings, catalog/download/generate/compile/install errors.
  - `vee-finder`: log FFF init/frecency/query-tracker/thread/search/preview errors.
  - `vee-format`: log formatter spawn/timeout/non-zero exit errors.
  - `vee-oil`: log mutator parse/conflict/cycle/exec errors and archive command/format errors.
  - `vee-git`: log failing git operations, status panics, symlink fallbacks.
  - `vee-spell`: unify `vee-spell/src/log.rs` onto `vee-core::logging` + `tracing` (target `"vee_spell"`) and support `--log-level` in `run_cli`.
  - `vee-core`: log undofile read/decompress/deserialize/save errors.
  - `vee-ui`: log theme resolution/parse/inheritance errors.

## Verification
- Unit tests in `vee-core` for data dir resolution (Unix & Win32), log level parsing, subscriber formatting, multi-line framing, target filtering, dynamic runtime level changes, and size-based rotation.
- Unit tests in `vee-editor` for `[log]` config parsing (`"WARNING"`, case-insensitivity, defaults, invalid fallback), popup logging (`upsert_notification`, `open_cursor_popup`, `Overlay::Confirm` / `Overlay::Popup`), and `--spell-lsp` `--log-level` forwarding.
- Update `vee-spell` logging test for unified `vee.log`.
- Run `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, and `scripts/bench-vs-helix.sh` to verify zero warnings and no performance regression.
