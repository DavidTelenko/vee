# Plan: W12 file-changed prompt

## Vim behavior (`:help W12`, `:help timestamp`)
- Buffer modified + file changed on disk -> dialog
  `W12: Warning: File "<file>" has changed and the buffer was changed in Vim as well`
  `[O]K, (L)oad File, Load File (a)nd Options:`
- `:w` on a file changed since reading -> `WARNING: The file has been changed since reading it!!!`
  `Do you really want to write to it (y/n)?`; `:w!` skips the question.

## Implementation
- New `editor/prompt.rs`: `PromptKind { FileChanged, WriteConflict }`, rendered as an
  `Overlay::Confirm` window; `handle_prompt_key` runs first in `handle_key_resolved` and
  swallows every key (Esc/Enter = safe default). Reusable for future choice dialogs.
- `check_external_modifications`: dirty + changed -> W12 prompt (deferred while another modal is open).
  Track acknowledged W12 mtimes separately in `buffer_w12_mtimes` without overwriting `buffer_mtimes`
  (read/written mtime), so choosing `[O]K` suppresses duplicate W12 dialogs for the same mtime while
  `:w` still detects `changed_on_disk_since_read` and prompts `(y/n)`.
- `set_terminal_focused(true)` (`FocusGained`) triggers `check_external_modifications(true)` immediately.
- `save_active_buffer_with(path, force)`: conflict check via `changed_on_disk_since_read`; `:w!`/`:write!` force.
- Layout-independent key resolution while a prompt is open.

## Tests
- `e2e_w12_prompt_keep_or_load_when_dirty_buffer_changes_on_disk` (including `:w` conflict after `[O]K` and `FocusGained` trigger)
- `e2e_write_conflict_prompt_and_force_write`
- `e2e_cursor_always_visible_across_buffer_edits` now reloads external rewrites with `:e!`
  (it previously relied on the silent warning and kept editing a stale dirty buffer).
