# Plan: `:svg preview` Temporary Image Buffer Command

## Goal
Implement `:svg preview` (with optional `[path]` argument) to rasterize an SVG (from the active buffer's live contents or a file path) into a PNG and display it in a temporary `BufferKind::Image` buffer where `Alt+O` / `Alt+I`, zoom (`+`/`-`/`0`), reload (`r`/`:e!`), and Kitty Graphics Protocol rendering work normally, with automatic temp-file cleanup.

## Design
1. **`vee-image` (`Cargo.toml`, `formats.rs`, `lib.rs`)**:
   - Add pure-Rust `resvg` (`0.51`) to workspace and `vee-image`.
   - Add `is_svg_path`, `looks_like_svg`, `render_svg_to_png`, and `render_svg_to_png_file` with lazily cached system `fontdb`, aspect-preserving scaling (`MIN_SVG_PREVIEW_DIMENSION = 512` up to `MAX_ENCODED_DIMENSION = 2048`), and `resources_dir` support.
2. **`vee-editor` (`editor/mod.rs`, `editor/buffers.rs`, `editor/command.rs`, `editor/render.rs`, `features/git/fugitive.rs`)**:
   - Track `SvgPreviewSource` per preview `BufferId` (`temp_png_path`, `display_name`, `source_buffer`, `source_path`), deleting temp PNGs on `purge_buffer_metadata` and `Drop for Editor`.
   - Implement `Editor::preview_svg(arg)` reusing existing `BufferKind::Image` + `switch_buffer` so `Alt+O`/`Alt+I` buffer history, `ImageManager` Kitty/Unicode placeholder rendering, zoom, and unsupported-terminal fallback work seamlessly.
   - Re-render live source buffer/file on `reload_buffer` (`r` / `:e!`) or repeated `:svg preview`.
   - Register `:svg preview [path]` in `execute_ex_command` and Ex command-line autocomplete (`EX_COMMANDS` + `SVG_SUBCOMMANDS` + path completion).
3. **Tests**:
   - `vee-image` unit tests for SVG rasterization (small icon upscaling, large downscaling, invalid XML error, path/content detection).
   - `vee-editor` E2E tests verifying `:svg preview`, `Alt+O`/`Alt+I` navigation, live unsaved edits refresh, `r` reload, `:bd` temp file cleanup, non-SVG error handling, explicit path argument, and `:svg <Tab>` completion.
