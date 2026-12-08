# Plan: Horizontal Buffer Scrolling to Keep Cursor On-Screen

1. In `crates/vee-editor/src/editor.rs` (`Editor::render`):
   - Compute exact `gutter_w` and `text_w = surface.width - gutter_w`.
   - When `wrap == false` (or Oil buffer), adjust `buf.scroll_col` so the primary cursor's visible column always stays within `[scroll_col, scroll_col + text_w)`.
   - When `wrap == true`, reset `buf.scroll_col = 0` and advance `buf.scroll_line` if wrapped lines above the cursor push the cursor row past `text_h`.
2. Add an E2E test verifying that moving to the end of a 200-column line in a 40-column viewport scrolls `buf.scroll_col` and keeps the rendered cursor strictly within `[gutter_w, 40)`.
