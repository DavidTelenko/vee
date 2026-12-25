# Plan: Enable `gx` for Files in Oil Buffer

## Goal
Enable `gx` in Oil buffers to open the file or directory under cursor with the OS default handler (`start` on Windows, `open` on macOS, `xdg-open` on Linux), matching `oil.nvim`'s `actions.open_external`.

## Changes
- `crates/vee-editor/src/keymap.rs`:
  - Add `KeyAction::OpenExternal` (`"open_external"` / `"oil_open_external"`) with label `"Open externally"`.
- `crates/vee-editor/src/special_buffer.rs`:
  - Bind `"gx"` -> `KeyAction::OpenExternal` in `OilSpecialBuffer::new` so it integrates cleanly with Oil's `g` prefix and which-key.
- `crates/vee-editor/src/editor.rs`:
  - Dispatch `KeyAction::OpenExternal` to `open_target_externally()`.
  - Handle `BufferKind::Oil(_)` in `resolve_gx_target` via `oil_views.get(&active_buffer).path_at_line(&text, line_idx)` (supporting files with spaces, directories, and ignoring unsaved entries / virtual archive entries).
  - Document `gx` in `show_oil_help`.
  - Add unit tests pinning `gx` binding in `OilSpecialBuffer` and `resolve_gx_target` for oil files (including spaces), directories, and unsaved entries.
