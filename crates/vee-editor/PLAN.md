# Plan: Fix `hop` Keybinding Conflict with `nvim-surround`

1. In `crates/vee-editor/src/editor.rs` (`handle_normal_key`):
   - Remove the erroneous `KeyCode::Char('s') if self.config.surround.enabled => { self.pending = Pending::SurroundVisual { linewise: false }; }` arm in Normal mode, which shadowed `KeyCode::Char('s') if self.config.hop.enabled => { self.pending = Pending::HopPrefix; }` when running with default config (without explicit `[keys.normal]` overrides).
   - Keep `s` -> `Pending::SurroundVisual` only in `handle_visual_key` (Visual mode).
2. Add an E2E test (`e2e_hop_works_with_default_config_and_surround_enabled`) using `EditorConfig::default()` verifying `sd`, `sf`, `sl`, and `s/` work in Normal mode alongside `nvim-surround`.
