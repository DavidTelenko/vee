# Plan: Preserve Cursor Column on `j`/`k` Movement

1. Root cause: horizontal motions (`w`, `W`, `b`, `B`, `e`, `E`, `f`/`F`/`t`/`T`/`;`/`,`, `%`, `MoveLeft`/`MoveRight`/`MoveWordForward`, etc.) did not clear `Cursor::sticky_col`. After pressing `j`/`k` at column 0 (`sticky_col = Some(0)`), moving horizontally with `w`/`e`/`f`/etc. left `sticky_col = Some(0)` stale, causing the next `j`/`k` to snap the cursor back to column 0.
2. In `crates/vee-editor/src/editor.rs`:
   - Clear `c.sticky_col = None` inside `move_all_cursors` and `move_visual_heads` by default so no horizontal motion or jump can leave a stale `sticky_col`.
   - Add `move_all_cursors_keep_sticky` and `move_visual_heads_keep_sticky` and use them exclusively for vertical motions (`j`/`k`/`Up`/`Down`, `MoveUp`/`MoveDown`, `gg`, `G`, `half_page_scroll`).
   - Clear `sticky_col` on direct cursor head updates (`multicursor_skip_occurrence`, `x` advance).
3. Add E2E tests verifying `j -> w -> j -> k` preserves the current column (including across shorter/empty lines) instead of resetting to column 0.
