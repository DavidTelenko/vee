# Plan: Allow Deleting Empty Lines with Backspace in Oil Insert Mode

## Root Cause
In `Editor::handle_insert_key` (`KeyCode::Backspace`) and `Editor::delete_word_backward_insert`, when `is_oil` is true, `min_pos` was computed as `line_start + Self::oil_line_prefix_len(rope, line)`. On empty lines or newly created lines without a concealed `/NNN ` prefix (`prefix_len == 0`), `min_pos` became `line_start`, causing `c.head <= min_pos` to reject Backspace at column 0 and preventing empty lines from being deleted.

## Changes
1. **`crates/vee-editor/src/editor.rs`**:
   - In `KeyCode::Backspace` (both `plan_backspace_pair` and regular backspace) and `delete_word_backward_insert`, only set `min_pos = line_start + prefix_len` when `prefix_len > 0`; otherwise use `0` so lines without a concealed ID prefix allow Backspace to delete the preceding newline while existing `/NNN ` prefixes remain protected.
2. **Tests (`crates/vee-editor/src/editor.rs`)**:
   - Add `e2e_oil_insert_backspace_deletes_empty_lines` verifying:
     - Opening an oil buffer, adding empty lines via `o` / `<Enter>`, and pressing `<BS>` deletes the empty lines cleanly.
     - Pressing `<BS>` right after a concealed `/001 ` prefix still protects the prefix.
3. **Update `TODO.md`** and commit.
