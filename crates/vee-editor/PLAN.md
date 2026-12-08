# vee-editor Plan: On-Cursor Buffer Popups, LSP Hover Syntax Highlighting & Double-`K` Focus

## Goal
Implement floating "on cursor" buffer-backed popups for LSP hover (`K`), git hunk preview (`<leader>gp` / `<leader>hp`), and git line blame (`<leader>gb`):
1. Anchor the popup directly at the cursor's screen position (below cursor if space allows, else above, clamped within viewport) with rounded borders.
2. Automatically dismiss the popup and free its buffer as soon as the cursor moves (when unfocused), without swallowing the motion key.
3. Add syntax highlighting for LSP hover (Tree-sitter highlighting for fenced code blocks in any supported language + Markdown prose highlighting) and diff syntax highlighting for git hunk preview.
4. Pressing `K` twice enters (focuses) the LSP hover buffer so regular Vim motions (`h`/`j`/`k`/`l`, `w`/`b`/`e`, `gg`/`G`, `v`/`y`, `/`/`n`, etc.) navigate inside it; pressing `q`/`<Esc>`/`:q` closes it and returns to the parent buffer.

## Changes
- [x] `crates/vee-ui/src/viewport.rs` & `crates/vee-ui/src/lib.rs`:
  - Add `cursor_popup_rect` and `render_cursor_popup` rendering a buffer-backed floating window anchored at `(anchor_x, anchor_y)` with rounded border, `HighlightSpan` syntax highlighting, visual selection, scrolling, and cursor rendering when focused.
- [x] `crates/vee-editor/src/editor.rs`:
  - Add `CursorPopupKind` (`LspHover`, `GitHunkPreview`, `GitBlameLine`) and `CursorPopupState` (`kind`, `title`, `buffer_id`, `parent_buffer`, `parent_cursor`, `focused`, `border`).
  - Add `open_cursor_popup`, `focus_cursor_popup`, `dismiss_cursor_popup`, and `highlight_lsp_hover` (Tree-sitter fenced code block + Markdown prose highlighting).
  - Update `lsp_hover`: first `K` opens syntax-highlighted cursor popup; second `K` focuses the hover buffer (`active_buffer = popup.buffer_id`) for native Vim navigation.
  - Update `git_preview_current_hunk` (with `highlight_git_diff`) and `git_blame_current_line` to use cursor popups.
  - Auto-dismiss unfocused cursor popups in `handle_key` whenever the cursor moves, active buffer changes, or mode leaves Normal; allow `q`/`<Esc>`/`:q` to close focused cursor popups cleanly.
  - Update `Editor::render` to keep the parent window showing `parent_buffer` while `popup.focused`, scroll the popup buffer, and render the cursor popup anchored at the parent cursor position.
- [x] Tests & Benchmarks:
  - E2E tests in `editor.rs`:
    - `e2e_cursor_popup_preview_hunk_anchors_on_cursor_and_dismisses_on_move`
    - `e2e_lsp_hover_cursor_popup_syntax_highlighting_and_double_k_focus`
  - Full workspace test suite passing (`cargo test --workspace`) and benchmarked against Helix (`./scripts/bench-vs-helix.sh`: 1k: 0.62x, 10k: 0.10x, 50k: 0.17x).
