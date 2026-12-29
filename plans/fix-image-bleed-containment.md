# Plan: Contain Rendered Images to Vee Buffers (Prevent Tab/Pane Bleed)

## Problem
Images rendered in `vee` using classic Kitty Graphics Protocol placements (`a=p` at screen coordinates, forwarded via tmux DCS passthrough with `ESC 7 / CUP / ESC 8`) bypass multiplexer and cell-grid boundaries:
- Inside `tmux` (e.g. Ghostty + tmux), switching tmux windows (tabs), splitting/zooming panes, or opening tmux popups leaves the classic Kitty image pinned on the outer terminal screen, bleeding onto other tabs and panes.
- Multiple `vee` instances share the same hardcoded `FIRST_KITTY_IMAGE_ID = 100`, colliding in the outer terminal's image table, and `TerminalGuard::drop` emitted global `a=d,d=a`, wiping images from unrelated panes.
- On `FocusLost`, classic placements were not hidden, allowing fallback terminals (WezTerm, Konsole) to bleed across focus switches.

## Solution
1. **Kitty Unicode Placeholders (`U=1` + `U+10EEEE`) for Ghostty & Kitty (direct and in `tmux`)**:
   - Extend `TerminalCapabilities` with `unicode_placeholders: bool` (enabled for Ghostty and Kitty, direct or in `tmux`; disabled for WezTerm/Konsole classic fallback).
   - Add `write_virtual_placement` (`a=p,U=1,i=...,p=...,c=...,r=...,C=1,q=2`) to `vee-image::kitty` so virtual placements never draw directly onto the outer terminal.
   - Integrate lazily-allocated `ImagePlaceholderCell` tracking into `vee-ui::Surface` (zero allocation/overhead for text-only rendering): stamp `U+10EEEE` + Kitty row/column combining diacritics with 24-bit RGB foreground (`kitty_id`) and underline color (`placement_id`, SGR `58:2::r:g:b`) directly into `Surface`'s diffed cell grid.
   - Because placeholders live in the terminal/tmux cell grid, switching tmux tabs, tmux panes/popups, Ghostty tabs, or vee buffers/overlays automatically hides, clips, or restores images with zero bleeding.
   - Emit virtual placement APCs *before* cell diffs so the terminal already has the image and virtual placement registered before `U+10EEEE` cells arrive.
2. **Process-Isolated Image IDs & Safe Cleanup**:
   - Namespace `ImageManager` `kitty_id`s with a 10-bit PID tag in bits `14..24` + 14-bit local ID in bits `0..14` (always non-zero 24-bit `0x004001..=0xFFFFFF`).
   - Use uppercase `d=I` in `write_delete_image` so evicted/invalidated/exiting images free terminal memory.
   - Delete only this instance's transmitted `kitty_id`s on `clear_all`/exit instead of global `a=d,d=a`.
3. **Classic Fallback Containment**:
   - Add `ImageManager::set_hidden(bool)` so classic-mode terminals (`!unicode_placeholders`) hide visible placements immediately on `FocusLost` (keeping image data cached) and restore them on `FocusGained`.

## Verification
- Unit tests in `vee-image` for `unicode_placeholders` capability detection, `write_virtual_placement`, PID-namespaced 24-bit IDs, per-instance `d=I` cleanup, and `FocusLost` hiding/restoring in classic mode.
- Unit tests in `vee-ui` for `Surface` placeholder rendering (`U+10EEEE` + diacritics + fg + SGR `58:2::r:g:b`), SGR `59` reset on exit, diffing back to normal cells/spaces when placeholders disappear, pre-cell graphics flush ordering, and zero overhead when unused.
- Full workspace tests, Clippy with `-D warnings`, `cargo fmt --check`, and benchmark check.
