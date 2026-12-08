# Plan: Multicursor Keybindings Matching User's `multicursors.lua`

1. Add `saved_multicursors: Option<(BufferId, CursorSet)>` to `Editor` so clearing cursors with `<Esc>` can be restored via `gV`.
2. Add multicursor operations to `crates/vee-editor/src/editor.rs`:
   - `multicursor_add_for_visual_selection()` (`ga` in Visual mode): places a cursor on every line spanned by the visual selection and switches to Normal mode.
   - `multicursor_restore()` (`gV`): restores previously cleared multicursors.
   - `multicursor_visual_insert(append: bool)` (`I` / `A` in Visual mode): enters Insert mode at the start or end of every visual selection / selected line.
   - `multicursor_cycle_primary(delta: isize)` (`<Left>` / `<Right>` when `is_multi()`).
   - `multicursor_delete_primary()` (`<leader>x` when `is_multi()`).
   - `multicursor_align()` (`<leader>a` when `is_multi()`): inserts spaces so all cursors align to the rightmost cursor column.
3. Wire the multicursor keymap layer in Normal & Visual modes (`<Up>`/`<Down>` add vertical cursor, `<Left>`/`<Right>` cycle primary, `<leader>x` delete cursor, `<leader>a` align cursors, `<Esc>` save & clear, `ga`, `gV`, `gA`, `]s`/`[s`/`]n`/`[n`, `I`/`A`).
4. Add corresponding `KeyAction`s in `crates/vee-editor/src/keymap.rs` and document them in `runtime/config.toml`.
5. Add an E2E test verifying `ga` on a multi-line visual selection, simultaneous typing, `<Esc>` + `gV` restore, `<leader>x` delete cursor, `<leader>a` align, and Visual `I`/`A`.
