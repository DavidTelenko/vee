# Plan: Hide Invisible Symbol Highlight in Zen Mode

1. In `crates/vee-editor/src/config.rs` and `runtime/config.toml`:
   - Add `show_listchars: bool` (default `false`) to `ZenConfig`.
2. In `crates/vee-editor/src/editor.rs`:
   - Track `saved_listchars_enabled: bool` on `Editor`.
   - In `toggle_zen_mode()`, save `config.listchars.enabled` and set it to `config.zen.show_listchars` (`false` by default) when entering zen mode, and restore `saved_listchars_enabled` when exiting zen mode.
3. Add an E2E render test verifying space/tab/trail invisible symbols are hidden while zen mode is ON and shown when zen mode is OFF.
