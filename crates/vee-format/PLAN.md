# vee-format Plan: Proper Format on Save & Per-Language Formatter Configuration

## Goal
Implement reliable format-on-save and a `[format]` configuration block mirroring `[lsp]` (Mason `bin_dirs` piggybacking, per-language `[format.formatters.<lang>]` overrides, built-in defaults matching `~/.configs/configs/nvim/lua/plugins/core/conform.lua`, timeouts, working directory, `{path}`/`$FILENAME` placeholder expansion, and LSP fallback).

## Changes
- [x] `crates/vee-format/src/lib.rs`:
  - Extend `FormatterSpec` with `cwd: Option<PathBuf>` and `timeout_ms: u64` (default `5000`).
  - Add `FormatterSpec::expand_args(file_path: Option<&Path>) -> Vec<String>` expanding `{path}` / `$FILENAME` placeholders.
  - Update `run_external_formatter` to set `current_dir` when `cwd` is provided, kill child on timeout via `tokio::time::timeout`, and return descriptive errors without blocking save.
- [x] `crates/vee-editor/src/config.rs` & `runtime/config.toml`:
  - Add `FormatterEntryConfig`, `ResolvedFormatter`, and `FormatConfig` (`[format]` + `[format.formatters.<lang>]`) mirroring `LspConfig`:
    - `enabled: bool`, `on_save: bool` (default `true`), `timeout_ms: u64` (default `5000`), `lsp_fallback: bool` (default `true`), `bin_dirs: Vec<PathBuf>` (default `["~/.local/share/nvim/mason/bin"]`), `formatters: HashMap<String, FormatterEntryConfig>`.
    - Built-in defaults for `rust`, `lua`, `python`, `javascript`, `typescript`, `tsx`, `json`, `yaml`, `html`, `css`, `markdown`, `svelte`, `bash`, `sh`, `go`, `c`, `cpp`, `toml`, `typst`, `elixir`, `kotlin`, `sql`.
    - `FormatConfig::resolve_formatter(lang, fallback_langs)` with priority `[format.formatters.<lang>]` -> built-in defaults -> `languages.toml`.
    - `FormatConfig::should_format_on_save(lang, editor_format_on_save)`.
  - Default `EditorConfig::format_on_save` to `true`, update `runtime/config.toml` with `[format]` and `[format.formatters.*]` entries.
- [x] `crates/vee-editor/src/editor.rs`:
  - Update `format_active_buffer(quiet: bool)` to use `config.format.resolve_formatter`, expand `{path}`, pass `workspace_root` as `cwd`, honor `timeout_ms`, apply minimal diff transaction only when output differs, and fall back to LSP `textDocument/formatting` when `config.format.lsp_fallback` is true.
  - Update `save_active_buffer` to run format-on-save cleanly before writing, never failing the save if a formatter is missing or errors, and keeping status message informative.
  - Support `:set format_on_save` / `:set noformat_on_save` / `:set format_on_save!`.
- [x] Tests & Benchmarks:
  - Unit tests in `vee-format` for `{path}` arg expansion, `cwd`, and timeout handling.
  - Unit test in `vee-editor::config` verifying `[format]` resolution from `bin_dirs`, explicit paths, per-language disable/override, and `on_save` overrides.
  - E2E test in `vee-editor` verifying format-on-save with a custom per-language formatter, undoability of formatting, per-language `on_save = false`, and graceful save when a formatter fails.
  - Benchmark against Helix with `./scripts/bench-vs-helix.sh`.
