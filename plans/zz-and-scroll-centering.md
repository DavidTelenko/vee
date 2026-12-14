# Plan: `zz` Motion and Half-Page Scroll Centering Option

## Problem
`vee` lacks the `zz` viewport-centering motion and hardcodes centering on `half_page_up` / `half_page_down` without a configuration toggle.

## Fix
1. **`crates/vee-editor/src/config.rs` & `runtime/config.toml`**: Add `center_on_half_page_scroll: bool` (default `true`) under `[editor]`.
2. **`crates/vee-editor/src/keymap.rs` & `runtime/config/keymaps.toml`**: Add `KeyAction::CenterCursor` (`"center_cursor"`) and bind `"zz"` in Normal and Visual modes.
3. **`crates/vee-editor/src/editor.rs`**:
   - Add `Pending::Z` handled in Normal and Visual modes (`zz` center, `zt` top, `zb` bottom).
   - Add `Editor::scroll_cursor_viewport(&mut self, align: i8)` (`0` = center, `-1` = top, `1` = bottom).
   - Update `Editor::half_page_scroll` to center when `self.config.center_on_half_page_scroll` is true, or scroll `buf.scroll_line` by `±half` (clamped) when false.
4. **`crates/vee-editor/src/which_key.rs`**: Add `Pending::Z` guide (`zz`, `zt`, `zb`).

## Tests
- `e2e_zz_and_half_page_scroll_centering_option`: verifies `zz`, `zt`, `zb`, and `half_page_down` / `half_page_up` with `center_on_half_page_scroll = true` vs `false`.
