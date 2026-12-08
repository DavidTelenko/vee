# Plan: Implement Buffer Line Wrapping (`:set wrap` / `:set nowrap`)

1. Add `wrap: bool` (default `false`) to `EditorConfig` / `EditorOverrides` in `crates/vee-editor/src/config.rs` and `runtime/config.toml`.
2. Add `:set wrap`, `:set nowrap`, and `:set wrap!` in `crates/vee-editor/src/editor.rs`.
3. Add `wrap: bool` to `ViewportOptions` in `crates/vee-ui/src/viewport.rs` (disabled for Oil buffers per `oil.lua`), and update `render_buffer` to track `screen_row` independently from `line_idx`:
   - When `wrap == false`, keep exact 1-row-per-line fast path.
   - When `wrap == true`, wrap characters across continuation rows at `x >= w` (with blank gutter on continuation rows), keeping syntax highlighting, visual selection, multi-cursor rendering, and `primary_screen_pos` accurate.
4. Ensure vertical scrolling in `Editor::render` accounts for wrapped visual row heights so the primary cursor stays visible.
5. Add unit tests verifying wrapped rendering across multiple visual rows and `:set wrap` / `:set nowrap`.
