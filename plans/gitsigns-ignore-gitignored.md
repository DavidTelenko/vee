# Plan: Suppress Gitsigns in Gitignored Files and Directories

## Goal
Prevent gitsigns from marking every line as `+` (added) when opening untracked files that are ignored by git (via `.gitignore`, `.git/info/exclude`, global excludes, or living inside `.git/`), while still showing diff signs for tracked files (including force-added tracked files) and normal untracked files.

## Changes
1. **`crates/vee-git/src/lib.rs`**:
   - Add `pub fn is_git_ignored(repo_root: &Path, file_path: &Path) -> bool` using `git check-ignore -q -- <rel>` (plus an explicit `.git` / `.git/` guard).
   - Update `compute_git_signs` so when `load_git_index_base` returns `None`, it checks `is_git_ignored` and returns empty signs/hunks for ignored files/directories.
   - Add unit test covering ignored files, files inside ignored directories, `.git/` metadata files, normal untracked files, and force-added tracked files.
2. **`crates/vee-editor/src/editor.rs`**:
   - Update `Editor::reload_git_base_and_signs` to clear `git_base_cache`, `git_hunks`, and `buf.git_signs` when `base.is_none()` and `vee_git::is_git_ignored(&root, &resolved)` is true, so editing/saving ignored buffers never populates signs.
   - Add E2E test pinning ignored file, file inside ignored directory, editing ignored buffer, and normal untracked file behavior.
