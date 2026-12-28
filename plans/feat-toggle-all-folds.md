# Implement Toggle All Folds

## Problem
The editor supports `za` (`fold_toggle`), `zc` (`fold_close`), `zo` (`fold_open`), `zM` (`fold_close_all`), and `zR` (`fold_open_all`), but has no single action to toggle all folds open/closed.

## Plan
1. Add `KeyAction::FoldToggleAll` (`"fold_toggle_all"`) with which-key label `"Toggle all folds"` in `crates/vee-editor/src/config/keymap.rs`.
2. Add `Editor::toggle_all_folds(&mut self)` in `crates/vee-editor/src/editor/navigation.rs`: if any folds are closed, call `open_all_folds()`; otherwise call `close_all_folds()`.
3. Wire `KeyAction::FoldToggleAll => self.toggle_all_folds()` in `crates/vee-editor/src/editor/input.rs`.
4. Bind `zA = "fold_toggle_all"` and `zi = "fold_toggle_all"` in `defaults/config/keymaps.toml` (both `[keys.normal]` and `[keys.visual]`).
5. Add unit test verifying `zA` / `zi` closes all top-level folds when none are closed and opens all folds when any are closed.
