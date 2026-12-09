# Plan: Echo English Keys by Keycode in Ex Command Line

1. In `crates/vee-editor/src/editor.rs` (`Editor::handle_key_input`):
   - Exclude `Mode::Command(CmdKind::Ex)` from `expects_literal_char` (keeping `CmdKind::SearchForward`, `CmdKind::SearchBackward`, and `CmdKind::HopPattern` literal so non-English text search still works).
   - Now any non-English key pressed in the `:` Ex command line is resolved through `keyboard::resolve_command_key` (Kitty `base_layout_key` for any layout + Cyrillic fallback), echoing English characters in `cmd_input` and executing Ex commands seamlessly.
2. Extend `e2e_layout_independent_keycode_commands_and_insert` in `crates/vee-editor/src/editor.rs` to verify:
   - Kitty CSI-u non-English keys and fallback Cyrillic keys echo English characters in `Mode::Command(CmdKind::Ex)` (e.g. `ц` -> `w`, `й` -> `q`, shifted keys like `!`) and execute `:w`.
   - Search mode (`/`) still preserves literal non-English characters.
3. Run `cargo test --workspace`, build release binary and run `./scripts/bench-vs-helix.sh`, mark task done in `TODO.md`, and commit with co-author.
