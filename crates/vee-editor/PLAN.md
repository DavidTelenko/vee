# Plan: Fix Invisible Cursor After `dap`

1. In `crates/vee-core/src/motion.rs`:
   - Add `paragraph_line_range(rope, pos, inner) -> Option<(usize, usize)>` using `effective_line_count(rope)` (so the phantom trailing empty line after a final `\n` is ignored) and matching Neovim's `ap` behavior (include leading blank lines when there are no trailing blank lines).
   - Update `paragraph_text_object` to delegate to `paragraph_line_range`.
2. In `crates/vee-editor/src/editor.rs`:
   - In `clamp_normal_cursors()` and `apply_linewise_line_ranges()`, clamp the cursor line to `effective_line_count(rope).saturating_sub(1)` so a cursor can never remain on the phantom trailing empty line after a final `\n` (which `render_buffer` does not render, returning `None` and hiding the terminal cursor).
   - In `apply_operator_text_object()`, route `'p'` (`ip`/`ap`) through `paragraph_line_range` + `apply_linewise_line_ranges` so `dap`/`yap`/`cap`/`dip` behave linewise like Neovim and never leave the cursor on an unrendered phantom line.
3. Add unit and render tests verifying `Editor::render` returns `Some((cx, cy))` after `dap`, `dip`, `dd` on the last paragraph/line of a buffer with a trailing newline.
