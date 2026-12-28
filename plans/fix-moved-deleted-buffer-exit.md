# Fix Exiting Moved or Deleted File Buffers (`Alt+o` / Oil Parent)

## Problem
When an open file (or its parent directory) is moved or deleted:
1. `open_oil_parent_of_active` attempted to open the file's original parent directory and ignored `Err` if that directory no longer existed, leaving the user stuck in the buffer instead of opening `pwd` (`workspace_root`) when the file was deleted.
2. `update_moved_buffers` did not track `BufferKind::Image` or record when an open buffer moved to a new parent directory.
3. Pressing `Alt+o` (`jump_back`) inside a moved or deleted file buffer either jumped back to a stale/nonexistent old parent oil buffer or did nothing when the old parent was purged from `jumplist`.

## Plan
1. Track `moved_file_buffers: HashSet<BufferId>` on `Editor` (cleaned up in `purge_buffer_metadata`).
2. Update `update_moved_buffers` to handle both `BufferKind::File` and `BufferKind::Image` and record buffers whose parent directory changed in `moved_file_buffers`.
3. Update `open_oil_parent_of_active` so:
   - If the active `File`/`Image` no longer exists on disk, it opens `workspace_root` (`pwd`).
   - If it exists (including at a new moved path), it opens its current parent directory selecting the file, falling back to `workspace_root` if the directory is missing or fails to open.
   - If an active `Oil` buffer's directory no longer exists, it falls back to `workspace_root`.
4. Update `jump_back` (`Alt+o`) so:
   - If the active file was deleted (`!abs.exists()`), it opens `workspace_root` (`pwd`).
   - If the active file was moved to a new parent directory, it opens the new parent directory via `open_oil_parent_of_active`.
   - Dead `Oil` buffers whose directory no longer exists are skipped during `jumplist` traversal.
5. Add unit/e2e tests in `crates/vee-editor/src/editor/tests/oil_and_finder.rs` for both moved and deleted files (external delete, parent dir delete, and oil move).
