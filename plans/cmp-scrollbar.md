# Plan: Add Visible Scrollbar to Completion Popup

## Goal
Render a visible, proportionally sized scrollbar on the right edge of the completion popup (`Overlay::Completion`) using the thicker box-drawing vertical symbol (`┃`) in a distinct highlight color whenever `items.len() > visible_rows`.

## Changes
- `crates/vee-ui/src/viewport.rs`:
  - In `Overlay::Completion`, when `items.len() > vis && vis > 0`, compute proportional `thumb_len` and `thumb_top` from `(scroll, vis, items.len())` and draw `'┃'` along the right border column (`x0 + box_w - 1`) using `theme.finder_title.fg` (bold) over `theme.float_border.bg`.
  - Keep the normal right border (`│`) when all items fit (`items.len() <= vis`).
  - Add unit tests pinning scrollbar absence when items fit, presence and distinct highlight color when overflowing, and thumb movement when scrolling down.
