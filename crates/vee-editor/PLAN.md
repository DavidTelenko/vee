# Plan: Fix Vertical and Horizontal Split Flickering

1. `crates/vee-editor/src/editor.rs`:
   - Fix `scrolloff` ceiling from `cfg_scrolloff.min(text_h / 2)` to `cfg_scrolloff.min(text_h.saturating_sub(1) / 2)` so top and bottom scrolloff margins never overlap on small/even-height splits (which caused 60fps `scroll_line` oscillation between `N` and `N+1`).
   - Aggregate visible line ranges across all windows sharing a `BufferId` before updating `highlight_cache`, preventing cache thrashing when two splits view the same buffer at different heights.
2. `crates/vee-ui/src/surface.rs`:
   - Return `Result<bool>` from `Surface::flush` indicating whether any cell actually changed.
   - Wrap non-empty flushes in DEC Synchronized Output (`\x1b[?2026h` ... `\x1b[?2026l`) + `cursor::Hide` so split frames update atomically with zero tearing.
3. `crates/vee-editor/src/main.rs`:
   - Only emit `cursor::MoveTo` / `cursor::Show` / `cursor::Hide` when `did_flush || cursor_pos != last_cursor_pos`, emitting 0 bytes when idle.
4. Add regression test `e2e_splits_do_not_flicker_across_consecutive_frames` covering horizontal (including Fugitive top split, even/odd heights) and vertical splits (including Undotree left split and wrapped lines).
