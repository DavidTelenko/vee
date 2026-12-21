# Plan: Implement `:<number>` Ex Command (Go to Line)

## Goal
Support Vim-style `:<number>` (and `:$`) in Ex command mode to jump directly to 1-based line `<number>`, placing the cursor on the line's first non-blank character (respecting Oil concealed prefixes) and recording the origin in the cross-buffer jumplist.

## Changes
1. **`crates/vee-editor/src/editor.rs`**:
   - Add `Editor::goto_line_number(&mut self, one_based: usize)` recording the origin jump, clamping `one_based` to `1..=line_count`, and moving cursors to `motion::line_first_non_blank` (or past Oil's concealed ID prefix).
   - Handle `:<number>` (all ASCII digits) and `:$` early in `Editor::execute_ex_command`.
   - Add E2E test pinning `:1`, `:3` (first non-blank), `:0` clamp, out-of-bounds clamp, `:$`, interactive `:2<CR>`, and `Alt+o` jumplist return.
