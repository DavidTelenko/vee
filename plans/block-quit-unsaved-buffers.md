# Plan: block closing editor with unsaved modified buffers

## Problem
`:q` / `:quit` only checked `self.active().dirty`, and `:wq` / `:x` never checked other buffers
at all. When a hidden buffer had unsaved edits and the user was in a clean buffer (e.g. another
file, Oil, Fugitive, or scratch), `:q` / `:wq` / `:x` / `:q!` exited the editor and discarded
all unsaved changes in the hidden buffer.

## Fix
- Add `Editor::first_dirty_buffer()` and `Editor::dirty_quit_error(id)` helpers.
- When closing the last window:
  - `:q` / `:quit`: block if any buffer is dirty (`E37` for active, `E162` + switch to buffer for hidden).
  - `:wq` / `:x`: after saving active buffer, block if any other buffer is still dirty.
  - `:q!` / `:quit!`: allow discarding the active buffer, but block if another hidden buffer is dirty
    (pointing the user to `:qa!`).
  - `:qa` / `:qall`: reuse `first_dirty_buffer` / `dirty_quit_error` and jump to the dirty buffer.

## Tests
- `e2e_quit_blocks_when_active_or_hidden_buffer_is_modified`
