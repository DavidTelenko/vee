# Plan: Fix Folding Treesitter Highlights and Vertical Scrolling

## Root Causes
1. **Treesitter highlighting**: `render` computed `end_line = (buf.scroll_line + text_h).min(len)` using raw buffer lines, leaving visible lines below closed folds outside the highlighted byte range.
2. **Viewport scroll adjustment**: Both wrapped (`visual_rows_between`/`step_visual_back`) and unwrapped scrolloff checks in `render` counted hidden folded lines as screen rows, causing `scroll_line` to jump inside closed folds when crossing a fold with `j`/`k`.
3. **Vertical motions (`j`, `k`, `<A-u>`, `<A-d>`, `zz`/`zt`/`zb`)**:
   - `half_page_scroll` moved cursors and adjusted `scroll_line` by raw lines without skipping folds (landing cursors inside hidden folds).
   - `KeyAction::MoveUp`/`MoveDown`, visual `j`/`k`, and insert Up/Down did not skip folded lines; normal `j`/`k` only snapped post-hoc so counted motions (`5j`) landed in the wrong place.
   - `scroll_cursor_viewport` (`zz`/`zt`/`zb`) stepped back by raw lines instead of visible lines.

## Changes
- `crates/vee-core/src/motion.rs`:
  - Add fold-aware primitives (`snap_line_visible`, `next_visible_line`, `prev_visible_line`, `step_visible_lines_down`, `step_visible_lines_up`, `visible_lines_between`, `end_line_for_visible_rows`) with O(1) fast paths when `folds.is_empty()`.
  - Add fold-aware `move_up_folded`, `move_down_folded`, `move_up_wrapped_folded`, `move_down_wrapped_folded`, `step_visual_back_folded`, and `visual_rows_between_folded` (existing functions delegate with `&[]`).
- `crates/vee-editor/src/editor.rs`:
  - Add shared `Editor::move_vertical` helper (replacing duplicated oil/wrap/fold branches and post-hoc `snap_cursors_past_folds`) and use it across Normal/Visual/Insert `j`/`k`/Up/Down, `KeyAction::MoveUp`/`MoveDown`, and `half_page_scroll`.
  - Update `half_page_scroll`, `scroll_cursor_viewport`, `render` scroll adjustment (wrapped + unwrapped), and `render` treesitter `visible_ranges` (`end_line_for_visible_rows`) to operate in visible (unfolded) rows.
  - Unfold hidden target line in `jump_to_line_col`.
  - Add unit tests pinning:
    - Treesitter highlights cover visible lines after large closed folds.
    - `j`/`k` across folds never jump `scroll_line` or land inside hidden lines (wrapped and unwrapped).
    - `alt+d`/`alt+u` (`half_page_scroll`) with and without `center_on_half_page_scroll` move smoothly by visible lines and never land inside closed folds or jump wildly.
