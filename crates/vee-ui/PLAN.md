# Plan: Finder Devicons & Circle Pointer Symbol

1. In `crates/vee-ui/src/viewport.rs`:
   - Add `FinderResultItem { display: String, path: Option<String> }` and use it in `Overlay::Finder::results`.
   - Add `pointer: String` (default `"● "`) and `nerd_font: bool` (default `true`) to `FinderLayout`.
   - In `render_overlay` for `Overlay::Finder`, replace `"▶ "` with `layout.pointer` (neat circle `"● "` by default) and render each file item's Nerd Font devicon + color (from `icons::file_icon`) before the filename when `nerd_font` is enabled.
2. In `crates/vee-editor/src/config.rs`, `crates/vee-editor/src/editor.rs`, and `runtime/config.toml`:
   - Add configurable `pointer` to `[finder]` (default `"● "`).
   - Populate `FinderResultItem` with each `PickerItem`'s path and pass `config.editor.nerd_font` into `FinderLayout`.
3. Add unit tests verifying devicons and circle pointer rendering in finder results.
