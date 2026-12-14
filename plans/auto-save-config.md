# Plan: Auto-Save Option & Configuration

## Problem
`vee` has no auto-save capability or configuration.

## Fix
1. **`crates/vee-editor/src/config.rs` & `runtime/config.toml`**:
   - Add `AutoSaveMode` enum (`off`, `on_focus_lost`, `on_insert_leave`, `on_mode_change`, `on_buffer_switch`, `after_delay`) and `AutoSaveConfig { mode, delay_ms, format_on_auto_save }` under `[auto_save]`.
2. **`crates/vee-editor/src/editor.rs`**:
   - Track `last_edit_at: HashMap<BufferId, std::time::Instant>` updated in `apply_tx_to_buffer`.
   - Implement `Editor::auto_save_buffer(&mut self, id: BufferId) -> bool` with strict guards:
     - Only `BufferKind::File(path)` where `dirty && !readonly`.
     - Skips if `changed_on_disk_since_read(id)` or `self.prompt.is_some()`.
     - Writes file, calls `mark_saved()`, updates `buffer_mtimes`, refreshes git diff/signs, notifies LSP `didSave`, and optionally dispatches formatter if `format_on_auto_save && self.mode != Mode::Insert`.
   - Wire all 5 active triggers:
     - `OnFocusLost`: `set_terminal_focused(false)`
     - `OnInsertLeave`: `dispatch_builtin_key` when `prev_mode == Mode::Insert && self.mode != Mode::Insert`
     - `OnModeChange`: `dispatch_builtin_key` on any `self.mode != prev_mode`
     - `OnBufferSwitch`: `switch_buffer` before switching away from previous buffer
     - `AfterDelay`: `poll_lsp_events()` when `elapsed >= delay_ms`
   - Add `:set autosave=<mode>` / `:set autosave` / `:set noautosave` in `execute_ex_command`.

## Tests
- `e2e_auto_save_modes_and_safety_guards`: verifies config parsing of all enum variants, `on_mode_change`, `on_insert_leave`, `on_focus_lost`, `on_buffer_switch`, `after_delay`, and safety guards (does not auto-save Scratch/Oil or externally modified files).
