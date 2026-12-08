# Plan: Support Ctrl+Backspace (and Ctrl+H / Ctrl+W / Ctrl+U) in FFF Search Entry

1. In `crates/vee-editor/src/editor.rs` (`handle_finder_key`):
   - Handle `(CONTROL, Backspace)`, `(CONTROL, Char('h'))`, `(CONTROL, Char('w'))`, and `(ALT, Backspace)` by deleting the previous word backward from the finder prompt buffer.
   - Handle `(CONTROL, Char('u'))` to clear the prompt and `(CONTROL, Char('c'))` to close the finder.
   - Guard `KeyCode::Char(c)` so `CONTROL`/`ALT` combinations do not insert stray characters into the search entry.
2. Add an E2E unit test verifying `Ctrl+Backspace`, `Ctrl+H`, `Ctrl+W`, and `Ctrl+U` in the finder prompt.
