# Plan: stale gitsigns after commit/push while buffer hidden

## Problem
Buffers are never dropped on close, they are only hidden. Re-opening a hidden buffer
(`open_path` reuse path) never re-read the cached git index base, so after staging /
committing / pushing (in fugitive or the CLI) the old signs lingered until `:w`/`:e`.

## Fix
- `vee_git::index_path(root)` resolves `.git/index` (worktree `gitdir:` aware) without a subprocess.
- `Editor::check_git_index_changed()` stats the index (piggybacks on the existing 1s
  external-modification check + after every fugitive status refresh). When the mtime
  changes, all cached index bases are re-read and signs recomputed.
- `close_all_buffers` drops git base/hunk caches.

## Tests
- `e2e_gitsigns_refresh_when_index_changes_while_buffer_hidden`.
