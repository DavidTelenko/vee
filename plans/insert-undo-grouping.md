# Plan: Insert-Mode Undo Grouping

## Problem
Every character typed or deleted in Insert mode creates a separate `UndoNode`, requiring users to press/hold `u` once per keystroke instead of undoing an entire insert session in one step (Neovim `:help ins-undo` / `:help undo-blocks`).

## Fix
1. **`crates/vee-core/src/undotree.rs`**:
   - Add `#[serde(default)] extra_steps: Vec<(Transaction, Transaction)>` to `UndoNode` (zero allocation for single-step nodes, backwards-compatible with existing `VEEU\x01` undo files).
   - Add `UndoNode::apply_forward` / `UndoNode::apply_inverse` helpers and update `undo`, `redo`, `jump_to`, `short_summary`.
   - Add transient group state (`in_group`, `active_group`) and `begin_group()`, `break_group()`, `end_group()` methods on `UndoTree`. When `in_group` is active, the first edit creates a node and subsequent edits append to `extra_steps` and update `cursors_after`.
2. **`crates/vee-core/src/buffer.rs`**:
   - Expose `begin_undo_group()`, `break_undo_group()`, `end_undo_group()`.
3. **`crates/vee-editor/src/editor.rs`**:
   - Call `begin_undo_group()` on every Insert-mode entry (before the initial edit for `o`, `O`, `c`/`C`/`S`/`cc`, visual `c`, visual-block `I`/`A`, multicursor insert).
   - Call `end_undo_group()` on every Insert-mode exit (`<Esc>`, `KeyAction::NormalMode`, `<C-W>`/`<C-S-w>`).
   - Call `break_undo_group()` on Insert-mode cursor movements (`<Left>`, `<Right>`, `<Up>`, `<Down>`, `<Home>`, `<End>`, `<C-Left>`, `<C-Right>`, `<A-h/j/k/l/b/w>`) and `<C-g>u`.

## Tests
- Unit tests in `vee-core/src/undotree.rs`: grouped insert cycle, undo/redo round-trip, `break_group` creating a separate undo block, empty group producing no node, compressed undofile round-trip with grouped nodes.
- Unit & `neovim_parity.rs` tests in `vee-editor`: `ihello<Esc>u`, `ohello<Esc>u`, `cwbar<Esc>u`, `<C-g>u` split, arrow-key undo break, redo `<C-r>`.
