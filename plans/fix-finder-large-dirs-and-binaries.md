# Plan: Fix Fuzzy Finder in Large Directories & Prevent Binary Preview Mojibake

## Root Causes
1. **Binary preview mojibake & UI hangs (`crates/vee-finder/src/lib.rs`)**:
   - `PickerItem` dropped `FileItem::is_binary()` from `fff-search`.
   - `load_preview_data` opened paths without checking `metadata().is_file()` (risking blocking indefinitely on FIFOs/pipes in `~`), without checking binary extensions, and used unbounded `BufReader::read_until(b'\n')` which allocates/reads megabytes synchronously on single-line binaries/minified files.
   - NUL-byte detection only ran on `line_idx == 0`, allowing binary files with ASCII headers (e.g. PDFs, archives) or control bytes / valid-UTF-8 garbage to render mojibake and get fed to Tree-sitter.
2. **Slow / blocking behavior in large directories & silent `~` failure (`crates/vee-finder/src/lib.rs`, `crates/vee-editor/src/editor.rs`)**:
   - `FffEngine::live_grep_with_mode` ran with `time_budget_ms: 0` / `enforce_time_budget: false`, blocking the UI thread on large trees.
   - `highlight_grep_items` and `resolve_selected_preview` ran Tree-sitter synchronously even on binary placeholders or huge minified lines.
   - `FffEngine::new` errors (such as `fff-search` refusing `~` or `/`, matching `fff.nvim`) were silently discarded with `.ok()`, leaving `self.fff = None` with no feedback and preventing `set_workspace_root` from re-enabling `fff` after cd'ing into a project.
   - While `fff` scanned a large directory in the background, an open finder never polled scan progress or refreshed results once files were indexed.

## Steps
1. **Harden `vee-finder` binary detection, bounded streaming preview, and grep budgets (`crates/vee-finder/src/lib.rs`)**:
   - Add `is_binary: bool` to `PickerItem` (populated from `fff-search`).
   - Add `is_known_binary_path`, `is_binary_bytes` (magic headers, NUL bytes, UTF-8 validity with boundary handling, C0 control-byte check), and human-readable size formatting.
   - Rewrite `load_preview_data` with `metadata().is_file()` guard, binary fast-path, 8 KiB header sniff, bounded line reading (`1024` bytes/line), total scan budget (`512 KiB`), per-line binary checks, and control-character/ANSI sanitization.
   - Set `time_budget_ms: 80`, `enforce_time_budget: true`, `max_file_size: 2 MiB`, and `page_limit` in `FffEngine::live_grep_with_mode`.
   - Expose `FffEngine::scan_progress(&self) -> (bool, usize)`.
2. **Improve `Editor` finder lifecycle, scan polling, and `~`/`/` handling (`crates/vee-editor/src/editor.rs`)**:
   - Track `fff_enabled: bool` and `fff_init_error: Option<String>` so `~`/`/` refusal surfaces a clear warning notification (matching `fff.nvim`) and `set_workspace_root` re-initializes `FffEngine` when cd'ing into a valid directory.
   - Poll `fff.scan_progress()` in `poll_lsp_events()` (throttled) and show scanning progress in the finder title, auto-refreshing results when scanning finishes.
   - Skip Tree-sitter highlighting on binary/override previews and cap line/total lengths in `resolve_selected_preview` and `highlight_grep_items`.
   - Purge temporary finder buffers on close via `close_finder()`.
3. **Tests & Verification**:
   - Add unit tests in `vee-finder` for binary magic headers, extensionless binaries (like PNG/ELF/PDF/SQLite), binary bytes after line 0, control-char/ANSI sanitization, huge single-line truncation, and bounded preview speed.
   - Add E2E tests in `vee-editor` for binary preview suppression, `~` refusal notification + `set_workspace_root` recovery, and finder buffer cleanup.
   - Run `RUSTFLAGS="-D warnings" cargo test` and verify zero warnings.
