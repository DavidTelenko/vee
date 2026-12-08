# vee-format Plan: Non-Blocking Async Formatting & Fast Diffing

## Goal
Optimize formatting logic and keep the buffer 100% responsive while formatting is running (matching `conform.nvim`'s `format_after_save` and async `:Format` workflow).

## Changes
1. **`crates/vee-format/src/lib.rs`**:
   - Avoid pipe deadlocks on large files (>64KB) in `run_external_formatter_for_path` by writing `stdin` and reading `stdout`/`stderr` concurrently via `tokio::join!`.
   - Optimize `diff_to_transaction(original, formatted)` with O(N) common-prefix and common-suffix line trimming before invoking `similar::TextDiff::from_lines`, so localized formatting changes on large files only diff the changed hunk.
   - Add unit tests for >128KB concurrent pipe formatting and common-prefix/suffix minimal diff transactions.
2. **`crates/vee-editor/src/editor.rs`**:
   - Add background formatting channel (`format_ready_tx`/`format_ready_rx`), per-buffer monotonic sequence tracking (`format_in_flight: HashMap<BufferId, u64>`), and `apply_tx_to_buffer(id, tx, ...)`.
   - Make `format_active_buffer` non-blocking: offload external formatter execution, LSP fallback, and `diff_to_transaction` computation onto `tokio::spawn`.
   - Update `save_active_buffer` to write immediately (sub-ms `:w`) and run `format_after_save` asynchronously; when formatting finishes, apply the minimal diff and re-save if the buffer version hasn't changed, or safely discard if the user edited the buffer while formatting was in flight.
   - Include `!self.format_in_flight.is_empty()` in `Editor::has_pending_async_work()` for 2ms wakeup in `src/main.rs`, and flush pending format on `:wq`/`:x`.
3. **Tests & Benchmarks**:
   - Add `e2e_async_format_keeps_buffer_responsive_and_guards_stale_edits` verifying non-blocking `:Format` and `:w` with a slow formatter, cursor movement during formatting, and stale-edit protection.
   - Benchmark `diff_to_transaction` (5k-line file) in `editor_bench.rs`, run full workspace tests, and benchmark against Helix (`./scripts/bench-vs-helix.sh`).
