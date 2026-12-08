# Plan: Highlight `cs` Target Delimiters for `nvim-surround`

1. In `crates/vee-editor/src/editor.rs`:
   - Add `find_surround_spans(&self, target: char) -> Vec<vee_core::surround::SurroundSpan>` helper.
   - Store `spans: Vec<vee_core::surround::SurroundSpan>` inside `Pending::SurroundChangeRepl { spans, linewise }`.
   - When `Pending::SurroundChangeTarget` receives a target char, compute `spans`; if empty, exit early back to `Pending::None` (matching `nvim-surround`). Otherwise enter `Pending::SurroundChangeRepl { spans, linewise }`.
   - In `Editor::render()`, while in `Pending::SurroundChangeRepl { spans, .. }`, push `(span.open_start, span.open_end)` and `(span.close_start, span.close_end)` for each span into `ViewportOptions::highlight_ranges` so both delimiters are highlighted while awaiting the replacement char.
   - Update `apply_surround_change` to take the precomputed `spans` directly.
2. Add an E2E test verifying `cs` delimiter cells are highlighted with `theme.statusline_mode_visual` before the replacement char, cleared on replacement or `<Esc>`, and skipped when no enclosing pair is found.
