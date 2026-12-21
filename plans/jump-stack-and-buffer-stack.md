# Plan: Fix Jump Stack & Buffer Stack (`Alt+o/i` & `Ctrl+o/i`)

## Root Cause
1. `Editor` maintained two separate jumplists:
   - `self.jumplist: Vec<(BufferId, usize)>` + `self.jump_index` (cross-buffer) was written in `record_buffer_switch` and `hop_jump_to` but **never read**.
   - `self.buffer_jumplists: HashMap<BufferId, (Vec<usize>, usize)>` (single-buffer only) was read by `jump_back()` / `jump_forward()`, so jumping across buffers (e.g. LSP `gd`) could never jump back to the origin buffer/position.
2. `lsp_goto_definition`, `gm` (`MatchBracket`), `jump_diagnostic`, `jump_git_hunk`, `quickfix_jump_to_index`, `grapple_open_tag`, `open_file_under_cursor` (`gf`), and same-buffer finder jumps did not consistently record the origin jump before moving (or risked recording intermediate positions in the target buffer).
3. `buffer_prev()` and `buffer_next()` updated `self.active_buffer` without syncing `self.windows.active_window_mut().buffer`, auto-saving (`OnBufferSwitch`), or refreshing clean Oil buffers.
4. Default keybindings and `keymaps.toml` had `Ctrl+o/i` bound to jump stack and `Alt+o/i` bound to buffer stack, opposite of the requested layout (`Ctrl+o/i` = buffer stack, `Alt+o/i` = cross-buffer jump stack).

## Steps
1. **Unify on a single cross-buffer jump stack (`crates/vee-editor/src/editor.rs`)**:
   - Remove redundant `buffer_jumplists`; use `self.jumplist: Vec<(BufferId, usize)>` + `self.jump_index: usize` (capped at 200 entries).
   - Implement `record_current_jump()`, `record_jump(buf_id, pos)`, `jump_back()`, and `jump_forward()` supporting intra-buffer and cross-buffer navigation without mutating `buffer_history`.
   - Extract `activate_buffer_without_history(id, refresh_oil)` and use it in `buffer_prev()`, `buffer_next()`, `jump_back()`, and `jump_forward()` so the active window, auto-save, git index check, and clean Oil refresh always stay in sync.
   - Deduplicate consecutive entries in `jumplist` and `buffer_history` inside `remove_buffer_state`.
2. **Record jumps at all jump-producing sites**:
   - `lsp_goto_definition` (same-file and cross-file), `open_file_under_cursor` (`gf`), finder selection, `quickfix_jump_to_index`, `grapple_open_tag`, `move_cursors_to_matching_bracket` (`%`/`gm`), `jump_diagnostic`, `jump_git_hunk`, `G`, `gg`, `{`, `}`, `half_page_scroll`, `search_next`, `hop_jump_to`, and `record_buffer_switch`.
   - Avoid recording intermediate cursor positions in destination buffers when switching buffer + jumping to a line/col.
3. **Update keybindings (`Ctrl+o/i` = buffer stack, `Alt+o/i` = jump stack)**:
   - Update Normal, Visual, VisualLine, Finder, and Popup handlers in `crates/vee-editor/src/editor.rs`.
   - Update `examples/config/config/keymaps.toml` and user `~/.configs/configs/vee/config/keymaps.toml`.
4. **Tests & Verification**:
   - Update existing navigation E2E tests and add E2E tests for cross-buffer jump stack (`Alt+o`/`Alt+i`), buffer stack (`Ctrl+o`/`Ctrl+i`), LSP/location jumps (same-file and cross-file), deleted buffer cleanup from both stacks, and independence of jump stack vs buffer stack.
   - Run `cargo test` and verify zero warnings.
