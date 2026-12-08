# Plan: Match `fff.nvim` Finder Visual Style

1. In `crates/vee-finder/src/lib.rs`:
   - Add `pub frecency: Option<(char, i32)>` to `PickerItem` and populate it in `FffEngine::find_files` using `fff-search`'s `modification_frecency_score`, `access_frecency_score`, and `total_frecency_score()` (`🔥` / `⭐` / `✨` / `•`).
2. In `crates/vee-ui/src/surface.rs`:
   - Treat `'\0'` cells as wide-character continuation cells in `Surface::flush` so 2-column emojis (`🔥`, `⭐`, `✨`) never misalign subsequent columns or overwrite borders.
3. In `crates/vee-ui/src/viewport.rs` and `runtime/themes/gruvbox.toml`:
   - Style `ui.finder.selected` as `{ fg = "light1", bg = "dark2" }` (subtle warm dark gray, non-bold, matching Gruvbox `Visual` / `fff.nvim`).
   - Add 1-cell horizontal margin inside the results box border around the selected row bar.
   - Render `fff.nvim`-style left git status sign bars (`┆` untracked, `┃` modified/staged/renamed, `▁` deleted) blended onto the row background.
   - Render devicons with seamless `st.bg` background (same `icon_style` on glyph + trailing space), basename bright + parent directory dimmed, and right-of-name frecency score (`🔥25`, `⭐16`) in `constant.numeric` purple.
   - Default `pointer` to `""` (still configurable in `[finder]`).
4. Update `crates/vee-editor/src/config.rs`, `crates/vee-editor/src/editor.rs`, `runtime/config.toml`, and unit tests.
