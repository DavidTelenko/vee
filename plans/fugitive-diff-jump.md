# Plan: Fugitive Diff Enter-to-File-Line Jump

## Goal
When pressing `<CR>` (or `o`) on a diff in Fugitive (inline diff in `:Git` status, standalone `GitDiff` buffer, or commit/stash diff inside `GitObject`), open the target file (only if it still exists on disk) and place the cursor on the exact corresponding line in the file.

## Design
1. **`vee-git` (`ops.rs`, `status.rs`, `lib.rs`)**:
   - Add `DiffJumpTarget { path: String, line: usize }` (0-based line index).
   - Add `compute_hunk_target_lines(header: &str, body: &[&str]) -> Option<(usize, Vec<usize>)>` supporting standard unified (`@@ -a,b +c,d @@`) and combined merge (`@@@ -a,b -c,d +e,f @@@`) hunks, tracking exact 0-based target lines for hunk headers, context lines (` `), added lines (`+`), and deleted lines (`-`, mapping to the corresponding insertion point in the new file).
   - Add `resolve_diff_jump_target(diff_text: &str, cursor_line: usize, fallback_path: Option<&str>) -> Option<DiffJumpTarget>` reusing `parse_unified_diff_files`, handling multi-file diffs, renamed files, deleted files (`+++ /dev/null`), file headers, and untracked `+...` diffs.
   - Store `target_line: usize` on `StatusLineInfo::DiffHunkHeader` and `StatusLineInfo::DiffLine` in `GitStatusView::render()`.
2. **`defaults/config/keymaps.toml`**:
   - Bind `<CR>`, `o`, `O`, `gO` to `fugitive_open_item` in `[keys.fugitive_diff]`.
3. **`vee-editor` (`features/git/fugitive.rs`)**:
   - Extract helper `open_diff_jump_target(&mut self, repo_root: &Path, target: &DiffJumpTarget, focus_below: bool)` that checks `full_path.is_file()` (reporting `"File no longer exists: <path>"` if missing), opens the file, and calls `move_cursor_to_line(opened_id, target.line)` (clamping to `line_count()`).
   - Wire `FugitiveAction::OpenItem` for both `BufferKind::GitStatus` (inline diffs + existence check on files) and `BufferKind::GitDiff`.
   - Wire `FugitiveAction::LogOpenCommit` in `BufferKind::GitObject` to jump to the diff target when the cursor is on a diff section, falling back to commit opening otherwise.
4. **Tests**:
   - Unit tests in `vee-git` covering unified hunks (context, `+`, `-`, header, pure deletion, multi-file, combined `@@@`, deleted file, untracked fallback).
   - E2E tests in `vee-editor` covering Enter on inline diff in `:Git` status, Enter on standalone `GitDiff`, Enter on commit diff in `GitObject`, and non-existent/deleted file handling.
