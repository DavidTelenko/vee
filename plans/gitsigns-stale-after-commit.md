# Plan: stale gitsigns after commit/push while buffer hidden

## Problem
Buffers are never dropped on close, they are only hidden. Re-opening a hidden buffer
(`open_path` reuse path or `switch_buffer`) can show stale git signs after staging /
committing / pushing (in fugitive or the CLI) until `:w`/`:e`:
1. `git_index_mtime` started as `None` (unprimed), so if an index change happened before the
   first 1s tick, `check_git_index_changed` saw `prev == None` and skipped refreshing.
2. Checking only `mtime` can miss same-second `.git/index` replacements (git writes
   `.git/index.lock` and renames it, changing inode/size).
3. Switching back to a hidden buffer via `switch_buffer` / window close didn't trigger an
   immediate index check, and `set_workspace_root` didn't re-prime the stamp.

## Fix
- Introduce `GitIndexStamp` (mtime + len + Unix inode) read via a single `stat` of
  `vee_git::index_path(root)` (no subprocess).
- Prime `git_index_stamp` in `Editor::new`, `set_workspace_root`, and `reload_git_base_and_signs`
  (when `None`).
- Call `check_git_index_changed()` in `check_external_modifications`, `refresh_fugitive_status_buffer`,
  `switch_buffer`, and `sync_active_buffer_from_window`.
- `close_all_buffers` drops git base/hunk caches.

## Tests
- `e2e_gitsigns_refresh_when_index_changes_while_buffer_hidden` (without manual priming,
  covering both `open_path` reuse and `switch_buffer` return).
