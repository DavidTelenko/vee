# Plan: Which-Key Live Keybinding Guide Popup (`which-key.nvim` Helix Preset)

1. `crates/vee-ui/src/viewport.rs` & `crates/vee-ui/src/lib.rs`:
   - Add `WhichKeyItem`, `WhichKeyPreset` (`Helix` bottom-right compact popup matching `which-key.lua`, `Classic` bottom multi-column popup), `WhichKeyPopup`, and `render_which_key`.
2. `crates/vee-editor/src/config.rs` & `runtime/config.toml`:
   - Add `[which_key]` (`enabled`, `delay_ms`, `preset`, `border`) to `EditorConfig`, defaulting to `enabled = true`, `delay_ms = 0`, `preset = "helix"`, `border = "rounded"`.
3. `crates/vee-editor/src/keymap.rs`:
   - Add `KeyCombo::display_label`, `KeyAction::description`, and `KeyTrie::children` so custom user prefix bindings from `config.toml` appear automatically in which-key.
4. `crates/vee-editor/src/which_key.rs` & `crates/vee-editor/src/editor.rs`:
   - Build live `WhichKeyPopup` entries from `Pending` states (`Leader`, `LeaderSearch`, `LeaderGit`, `LeaderRefactor`, `LeaderFile`, `G`, `CtrlW`, `BracketNext`, `BracketPrev`, `HopPrefix`, `Operator`, `OperatorTextObj`, `VisualTextObj`, `Surround*`, `Register`, `FugitivePrefix`) and `pending_custom_keys` in `KeyTrie`.
   - Track `pending_since` for optional `delay_ms` and render `render_which_key` in `Editor::render`.
5. Add unit & E2E tests verifying live updates as keys are typed (`<leader>` -> `<leader>g`, `<C-w>`, `g`, custom trie prefixes) and dismissal on completion / `<Esc>`.
