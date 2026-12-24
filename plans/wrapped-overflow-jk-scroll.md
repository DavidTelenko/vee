# Fix `j`/`k` Scrolling on Buffers with Overflowing Wrapped Lines

## Problem
When a buffer has overflowing wrapped lines, `Alt+u`/`Alt+d` (`half_page_scroll`) jump by logical lines and scroll past them to EOF, whereas `j`/`k` (`move_down_wrapped`/`move_up_wrapped`) can stop scrolling visually before reaching the end of the file while the cursor moves invisibly and only the lualine cursor index updates.

## Root Causes
1. **No sub-row vertical scroll offset (`scroll_sub_row`)**: `Buffer` only tracks logical `scroll_line`, and `Editor::render` stops advancing once `buf.scroll_line == line` (`while buf.scroll_line < line`). Any single line wrapping to more visual rows than viewport height (`text_h`) clips all rows `>= text_h` off the bottom, trapping `j`/`k` in invisible off-screen sub-rows while `Alt+d`/`Alt+u` leap past the line in logical-line increments.
2. **Display-width vs char-count mismatch**: `motion::wrap_line_row_starts` measures line width by char count while `viewport::render_buffer_in_rect` advances columns by `UnicodeWidthChar::width` (and gated `wrap_line_row_starts` on `len_chars() > text_w`). Lines containing 2-cell characters (emoji, CJK, wide symbols) wrap onto more screen rows in `viewport.rs` than `Editor::render` accounts for, leaving `scroll_line` behind and clipping the cursor off the bottom of the screen (`primary_screen_pos == None`).
3. **Logical-line `scrolloff` fighting wrapped scroll**: `Editor::render` applied logical-line `scrolloff` before visual-row wrapping and omitted bottom `scrolloff` in the wrap loop; `Editor` also forgot to exclude `BufferKind::Quickfix` from wrap calculations (mismatching `viewport.rs`).

## Tasks
- [x] Add `char_display_width`, display-width-aware `wrap_line_row_starts` (with O(1) ASCII fast path), `wrapped_cursor_row`, `step_visual_back`, and `visual_rows_between` in `crates/vee-core/src/motion.rs`, and update `move_down_wrapped`/`move_up_wrapped` to use display columns.
- [x] Add `scroll_sub_row: usize` to `Buffer` (`crates/vee-core/src/buffer.rs`) and `Window` (`crates/vee-editor/src/window.rs`).
- [x] Update `crates/vee-ui/src/viewport.rs` (`render_buffer_in_rect`) to render `buf.scroll_sub_row` on the top visible wrapped line and wrap strictly on `wrap_line_row_starts` breaks.
- [x] Update `crates/vee-editor/src/editor.rs` (`render`, `scroll_cursor_viewport`, `half_page_scroll`, `active_wrap_width`, `search_origin`) to scroll in visual `(scroll_line, scroll_sub_row)` units with visual-row `scrolloff` and exclude `Quickfix` from wrap.
- [x] Add unit and E2E tests pinning overflowing single lines (`> text_h`), multi-line wrapped buffers with `scrolloff = 8`, and wide-char overflowing lines for `j`/`k` vs `Alt+u`/`Alt+d`.
- [x] Run `RUSTFLAGS="-D warnings" cargo test --workspace`, benchmark against Helix (`scripts/bench-vs-helix.sh`), move TODO item to `HISTORY.md`, run `cargo install --path .`, and commit.
