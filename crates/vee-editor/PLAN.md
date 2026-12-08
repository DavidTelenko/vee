# Plan: Add Arrow Key Navigation in Insert Mode

1. In `crates/vee-editor/src/editor.rs` (`handle_insert_key`):
   - Handle `KeyCode::Left`, `KeyCode::Right`, `KeyCode::Up`, `KeyCode::Down`, `KeyCode::Home`, `KeyCode::End`.
   - Also handle `Ctrl+Left` / `Ctrl+Right` for word-wise navigation in insert mode.
   - Respect oil concealed prefixes via `move_all_cursors` / `clamp_oil_cursors`.
2. Add an E2E test verifying Left/Right/Up/Down/Home/End navigation while staying in Insert mode.
