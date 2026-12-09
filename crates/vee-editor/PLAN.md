# Plan: Layout-Independent Direct Keycode Input (Kitty Protocol + Fallback)

1. Create `crates/vee-editor/src/keyboard.rs`:
   - Define `KeyInput { event: KeyEvent, base_code: Option<KeyCode> }` (with `From<KeyEvent>`).
   - Implement Kitty Keyboard Protocol CSI-u parser (`parse_kitty_csi_u`) that preserves the 3rd `base_layout_key` codepoint field (`CSI key:shifted:base ; mods:event_type ; text u`), which `crossterm 0.29` currently drops.
   - Implement `resolve_command_key(input: KeyInput) -> KeyEvent`:
     - Uses `base_code` (shifted via `shift_us_qwerty` when `SHIFT` is held) so commands/motions work on ANY keyboard layout (Ukrainian, Russian, Greek, Hebrew, Arabic, German, French, etc.) without per-language mapping tables.
     - Falls back to a compact Cyrillic (Ukrainian/Russian ЙЦУКЕН -> US-QWERTY) table for non-Kitty terminals (e.g. tmux/SSH/xterm).
   - Implement `parse_next_terminal_key(buf: &mut Vec<u8>) -> Option<KeyInput>` to parse CSI-u, CSI special keys, SS3, Alt+key, Ctrl+key, and UTF-8 sequences from stdin when Kitty keyboard enhancement is active.
2. In `crates/vee-editor/src/editor.rs`:
   - Add `Editor::handle_key_input(&mut self, input: KeyInput)` that resolves command/motion keys via `resolve_command_key` in Normal/Visual/Operator/Confirm modes (and for Ctrl/Alt combos in Insert/Command/Finder), while preserving literal typed characters in Insert/Replace/Command/Finder and `f`/`F`/`t`/`T`/`r` char-target pending states.
   - Route `Editor::handle_key(&mut self, key: KeyEvent)` through `handle_key_input`.
3. In `src/main.rs`:
   - Detect Kitty keyboard enhancement support on startup; when supported, push `DISAMBIGUATE_ESCAPE_CODES | REPORT_ALTERNATE_KEYS | REPORT_ALL_KEYS_AS_ESCAPE_CODES` (`CSI > 13 u`) and pop (`CSI < u`) on `TerminalGuard::drop`, reading stdin through `parse_next_terminal_key` (falling back to `crossterm::event::read()` on non-Kitty terminals).
4. Add unit tests in `keyboard.rs` and E2E test `e2e_layout_independent_keycode_commands_and_insert` in `editor.rs`.
5. Run workspace tests and Helix benchmark, mark item done in `TODO.md`, and commit with co-author.
