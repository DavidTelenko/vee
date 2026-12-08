# Plan: Hide Line Numbers in Finder Results (Configurable)

1. In `crates/vee-ui/src/viewport.rs`:
   - Add `pub show_line_numbers: bool` (default `false`) to `FinderLayout`.
   - In `render_overlay` for `Overlay::Finder`, only render the preview pane line-number gutter when `layout.show_line_numbers` is `true`.
2. In `crates/vee-editor/src/config.rs` and `runtime/config.toml`:
   - Add `pub show_line_numbers: bool` (default `false`) to `FinderConfig` (`[finder]`).
3. In `crates/vee-editor/src/editor.rs`:
   - Omit line-number prefixes in `PickerKind::CurrentBuffer` and `PickerKind::LiveGrep` results when `!self.config.finder.show_line_numbers`.
4. Add unit tests verifying line numbers are hidden by default in finder results/preview and shown when `show_line_numbers = true`.
