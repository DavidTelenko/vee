# Plan: Fix Invisible Normal-Mode Cursor in `foot` Terminal

## Root Cause
In Normal (and Visual) mode, `vee` simultaneously:
1. Software-painted the primary cursor cell in `Surface` with `theme.cursor_primary` (e.g. Gruvbox `fg = #000000, bg = #ebdbb2` — the exact inverse of `ui.text` `fg = #ebdbb2, bg = #000000`).
2. Emitted the terminal's native hardware block cursor (`DECSCUSR` `SteadyBlock` + `MoveTo(cx, cy)` + `cursor::Show`) on that same cell.

In `foot` (whose default block cursor inverts the underlying cell's foreground and background colors), applying the hardware block cursor on top of an already-inverted cell double-inverts it back to normal text colors (`fg = #ebdbb2, bg = #000000`), making the cursor completely invisible.

Additionally, `Surface::flush` closed the DEC 2026 synchronized update (`?2026l`) while the cursor was hidden (`cursor::Hide`), and `src/main.rs` emitted `SetCursorStyle`, `MoveTo`, and `cursor::Show` afterwards in separate flushes.

## Steps
1. **Rely on the hardware terminal cursor for the primary cursor (`crates/vee-ui/src/viewport.rs`, `crates/vee-editor/src/editor.rs`)**:
   - Stop painting `theme.cursor_primary` onto the primary cursor cell in `render_buffer_in_rect` (normal chars, concealed oil prefix fallback, EOL/empty lines) and `render_cursor_popup`.
   - Remove the redundant `ViewportOptions::cursor_is_block` field and `render_cursor_popup`'s `paint_block_cursor` parameter.
   - Keep `theme.cursor_secondary` software painting for secondary multicursors (and preserve secondary cursor `fg` on listchars/indent guides).
   - Keep `Editor::desired_cursor_shape()` returning `CursorShape::Block` when unfocused so the terminal draws its native hollow block outline in all modes when unfocused.
2. **Atomic DEC 2026 frame + cursor flush (`crates/vee-ui/src/surface.rs`, `src/main.rs`)**:
   - Extract shared cell-diff writing in `Surface` and add `Surface::flush_with_cursor` so cell diffs, `SetCursorStyle`, `MoveTo`, and `cursor::Show`/`cursor::Hide` are committed inside a single `\x1b[?2026h ... \x1b[?2026l]` update and single `flush()`.
   - Wire `src/main.rs` to call `surface.flush_with_cursor(...)`.
3. **Tests & Benchmarks**:
   - Update `e2e_unfocused_window_clears_block_fill_for_empty_square_cursor` and add regression tests verifying primary cursor cells never paint `theme.cursor_primary` (Normal, Visual, empty line, focused cursor popup) while secondary cursors still paint `theme.cursor_secondary`.
   - Add unit tests in `crates/vee-ui/src/surface.rs` pinning atomic DEC 2026 `flush_with_cursor` behavior (cell diff + cursor, cursor-only move, hidden cursor, no-op frame).
   - Run full workspace tests and `vee-ui` Criterion benchmarks.
4. **Update `TODO.md`, commit with co-author, and send `notify-send`**.
