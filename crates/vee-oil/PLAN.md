# Plan: Oil `~` Set Current Directory as Root

1. Add `KeyAction::OilCd` (`"oil_cd"`, `"oil_set_root"`, `"oil_tcd"`) to `crates/vee-editor/src/keymap.rs`.
2. Add `Editor::set_workspace_root(&mut self, dir: PathBuf)` to update `workspace_root`, `git_root`, `git_branch`, reinitialize `fff` if active, and report the new root in `status_message`.
3. Bind `~` in `handle_oil_normal_key` (permitting `KeyModifiers::SHIFT` so shifted ASCII symbols match) and dispatch `KeyAction::OilCd`.
4. Update `show_oil_help()` and `runtime/config.toml` (`[keys.oil]`).
5. Add an E2E test verifying `~` updates `workspace_root` without modifying the oil buffer.
