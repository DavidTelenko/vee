# Plan: Remove Buffers of Deleted Oil Entries

## Root Cause
When Oil confirms and applies filesystem operations (`execute_operations(&ops)`), `Editor` calls `update_moved_buffers(&ops)` for `FsOp::Rename` and `refresh_all_oil_buffers()`, but never removes open buffers corresponding to `FsOp::Delete` entries. As a result, deleted file buffers, deleted directory Oil buffers, nested child buffers, and archive Oil buffers remain alive in `self.buffers`, `self.jumplist`, and `self.buffer_history`, allowing `Alt+o` / `Ctrl+o` to jump back into dead files or directories.

## Steps
1. **Reuse buffer teardown logic (`crates/vee-editor/src/editor.rs`)**:
   - Extract `close_and_purge_buffer(&mut self, target_id: BufferId)` from `delete_buffer` (`:bd`) to cleanly close/replace any windows showing `target_id` and call `purge_buffer_metadata(target_id)` (which purges `buffers`, `buffer_order`, `jumplist`, `buffer_history`, `oil_views`, `archive_views`, LSP `did_close`, etc.).
2. **Purge deleted Oil entry buffers (`remove_deleted_buffers(&mut self, ops: &[FsOp])`)**:
   - After `execute_operations(&ops)` and `update_moved_buffers(&ops)`, collect every buffer whose path equals or is a descendant of any `FsOp::Delete { path, is_dir }`:
     - `BufferKind::File(path)`
     - `BufferKind::Oil(dir)` (regular directory Oil views)
     - Archive Oil views (`self.archive_views[bid].archive_path`)
   - Match paths robustly via raw path, `normalize_lexical_path`, and canonicalized parent + filename (since the deleted target itself no longer exists on disk).
   - Call `close_and_purge_buffer` on every matched buffer ID before `refresh_all_oil_buffers()`.
3. **Tests & Verification**:
   - Add an E2E test deleting a file, directory, nested file, nested directory, and split-displayed file via Oil, verifying none remain in `buffers`, `oil_views`, `jumplist`, or `buffer_history`, and verifying `Alt+o`/`Alt+i` and `Ctrl+o`/`Ctrl+i` never revisit them.
   - Run `RUSTFLAGS="-D warnings" cargo test -p vee-editor` and verify zero warnings.
