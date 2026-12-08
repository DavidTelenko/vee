# Plan: Window Splits, Vim & User Keybindings, Left Undotree, Top Fugitive

1. `crates/vee-ui/src/viewport.rs` & `crates/vee-ui/src/lib.rs`:
   - Add `Rect { x, y, width, height }`, `render_buffer_in_rect`, `render_statusline_and_cmdline`, and `render_split_separator`.
   - Render each split pane clipped and offset to its `Rect`, drawing active cursor only in the focused window.
2. `crates/vee-editor/src/window.rs`:
   - Implement binary-tree `WindowTree` supporting horizontal/vertical splits (`Before`/`After`, active leaf or root), geometric directional focus (`h`/`j`/`k`/`l`), cycle (`w`/`W`), close (`c`/`q`), `:only` (`o`), equalize (`=`), resize (`+`/`-`/`>`/`<`), and swap (`x`/`r`).
3. `crates/vee-editor/src/keymap.rs`, `editor.rs`, `fugitive.rs`, `runtime/config.toml`:
   - Add window split/focus `KeyAction`s, `Pending::CtrlW` for Vim `<C-w>` commands, user keybindings (`gh`/`gj`/`gk`/`gl`, `<leader><CR>` -> `:only`, Oil `<C-s>`/`<C-h>`), and Ex commands (`:sp`/`:split`, `:vsp`/`:vsplit`, `:only`, `:close`, `:qa`, and split-aware `:q`).
   - Open Undotree (`<leader>u`) in a vertical split on the left (toggling closes the split).
   - Open Git Fugitive (`<leader>gg`, `:Git`) in a horizontal split on top (toggling closes the split).
   - Render all split windows + separators in `Editor::render` with per-window scroll and lazy viewport highlights.
4. Add unit and integration tests for window tree layout, keybindings, left-split undotree, and top-split fugitive.
