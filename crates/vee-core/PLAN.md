# Plan: Navigate Wrapped Lines Visually with hjkl

1. In `crates/vee-core/src/motion.rs`:
   - Add `move_down_wrapped` and `move_up_wrapped` that move across visual wrapped rows of width `wrap_width` (matching `gj`/`gk` behavior) while preserving `sticky_col` within the visual row.
2. In `crates/vee-editor/src/editor.rs`:
   - Track `last_viewport_text_width: usize` in `Editor` (updated in `Editor::render` to `text_w`).
   - Add `Editor::active_wrap_width(&self) -> Option<usize>` returning `Some(text_w)` when `self.config.wrap` is true (and not an Oil buffer).
   - Route `j`/`k` and Up/Down motions (Normal, Visual, Insert, and named actions) through `move_down_wrapped`/`move_up_wrapped` when `active_wrap_width()` is `Some(w)`.
3. Add unit tests in `vee-core` and an E2E test in `vee-editor` verifying `j`/`k` step across wrapped visual rows instead of skipping to the next logical line.
