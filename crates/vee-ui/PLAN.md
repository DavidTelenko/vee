# Plan: Word-Boundary Soft Wrapping

1. `crates/vee-core/src/motion.rs`:
   - Add `pub fn wrap_line_row_starts(line: RopeSlice<'_>, wrap_width: usize) -> Vec<usize>` returning the char offsets of continuation visual rows for a line, breaking on whitespace boundaries whenever possible so words are never split mid-word unless a single word exceeds `wrap_width`.
   - Update `move_down_wrapped` and `move_up_wrapped` to use `wrap_line_row_starts` so visual-row `j`/`k`/arrow navigation matches word-wrapped rendering 1:1.
   - Add unit tests in `vee-core` for word-boundary wrapping and wrapped `j`/`k` navigation.
2. `crates/vee-ui/src/viewport.rs`:
   - In `render_buffer_in_rect`, when `wrap` is enabled and `line_vis_len > text_w`, compute `wrap_breaks = vee_core::motion::wrap_line_row_starts(line_slice, text_w)` (zero allocation for lines that fit within `text_w`) and break to the next visual row at each word-boundary break offset.
   - Add unit test `render_buffer_word_wraps_without_splitting_words` in `vee-ui` verifying full words move intact to the next row while words longer than `text_w` gracefully fall back to hard wrapping.
