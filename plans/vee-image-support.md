# Plan: Terminal Image Rendering Support (`vee-image`)

## Goal
Implement native terminal image rendering via a dedicated workspace crate `vee-image`, enabled only on terminals supporting the Kitty Graphics Protocol (e.g. Ghostty, Kitty, WezTerm, Konsole, including `tmux` passthrough when enabled), and support opening image files cleanly from Oil, Fuzzy Finder (including live image preview in supported terminals), `:e`, and CLI arguments.

## Design

### 1. New Crate: `crates/vee-image`
Pure-Rust, self-contained terminal image crate with zero C build dependencies:
- **`formats.rs`**:
  - `is_image_path(path: &Path) -> bool`: case-insensitive raster image extension detection (`png`, `jpg`, `jpeg`, `gif`, `webp`, `bmp`, `ico`, `tif`, `tiff`, `tga`, `pbm`, `pgm`, `ppm`, `pam`, `qoi`). Leaves `.svg` as an editable text file.
  - `ImageInfo { width, height, format_name, file_size }` + fast header-only `probe_image_info(path)`.
  - `PreparedImage` + `prepare_image(path)`: zero-reencode passthrough for native PNGs within dimension/size bounds (<= 2048px, <= 4 MiB); otherwise decodes, downscales if oversized, and encodes fast PNG (`f=100`) so transmission works reliably across local, SSH, AppImage, and container boundaries.
- **`terminal.rs`**:
  - `GraphicsProtocol` (`None`, `Kitty`), `TerminalCapabilities { protocol, in_tmux, terminal_name }`, `TerminalCellSize { cell_width_px, cell_height_px, cols, rows }`.
  - `detect_from_env(...)`: supports `VEE_IMAGE_PROTOCOL` override, disables on Zellij, detects `TMUX` passthrough requirement, and identifies Ghostty/Kitty/WezTerm/Konsole environment indicators.
  - `kitty_graphics_query_bytes(in_tmux)` + `parse_kitty_graphics_probe(resp)` + `resolve_capabilities(env_caps, probe)`: official Kitty graphics query (`i=31,s=1,v=1,a=q,t=d,f=24;AAAA`) paired with DA1 (`\x1b[c`) for fast, accurate capability detection without multi-second stalls.
  - `query_terminal_cell_size()`: Unix `TIOCGWINSZ` pixel geometry with 8×16 fallback.
  - `wrap_tmux_passthrough(seq)`: DCS `\x1bPtmux;...\x1b\\` escape doubling.
- **`layout.rs`**:
  - `CellRect { x, y, width, height }` and `fit_image_rect(img_w, img_h, area, cell, zoom)` preserving aspect ratio in physical pixels, supporting zoom (`0.25..=4.0`), clamped and centered inside `area`.
- **`kitty.rs`**:
  - Streaming `Write`-based Kitty Graphics Protocol encoders (`write_transmit_png` chunked at 4096 base64 bytes with `q=2`, `write_place_image` with `C=1,q=2`, `write_delete_placement`, `write_delete_image`, `write_delete_all`).
- **`manager.rs`**:
  - `ImagePlacementRequest { key, path, area, zoom }` and `ImageManager` with `(path, mtime)`-keyed LRU cache (bounded count & bytes), frame diffing (`sync_frame` writes 0 bytes when unchanged), invalidation on reload, and `clear_all` on exit.

### 2. Core Buffer & UI (`vee-core`, `vee-ui`)
- **`vee-core`**:
  - Add `BufferKind::Image(PathBuf)` and `SpecialBufferType::Image` (`modifiable: false, listed: true, reloadable: true, auto_save: false`).
  - Keep `BufferKind::file_path()` returning `None` for images so text-only subsystems (LSP, Tree-sitter, formatters, spell checker, text git diffs) never treat binary image files as source text; add `BufferKind::disk_path()` for path-aware navigation/cleanup.
- **`vee-ui`**:
  - Extend `Surface` with `flush_with_cursor_and_graphics(...)` so Kitty graphics sequences are emitted inside the same DEC 2026 synchronized frame (`?2026h`..`?2026l`) after cell diffs and before hardware cursor restoration.
  - Render `BufferKind::Image` buffers cleanly in `render_buffer_in_rect` (no line numbers, no signcolumn, no `~` tildes).
  - Add `BufferKind::Image` support to `lualine.rs` (filename + devicon).
  - Expose `finder_preview_inner_rect(w, h, layout)` in `viewport.rs` so Finder image previews align exactly inside the preview pane.

### 3. Finder, Editor & Binary Integration (`vee-finder`, `vee-editor`, `src/main.rs`)
- **`vee-finder`**:
  - Recognize raster image files in `load_preview_data` and show concise image metadata (`Image: PNG 1920×1080`, size) instead of generic binary notice.
- **`vee-editor`**:
  - Register `ImageSpecialBuffer` in `SpecialBufferRegistry` (`q` close, `+`/`=` zoom in, `_` zoom out, `0` reset zoom, `r` reload, `gx` open externally; leaves `-` untouched for Oil parent navigation).
  - Intercept `vee_image::is_image_path(&abs)` in `Editor::open_path` (which serves Oil `<CR>`/`l`/`<C-s>`/`<C-h>`, Fuzzy Finder `<CR>`, `:e`, `:split`, `:vsplit`, `gf`, and CLI args):
    - On supported terminals: open clean `BufferKind::Image` canvas and emit per-window `ImagePlacementRequest`s during `render()` (suppressed whenever modal/floating popups overlap so text popups remain readable), plus live Finder preview image placement when highlighting an image in Finder.
    - On unsupported terminals: open read-only `BufferKind::Image` info buffer displaying image metadata and explaining that Kitty graphics protocol (e.g. Ghostty, Kitty) is required; emit zero graphics escapes.
  - Support `-` (Oil parent selecting image), `gx` (external open), `r` / `:e!` (reload + invalidate cache), `:Buffers`, Oil deletion cleanup, and external mtime invalidation for `BufferKind::Image`.
  - Teach `keyboard::parse_next_terminal_event` to safely consume and discard stray APC/DCS responses.
- **`src/main.rs`**:
  - Batch Kitty keyboard + Kitty graphics + DA1 probes into a single fast startup probe in `TerminalGuard::enter()` (zero added benchmark latency).
  - Manage `ImageManager` in the render loop, update cell size on resize, flush graphics inside `Surface::flush_with_cursor_and_graphics`, and clear terminal images on `TerminalGuard::drop()`.

## Verification
- Unit tests in `vee-image` covering format detection, header probing, PNG passthrough & JPEG/WebP conversion, aspect-ratio layout & zoom math, env & probe capability resolution, tmux passthrough escaping, Kitty protocol framing/chunking, and `ImageManager` frame diffing/caching/unsupported no-op.
- Unit & e2e tests in `vee-ui`, `vee-finder`, and `vee-editor` covering `Surface::flush_with_cursor_and_graphics`, opening images from Oil and Fuzzy Finder (supported & unsupported terminals), split layouts, overlay suppression, Finder image preview placement, zoom/reload/close keybindings, `-` back to Oil, and `gx` target resolution.
- Run `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `scripts/bench-vs-helix.sh`, and `cargo install --path .`.
