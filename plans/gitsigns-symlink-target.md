# Plan: gitsigns follow symlinked files to their target

## Problem
Opening a symlinked file tracked in git (e.g. `CLAUDE.md -> AGENTS.md`) showed `~` on every line:
- `git show :0:CLAUDE.md` returns the mode `120000` symlink blob (`"AGENTS.md"`), whereas the buffer contains the target file's contents.
- Diffing `"AGENTS.md"` against the full target contents marked every line as `Modified` (`~`).

## Fix
- Add `vee_git::resolve_symlink_path(path)` which canonicalizes `path` when `symlink_metadata(path)` reports a symlink.
- Resolve symlinks before computing repo-relative paths in `load_git_index_base`, `compute_git_signs`, `stage_hunk`, `blame_line`, and `Editor::reload_git_base_and_signs`.
- Return empty signs (instead of all `+`) when the resolved path lies outside the git repository.

## Tests
- `gitsigns_symlink_matches_target_file` in `crates/vee-git/src/lib.rs`: verifies clean symlink has empty signs, edited target produces identical signs/hunks through the symlink, `stage_hunk` via symlink stages against the target, and a symlink pointing outside the repo produces empty signs.
