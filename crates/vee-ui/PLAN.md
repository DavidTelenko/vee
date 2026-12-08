# Plan: Configurable Insert-Mode Line Cursor (Neovim `guicursor`-style)

1. Add `CursorShape` (`Block`, `Bar`, `Underline`, `BlinkingBlock`, `BlinkingBar`, `BlinkingUnderline`) and `CursorShapeConfig` (`[cursor]` in `config.toml`) to `crates/vee-editor/src/config.rs`, defaulting to `normal = "block"`, `insert = "bar"`, `visual = "block"`, `replace = "underline"`, `command = "bar"`.
2. Add `cursor_is_block: bool` to `ViewportOptions` in `crates/vee-ui/src/viewport.rs` so that when the active mode uses a bar/underline terminal cursor (e.g. Insert mode), the primary cursor cell is NOT painted as a solid block (while secondary multicursors remain highlighted).
3. Add `Editor::desired_cursor_shape(&self) -> CursorShape` in `crates/vee-editor/src/editor.rs`, and update `crates/vee-editor/src/main.rs` to apply `crossterm::cursor::SetCursorStyle`, `MoveTo`, and `Show` for the active cursor (and restore `DefaultUserShape` on exit).
4. Document `[cursor]` in `runtime/config.toml` and add unit tests for cursor shape parsing and insert-mode rendering.
