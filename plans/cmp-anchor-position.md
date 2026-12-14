# Plan: Pin `cmp` Left Anchor & Open Below Cursor

## Goal
Keep the `cmp` completion popup's left edge (`x0`) anchored to the column where the completion session opened (start of the token being completed) instead of sliding horizontally on each typed character or `<Down>`/`<Up>` insertion, and ensure it opens below the cursor whenever space permits.

## Changes
1. **`crates/vee-editor/src/cmp.rs`**:
   - Add `anchor_line: usize` and `anchor_col: usize` to `CmpState`, initialized to `(cursor_line, cursor_col.saturating_sub(active_len))`.
2. **`crates/vee-editor/src/editor.rs`**:
   - When `trigger_cmp` or async LSP results update `self.cmp`, preserve `(anchor_line, anchor_col)` if `self.cmp` is already open on the same line with `prev.anchor_col <= new_anchor_col`.
   - In `Editor::render`, compute `anchor_x = ax.saturating_sub(cursor_col.saturating_sub(cmp.anchor_col) as u16)` so the left edge of the popup stays pinned to the opening column across typing and `<Down>`/`<Up>`.
3. **`crates/vee-ui/src/viewport.rs`**:
   - Ensure `Overlay::Completion` opens below `anchor_y + 1` whenever there is room below (only flipping above when near the bottom of the viewport).
4. **Tests**:
   - E2E render test in `vee-editor` verifying that as the user types `al` -> `alp` -> `<Down>` (inserting `alpha_two`), the popup's top-left corner `(x0, y0)` stays at the exact same `(x0, cursor_y + 1)` position below the cursor without shifting horizontally.
