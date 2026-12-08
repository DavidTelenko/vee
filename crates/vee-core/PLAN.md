# Plan: Fix Trailing Newline Phantom Line Display

1. In `crates/vee-core/src/motion.rs`:
   - Add `pub fn effective_line_count(rope: &Rope) -> usize` which treats a trailing `\n` as the line terminator of the final line rather than an extra phantom empty line (matching Vim/Neovim).
   - Use `effective_line_count(rope)` in `move_down`, `move_word_forward`, `move_word_end`, `move_spider_forward`, and `move_spider_end` so cursor movement never enters the phantom empty line after a trailing `\n`.
2. In `crates/vee-core/src/buffer.rs`:
   - Update `Buffer::line_count(&self)` to delegate to `motion::effective_line_count(&self.rope)`.
   - Because `render_buffer` in `crates/vee-ui/src/viewport.rs` uses `buf.line_count()`, files ending in `\n` will no longer display a phantom blank line at EOF (rendering `~` instead).
3. In `crates/vee-editor/src/editor.rs`:
   - Use `buf.line_count()` in `join_lines` and operator line clamping so `J` and linewise operators don't operate on the phantom trailing empty line.
4. Add unit tests verifying `"a\nb\n"` has `line_count() == 2`, displays `~` on row 2, and `j` on line 2 stays on line 2.
