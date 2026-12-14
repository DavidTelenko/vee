# Plan: `]<Space>` and `[<Space>` Blank-Line Motions

## Problem
Users need a fast Normal-mode motion (`]<Space>` / `[<Space>`) to insert empty line(s) below or above the current line without entering Insert mode.

## Fix
1. **`crates/vee-editor/src/keymap.rs`**: Add `KeyAction::InsertBlankLineBelow` (`"insert_blank_line_below"`) and `KeyAction::InsertBlankLineAbove` (`"insert_blank_line_above"`).
2. **`runtime/config/keymaps.toml`**: Bind `"]<Space>"` and `"[<Space>"` in `[keys.normal]`.
3. **`crates/vee-editor/src/which_key.rs`**: Add `<Space>` entries under `Pending::BracketNext` and `Pending::BracketPrev`.
4. **`crates/vee-editor/src/editor.rs`**: Implement `Editor::insert_blank_lines(&mut self, below: bool)` supporting counts (`3]<Space>` / `2[<Space>`), multi-cursor deduplication, readonly guard, and keeping cursor on the original line in Normal mode in a single undoable transaction.

## Tests
- `e2e_bracket_space_inserts_blank_lines_below_and_above`: verifies `]<Space>`, `[<Space>`, `2]<Space>`, cursor preservation, Normal mode retention, single-step undo, and that `]o` no longer inserts blank lines.
