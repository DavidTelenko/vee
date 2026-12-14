# Plan: Preselect First Item in `cmp` Completion Menu

## Goal
Highlight the first completion item (`selected = 0`) as preselected as soon as the `cmp` popup opens, without auto-inserting it into the buffer until the user acts:
- `<Tab>` (or `<C-y>`) inserts the preselected first item (`items[0]`) and closes the popup (or confirms without duplicating if already inserted via `<Down>`/`<Up>`).
- `<Down>` / `<Up>` moves from the preselected item (`0 -> 1` for Down, `0 -> len - 1` for Up) and immediately inserts the landed-on item into the buffer.
- `<C-e>` aborts and restores the original prefix if an item was inserted via `<Down>`/`<Up>`.
- `<CR>` confirms if an item was inserted via `<Down>`/`<Up>`, or dismisses the popup and inserts a newline if not yet inserted.

## Changes
1. **`crates/vee-ui/src/viewport.rs`**:
   - Restore `Overlay::Completion.selected` to `usize` (always highlighting the active/preselected row).
2. **`crates/vee-editor/src/cmp.rs`**:
   - In `CmpState`, set `selected: usize` (initialized to `0`) and add `inserted: bool` (initialized to `false`).
3. **`crates/vee-editor/src/editor.rs`**:
   - Update `<Down>`/`<Up>`, `<Tab>`/`<C-y>`, `<CR>`, and `<C-e>` handlers to use `cmp.selected: usize` and `cmp.inserted: bool`.
4. **Tests**:
   - Update `vee-ui` cmp overlay test and `e2e_cmp_down_inserts_immediately_and_tab_inserts_first_completion` in `vee-editor`.
