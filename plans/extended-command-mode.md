# Plan: Extended Command Mode (`q:`)

## Problem
Complex Ex commands (substitutions, long paths, shell commands) are tedious to edit in a single-line command prompt. Users want `q:` to open a bottom split buffer with full Vim motions and execute the command by saving (`:w`).

## Fix
1. **`crates/vee-core/src/buffer.rs`**: Add `BufferKind::CommandWindow` (`display_name()` -> `"[Command Line]"`).
2. **`crates/vee-editor/src/editor.rs`**:
   - Add `Pending::Q` (Normal `q` -> `Pending::Q`, `q:` -> `open_command_window(None)`), plus `<C-f>` in `CmdKind::Ex` to transition into the command window with the current `cmd_input`.
   - Store `cmdwin_origin: Option<(WindowId, BufferId)>`.
   - `open_command_window`: creates an editable `BufferKind::CommandWindow` pre-populated with `cmd_history` + bottom input line, opens a full-width bottom split (`split_root(Horizontal, After, buf_id, 0.25)`), and focuses it.
   - `<Esc>` strictly returns to Normal mode inside the command window (never closes the split).
   - Saving (`:w` / `:wq` in `save_active_buffer_with`): captures the current cursor line, closes the split, removes the temporary buffer, restores focus to `origin_win` / `origin_buf`, and executes the command via `execute_ex_command`.
   - `:q` / `:q!` closes the split and removes the temporary buffer without executing.
3. **`crates/vee-editor/src/which_key.rs`**: Add `Pending::Q` guide (`:` -> `"Extended command window"`).

## Tests
- `e2e_extended_command_mode_q_colon`: verifies `q:` opens bottom split with history, full motions + Insert mode work, `<Esc>` only exits to Normal mode without closing split, `:w` executes the current line on the original buffer and closes the split, and `:q` cancels without executing.
