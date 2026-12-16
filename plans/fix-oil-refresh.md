# Plan: Fix Oil Buffer Not Updating on New Files or `:e`

## Root Cause
1. `Editor::reload_buffer` (`:e` / `:edit` / `:e!` / `:edit!`) only handles Fugitive buffers and `BufferKind::File`; on `BufferKind::Oil` it returns `"Not a file buffer"` without refreshing the directory listing.
2. `Editor::check_external_modifications` only monitors `BufferKind::File` mtimes, so creating/deleting/renaming files in a directory never refreshes open clean Oil buffers on timer ticks, `FocusGained`, or `:checktime`.
3. Switching back to an existing Oil buffer (`switch_buffer` / `sync_active_buffer_from_window`) or saving a newly created file inside `vee` (`:w`) does not refresh open clean Oil buffers for that directory.

## Steps
1. **Unify Oil buffer refresh & cursor preservation (`crates/vee-editor/src/editor.rs`)**:
   - Update `refresh_oil_buffer(&mut self, id: BufferId) -> Result<bool, String>` to:
     - Re-read the directory via `self.oil_cache.open_view(&dir, show_hidden)` and record the directory's `mtime` in `self.buffer_mtimes`.
     - Skip mutating the buffer if it is clean and the rendered text is unchanged (avoiding cursor/version/highlight churn).
     - When updating, preserve the cursor on the previously focused entry name if it still exists, clamp oil cursors when `id == self.active_buffer`, and invalidate `highlight_cache`.
   - Record directory `mtime` in `open_oil_selecting`.
2. **Support `:e` / `:e!` on Oil buffers (`reload_buffer`)**:
   - Handle non-archive `BufferKind::Oil(dir)` in `reload_buffer(id, force)`: refuse when `!force && buf.dirty` (`"No write since last change (add ! to override)"`), otherwise force-refresh from disk and report `"Reloaded <dir>"`.
3. **Auto-refresh clean Oil buffers on external changes, buffer switch, and in-editor saves**:
   - Check open clean non-archive Oil buffers in `check_external_modifications(force_check)` (1 `stat` per open oil buffer on periodic ticks; also re-check active clean oil buffer on `force_check` such as `FocusGained` / `:checktime`).
   - Refresh a clean non-archive Oil buffer on `switch_buffer` / `sync_active_buffer_from_window`.
   - Refresh open clean Oil buffers matching `target.parent()` after writing a file in `save_file_buffer` and scratch `:w <path>`.
4. **Tests & Verification**:
   - Add E2E tests covering `:e` / `:e!` on clean and dirty Oil buffers, external file creation (`check_external_modifications` / `FocusGained` / `:checktime`), buffer switching back to Oil, cursor preservation on refresh, and in-editor `:w` creating a file in cwd.
   - Run tests and benchmarks.
5. **Finalize**:
   - Move completed item from `TODO.md` to `HISTORY.md`, commit with co-author, run `cargo install --path .`, and send `notify-send`.
