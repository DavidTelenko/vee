# Plan: Regular Command Buffer Navigation & History

## Problem
Command mode (`:`, `/`, `?`) only appends/pops at the end of `cmd_input` with no cursor position, no insert-mode-style navigation (`<Left>`, `<Right>`, `<A-h/l/b/w>`, `<C-Left/Right>`, `<Home>`, `<End>`, `<C-a>`, `<C-e>`, `<Delete>`, `<C-d>`, `<C-u>`, `<C-k>`), and no Ex command history recall.

## Fix
1. **`crates/vee-editor/src/editor.rs`**:
   - Add `pub cmd_cursor: usize`, `pub cmd_history: Vec<String>`, `cmd_history_idx: Option<usize>`, `cmd_history_draft: String` to `Editor`.
   - Add reusable cursor-aware cmdline helpers (`cmd_set_input`, `cmd_clear_input`, `cmd_byte_pos`, `cmd_insert_char`, `cmd_backspace`, `cmd_delete`, `cmd_move_word_back`, `cmd_move_word_forward`, `cmd_delete_word_back`, `cmd_delete_word_forward`, `cmd_history_step`).
   - Record executed non-empty Ex commands in `cmd_history` inside `execute_ex_command`.
   - Wire insert-mode-equivalent navigation and history stepping into `handle_command_key`.
   - Update `cmdline_cursor` in `Editor::render` to place the terminal cursor at `prefix_len + cmd_cursor`.
2. **`crates/vee-editor/src/fugitive.rs`**:
   - Sync `cmd_cursor` whenever `cmd_input` is prefilled or updated by completion suggestions.

## Tests
- `e2e_cmdline_navigation_and_history`: verifies cursor movement (`<Left>`, `<Right>`, `<A-h>`, `<A-l>`, `<A-b>`, `<A-w>`, `<Home>`, `<End>`, `<C-a>`, `<C-e>`), mid-line insertion, `<Backspace>` / `<Delete>` / `<C-h>` / `<C-d>` / `<C-u>` / `<C-k>`, rendered cursor column, and `<Up>`/`<Down>`/`<A-k>`/`<A-j>` Ex history recall.
