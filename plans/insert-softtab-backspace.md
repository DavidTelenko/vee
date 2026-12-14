# Plan: Insert-Mode Backspace Soft-Tab Deletion

## Problem
Pressing `<Backspace>` in Insert mode always deletes a single space even when spaces represent a tab-width indentation block (e.g., 4 spaces inserted by `<Tab>` or auto-indent).

## Fix
- Add `soft_tab_backspace_len(rope, head, min_pos, tab_w) -> usize` in `crates/vee-editor/src/editor.rs`.
- In `handle_insert_key` (`KeyCode::Backspace`), when autopairs does not consume a pair, determine `tab_w` via `autopairs::detect_indent_unit(&rope, self.config.tab_size)` (for space-indented buffers) and delete consecutive spaces back to the previous tab stop (`((col - 1) / tab_w) * tab_w`), respecting `min_pos` (Oil prefix) and multi-cursor.

## Tests
- Unit/e2e test `e2e_insert_backspace_deletes_soft_tab_blocks` covering:
  - `<Tab>` then `<Backspace>` deletes all `tab_size` spaces.
  - 8 leading spaces -> `<BS>` leaves 4 -> `<BS>` leaves 0.
  - 6 leading spaces -> `<BS>` snaps to 4 -> `<BS>` leaves 0.
  - 2-space indented buffer deletes 2 spaces per `<BS>`.
  - Single space after text (`"foo "`) deletes 1 space; regular char deletes 1 char; start-of-line `<BS>` joins lines.
