# Plan: Incremental Search Results While Typing (`/`, `?`)

1. In `crates/vee-editor/src/editor.rs`:
   - Add `search_origin: Option<(BufferId, CursorSet, usize, usize)>` and `incsearch_matches: Vec<(usize, usize)>` to `Editor`.
   - Save origin cursor & scroll position when entering `CmdKind::SearchForward` (`/`) or `CmdKind::SearchBackward` (`?`).
   - Implement `Editor::update_incsearch(&mut self, forward: bool)` invoked on every character insert, Backspace, or word-delete in search mode:
     - Computes all matches via `motion::find_all_occurrences`.
     - Highlights all live matches via `ViewportOptions::highlight_ranges`.
     - Moves cursor live to the nearest forward/backward match from the saved origin so the viewport previews it immediately.
   - On `Esc` (or deleting past empty), restore origin cursor & scroll and clear `incsearch_matches`.
   - On `Enter`, record the jump from origin, keep the matched cursor position, store `last_search`, and clear `incsearch_matches`.
2. Add an E2E test verifying live match highlighting, live cursor preview, `Esc` restoration, and `Enter` confirmation.
