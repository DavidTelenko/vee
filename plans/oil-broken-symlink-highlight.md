# Plan: Oil Broken Symlink Red Highlighting

## Goal
Highlight symlinks in Oil buffers in red (`theme.diag_error`) whenever they point to a non-existent target (broken/dangling/orphan symlinks), covering both existing broken symlinks on disk and unsaved/edited broken symlinks in the buffer.

## Design
1. **`crates/vee-oil/src/lib.rs`**:
   - Add `pub link_is_broken: bool` to `OilEntry`.
   - In `OilCache::open_view`, reuse the existing `fs::metadata(&entry_path)` result (zero extra syscalls) to compute both `link_is_dir` (`Ok(m)` with `m.is_dir()`) and `link_is_broken` (`Err(_)`).
   - Add `OilView::broken_symlink_line_indices_clean(&self) -> Option<HashSet<usize>>` (zero-allocation fast path for clean Oil buffers with no broken symlinks) and `OilView::broken_symlink_line_indices(&self, buffer_text: &str) -> HashSet<usize>` (uses cached `orig.link_is_broken` for unchanged lines and resolves target existence relative to `self.dir` for edited/unsaved symlink lines).
2. **`crates/vee-ui/src/viewport.rs`**:
   - Add `pub oil_broken_symlink_lines: Option<std::collections::HashSet<usize>>` to `ViewportOptions` and `is_broken_symlink: bool` to `OilLineInfo`.
   - Highlight broken symlinks (icon, link name, and `-> target`) in `theme.diag_error` (red), preserving `+` signcolumn and bold+italic styling when also unsaved (`is_new`), and taking priority over hidden/dir styles.
3. **`crates/vee-editor/src/editor/render.rs`**:
   - Wire `opts.oil_broken_symlink_lines` from `OilView` (fast clean path without `buf.text()` allocation when `!buf.dirty`; shared `buf.text()` with `oil_new_lines` when `buf.dirty`).
4. **`crates/vee-editor/src/features/oil.rs`**:
   - Distinguish broken symlinks from unsaved entries when pressing `<CR>`/`l` (`"oil: symlink '<name>' points to non-existent target"`).
5. **Tests**:
   - Unit tests in `crates/vee-oil` (existing broken vs valid symlinks, relative/absolute targets, edited/retargeted symlinks).
   - Renderer tests in `crates/vee-ui` (broken symlink icon, name, `-> target`, hidden broken symlink, unsaved broken symlink vs valid symlink).
   - E2E test in `crates/vee-editor` rendering an Oil buffer with valid & broken symlinks and verifying red cells (`theme.diag_error.fg`), live edit to valid/broken target, and `<CR>` message.
6. Run full tests, `cargo clippy --workspace --all-targets -- -D warnings`, benchmark against Helix, `cargo install --path .`, update `TODO.md` / `HISTORY.md`, commit, and send notification.
