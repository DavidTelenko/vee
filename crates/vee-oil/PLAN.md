# Plan: Prevent Duplicate and Existing-Target Creates in Oil

1. In `crates/vee-oil/src/lib.rs`:
   - Add `OilView::try_plan_operations(&self, buffer_text: &str) -> Result<Vec<FsOp>>` (with `plan_operations` delegating to it):
     - Normalize each entry's target path relative to `self.dir` (stripping trailing `/` and leading `./`) and immediately return an error (`oil: duplicate entry '<name>'`) if any two lines in the buffer resolve to the same target path (duplicate new files/dirs/symlinks, duplicate existing+new, duplicate copy/rename destinations).
     - Track all paths vacated in the same batch (`FsOp::Delete` targets and `Rename` sources).
     - Before emitting `CreateFile`, `CreateDir`, `CreateSymlink`, `Copy`, or `Rename` to a destination `dst`, check `dst.symlink_metadata().is_ok()` (catches files, directories, hidden entries, and broken symlinks). If `dst` already exists and is not vacated in the same batch, immediately return an error (`oil: '<name>' already exists`).
   - Harden `execute_operations`:
     - `CreateFile`: use `OpenOptions::new().write(true).create_new(true)` instead of silently skipping existing files.
     - `CreateDir` / `CreateSymlink`: bail if `symlink_metadata().is_ok()` so existing paths are never overwritten or silently ignored.
2. In `crates/vee-editor/src/editor.rs`:
   - In `save_active_buffer` for `BufferKind::Oil`, call `view.try_plan_operations(&text)`; on `Err(e)`, report the error immediately in `self.status_message` and do not open the confirmation overlay.
3. Add unit tests in `crates/vee-oil/src/lib.rs` and an E2E test in `crates/vee-editor/src/editor.rs` pinning duplicate detection, existing file/dir/symlink/hidden-file rejection, and valid rename-cycle / delete+recreate allowance.
4. Run workspace tests and Helix benchmark, mark item done in `TODO.md`, and commit with co-author.
