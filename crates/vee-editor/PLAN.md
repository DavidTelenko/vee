# Plan: Support Reloading Externally Modified Buffers (`:e`, `:e!`, `:checktime`, Auto-Reload)

1. Track per-buffer file modification timestamps (`buffer_mtimes: HashMap<BufferId, SystemTime>`) in `Editor` (`crates/vee-editor/src/editor.rs`), updated on `open_path`, `save_active_buffer`, and `reload_buffer`.
2. Add `Editor::reload_buffer(&mut self, id: BufferId, force: bool) -> bool`:
   - Refuses to discard unsaved changes unless `force == true` (`:e!`).
   - Reloads file text from disk, clamps cursors, resets `dirty`, refreshes Tree-sitter syntax, git signs, and notifies LSP.
3. Add `Editor::check_external_modifications(&mut self, force_check: bool)`:
   - Checks active file buffer mtime (throttled to ~1s in `poll_lsp_events`, immediate on `:checktime` or `open_path` buffer reuse).
   - Auto-reloads when buffer is clean; warns user to use `:e!` when buffer has unsaved edits.
4. Wire `:e` (no-arg reload), `:e!` (force reload), and `:checktime` in `execute_ex_command`.
5. Add an E2E test verifying external modification reload via `:e`, `:e!` (when dirty), and `:checktime` (auto-reload when clean).
