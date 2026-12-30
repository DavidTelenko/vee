# Plan: LSP `textDocument/documentColor` Inline Color Preview

## Goal
Support LSP `textDocument/documentColor` to display inline color previews via virtual text (plus optional background/foreground styles), configurable via TOML under `[lsp.document_color]`.

## Design
1. **`vee-core` (`buffer.rs`, `lib.rs`)**:
   - Add `DocumentColor { line, col, end_line, end_col, r, g, b, a }` (0-based char columns) and `Buffer::document_colors: Vec<DocumentColor>`.
2. **`vee-lsp` (`lib.rs`)**:
   - Add `LspDocumentColor` (UTF-16 columns + RGBA u8) and `LspEvent::DocumentColors`.
   - Advertise `textDocument.colorProvider` during `initialize` and record server `capabilities.colorProvider` in `LspClient::color_provider`.
   - Add `LspClient::supports_document_color()` and `LspClient::document_colors(path)` + `parse_document_colors()`.
3. **`vee-ui` (`viewport.rs`, `lib.rs`)**:
   - Add `DocumentColorStyle` (`Virtual`, `Background`, `Foreground`) and `DocumentColorOptions { enabled, style, symbol }`, wired into `ViewportOptions`.
   - Render `buf.document_colors` in `render_buffer_in_rect`:
     - `Virtual`: emit inline virtual swatch (`symbol`) before `(line, col)` in the color's alpha-blended RGB foreground without mutating buffer text, keeping cursor screen coordinates, hop hints, horizontal scroll, and wrapping aligned.
     - `Background`: highlight the color token span with color RGB background and luminance-contrasting foreground.
     - `Foreground`: highlight the color token span with color RGB foreground.
4. **`vee-editor` (`config/mod.rs`, `editor/mod.rs`, `editor/buffers.rs`, `editor/render.rs`, `features/lsp.rs`)**:
   - Add `DocumentColorConfig` under `LspConfig` (`[lsp.document_color]` or boolean shorthand), synced into `defaults/config/lsp.toml` and `~/.config/vee/config/lsp.toml`.
   - Add `lsp_document_colors` per-server store, `spawn_document_colors`, `rebuild_buffer_document_colors`, UTF-16 -> char column conversion in `poll_lsp_events`, and cleanup on buffer purge, server teardown, and config reload.
5. **Tests**:
   - `vee-lsp` unit tests for `textDocument/documentColor` parsing and capability detection.
   - `vee-ui` unit tests for virtual/background/foreground rendering, cursor alignment, alpha blending, and disabled toggle.
   - `vee-editor` E2E test with mock LSP server covering `didOpen`, `didChange`, TOML configuration, virtual text rendering, and verifying buffer rope text is never modified.
