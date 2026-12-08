# Plan: Implement `nvim-surround` Functionality and Keybinding Configuration

1. In `crates/vee-core/src/surround.rs` (exported from `crates/vee-core/src/lib.rs`):
   - Implement `SurroundSpan`, `pair_for_add(ch)`, and `find_surrounding_pair(rope, pos, target, custom_aliases)` supporting:
     - Bracket pairs `( )`, `[ ]`, `{ }`, `< >` (opening bracket adds/strips 1 inner space, closing bracket does not)
     - Quotes `"`, `'`, `` ` `` and arbitrary symmetric characters
     - Built-in aliases (`b` -> `)`, `B` -> `}`, `r` -> `]`, `a` -> `>`, `q` -> quotes, `s` -> any pair) + custom user aliases (defaulting to `'j' => ['"', '\'', '`']` from the user's `surround.lua`)
     - Basic HTML/XML tag deletion/change (`t`)
   - Add unit tests in `vee-core`.
2. In `crates/vee-editor/src/keymap.rs` and `crates/vee-editor/src/config.rs`:
   - Add `SurroundConfig` (`[surround]` in `config.toml` with `enabled: bool` and `aliases: HashMap<char, Vec<char>>`, defaulting to `j = ['"', "'", '`']` matching `~/.configs/configs/nvim/lua/plugins/motions/surround.lua`).
   - Add `KeyAction` variants: `SurroundNormal`, `SurroundNormalCur`, `SurroundNormalLine`, `SurroundNormalCurLine`, `SurroundDelete`, `SurroundChange`, `SurroundChangeLine`, `SurroundVisual`, `SurroundVisualLine`, `SurroundInsert`, `SurroundInsertLine`.
3. In `crates/vee-editor/src/editor.rs`:
   - Add `Pending` states for surround operations (`SurroundAddMotion`, `SurroundAddTextObj`, `SurroundAddChar`, `SurroundDelete`, `SurroundChangeTarget`, `SurroundChangeRepl`, `SurroundVisual`, `SurroundInsert`, `InsertCtrlG`).
   - Support built-in defaults (`ys`/`yss`/`yS`/`ySS`/`ds`/`cs`/`cS` in Normal, `s`/`gS` in Visual, `<C-g>s`/`<C-g>S` in Insert) and `[keys.*]` custom keybindings, working simultaneously across multi-cursors.
4. In `runtime/config.toml`:
   - Add `[surround]` section and keybindings in `[keys.normal]`, `[keys.visual]`, `[keys.insert]` matching `~/.configs/configs/nvim/lua/plugins/motions/surround.lua`.
5. Add E2E tests covering `ysiw"`, `yss)`, `yS`, `ds"`, `ds(`, `dsj`, `cs"'`, `csj'`, visual `viws"`, and insert `<C-g>s)` + custom keybindings.
