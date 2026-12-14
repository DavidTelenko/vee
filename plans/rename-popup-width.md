# Plan: Fix Rename Popup `[focused]` Title Truncation

## Problem
When the LSP Rename floating popup (`CursorPopupKind::LspRename`) is opened, it is immediately focused (`focused: true`).
`render_cursor_popup` formats the title as `" {title} [focused] "` (and `draw_box_styled` wraps it with another pair of spaces), while `cursor_popup_rect` only sized the box width using the unfocused `title` (`"Rename"`), without accounting for `[focused]` or `draw_box_styled`'s horizontal padding (`w - 4` inner title span). For short symbol names (e.g. `foo`), the box width clamped to `16`, cutting off `"focused"` in the top border.

## Changes
1. **`crates/vee-ui/src/viewport.rs`**:
   - Add helper `cursor_popup_title(title: &str, focused: bool) -> String` returning `"{title} [focused]"` when focused and `title.to_string()` otherwise (removing redundant double padding since `draw_box_styled` already pads with spaces).
   - Add `focused: bool` parameter to `cursor_popup_rect`.
   - Compute `title_box_w = display_title.width() + 6` (accounting for left/right border, border bars, and single space padding on each side in `draw_box_styled`) and guarantee `box_w >= title_box_w` (up to `surface_w`), even on narrow terminals or empty/short rename buffers.
   - Update `render_cursor_popup` to pass `focused` to `cursor_popup_rect` and use `cursor_popup_title`.
2. **`crates/vee-editor/src/editor.rs`**:
   - Pass `popup.focused` to `cursor_popup_rect` in `Editor::render`.
3. **Tests**:
   - Unit test in `vee-ui` verifying `cursor_popup_rect` and `render_cursor_popup` fit `"Rename [focused]"` completely for empty, short, and long buffers, and on narrow terminals.
   - E2E test in `vee-editor` opening the rename popup on a 1-char symbol and asserting the rendered top border contains the full `"Rename [focused]"` string without truncation.
