# Plan: Disable Oil `h`/`l` Open/Close in Multicursor and Visual Modes

1. In `crates/vee-editor/src/editor.rs`:
   - In `lookup_custom_keymap`: when in an Oil buffer with multiple cursors (`self.active().cursors.len() > 1`), bypass `[keys.oil]` lookup for bare `h` and `l` so custom Oil mappings (`l = "oil_select"`, `h = "oil_parent"`) fall back to default horizontal motions.
   - In `handle_oil_normal_key`: when `self.active().cursors.len() > 1`, return `false` for `KeyCode::Char('l')` and `KeyCode::Char('h')` so they fall back to default Normal-mode `h`/`l` motions across all cursors (while `<CR>` and `-` continue to open/go-to-parent).
   - Verify Visual mode (`v` / `V` / `<C-v>`) already bypasses Oil `h`/`l` navigation and uses default motions.
2. Add E2E test `e2e_oil_disables_hl_navigation_in_multicursor_and_visual_modes` testing both default and custom `[keys.oil]` configs in multicursor mode and Visual mode, plus verifying single-cursor Normal mode `h`/`l` still navigates.
3. Run workspace tests and Helix benchmark, mark item done in `TODO.md`, and commit with co-author.
