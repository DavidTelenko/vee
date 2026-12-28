# Fix Fuzzy Finder Instant Paste (Bracketed Paste)

## Problem
`TerminalGuard` did not enable terminal bracketed paste (`\x1b[?2004h` / `EnableBracketedPaste`), `parse_next_terminal_event` did not parse `\x1b[200~ ... \x1b[201~` sequences, and `main.rs` ignored `Event::Paste`. As a result, pasting into the fuzzy finder (or insert/command mode) streamed characters one by one and ran `update_finder_results()` synchronously on every character.

## Plan
1. Add `TerminalEvent::Paste(String)` and bracketed-paste parsing (`\x1b[200~ ... \x1b[201~`) to `crates/vee-editor/src/config/keyboard.rs`.
2. Enable `event::EnableBracketedPaste` in `TerminalGuard::enter()` and `event::DisableBracketedPaste` in `TerminalGuard::drop()` in `src/main.rs`.
3. Increase `poll_stdin_bytes` read size / drain loop so multi-kilobyte pastes arrive without truncation, and dispatch both `TerminalEvent::Paste` and `crossterm::event::Event::Paste` to `editor.handle_paste(text)`.
4. Implement `Editor::handle_paste(&mut self, text: String)` and `Editor::finder_paste(&mut self, text: &str)` so pasting into the fuzzy finder inserts the entire sanitized string into the prompt buffer in a single operation and updates results once. Also handle atomic single-transaction paste in Insert mode and single-shot paste in Command mode.
5. Add unit tests for bracketed-paste parsing (complete, split across chunks, UTF-8) and `Editor::handle_paste` in the fuzzy finder.
