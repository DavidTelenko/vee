# Plan: Support `<C-w>` (`^w`) Delete Word Backward in Insert Mode

## Problem
In Insert mode, `<C-h>` / `<C-BS>` delete a word backward via `delete_word_backward_insert()`, and `<C-w>` already works in Command and Finder modes, but `<C-w>` is unhandled in Insert mode.

## Fix
1. **`crates/vee-editor/src/editor.rs`**: Handle `KeyCode::Char('w')` (with `CONTROL` and without `SHIFT`, preserving `<C-S-w>` / `<C-W>` `:q`) in `handle_insert_key` by calling `self.delete_word_backward_insert()`.
2. **`runtime/config/keymaps.toml`**: Add `C-w = "delete_word_backward"` under `[keys.insert]`.

## Tests
- `e2e_insert_ctrl_w_deletes_word_backward`: verifies `<C-w>` word deletion, line-boundary respect, newline join at column 0, and usage inside the editable LSP rename popup buffer.
