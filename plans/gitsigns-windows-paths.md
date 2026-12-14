# Plan: gitsigns Windows path handling

## Problem
On Windows, every tracked file in a subdirectory (and root-level files opened via Oil or `:cd`) showed `+` on every line in gitsigns:
1. `load_git_index_base` passed `rel.to_string_lossy()` with `\` separators to `git show :0:<rel>`, which git rejects because `<rev>:<path>` requires `/` separators.
2. `find_repo_root` returns `git rev-parse --show-toplevel` (`C:/...`), whereas canonicalized buffer paths from Oil / `:cd` carry the Windows verbatim prefix `\\?\C:\...`, causing `file_path.strip_prefix(repo_root)` to fail and return `None` (which `refresh_git_signs` treats as untracked).

## Fix
- Add a shared `vee_git::repo_rel_path(repo_root, file_path) -> Option<String>` helper that:
  - strips `repo_root` handling Windows `\\?\` / `\\?\UNC\` verbatim prefixes, drive-letter/path casing differences, and symlink/short-path canonicalization fallback,
  - normalizes path separators to `/` for git commands and URLs.
- Route all repo-relative path call sites in `vee-git` (`load_git_index_base`, `stage_hunk`, `blame_line`, `git_write`, `git_read`, `git_move_force`, `git_delete_opts`, `git_blame_at`, `git_diff*`, `resolve_fugitive_object`, `build_browse_url`) and `vee-editor/src/fugitive.rs` through `repo_rel_path`.

## Tests
- `gitsigns_nested_and_canonical_paths`: verifies nested subdirectory files with `find_repo_root` + canonicalized paths produce empty signs when clean, accurate diff signs when edited, and work with `git_read` / `stage_hunk` / `resolve_fugitive_object`.
- `repo_rel_path_windows_formats` (`#[cfg(windows)]`): pins `\\?\` verbatim prefixes, mixed `/` and `\` separators, drive-letter casing, non-existent files, and outside-repo rejection.
