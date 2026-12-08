# Plan: Add Default Open Delay for Which-Key Popup

1. `crates/vee-editor/src/config.rs` & `runtime/config.toml`:
   - Change `WhichKeyConfig::default().delay_ms` from `0` to `200` (matching `which-key.nvim`'s default 200ms delay) and update `runtime/config.toml`.
2. `crates/vee-editor/src/editor.rs`:
   - Call `self.update_pending_timestamp()` on `LookupResult::Pending` and `LookupResult::Matched` in `Editor::handle_key` so custom `[keys.*]` prefixes also track `pending_since` and open after `delay_ms`.
3. Update `e2e_which_key_updates_live_as_keys_are_typed` (and `e2e_fugitive_push_and_which_key`) to verify the popup stays closed before `delay_ms`, opens once `delay_ms` has elapsed, updates live on sub-prefixes, resets on completion/cancel, and works for custom keymap prefixes.
