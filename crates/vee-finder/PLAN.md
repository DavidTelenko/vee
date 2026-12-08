# Plan: Syntax Highlighting & Optimization for FFF Search Preview Buffer

1. In `crates/vee-finder/src/lib.rs`, add `PreviewData` and `load_preview_data(item, max_lines)`:
   - Stream lines using `BufReader` and stop reading immediately after `start + max_lines` lines (avoiding full-file reads on large files).
   - Return raw source lines plus `start_line: Option<usize>` instead of baking line-number prefixes into source text (so Tree-sitter parses clean code).
2. In `crates/vee-ui/src/viewport.rs`:
   - Add `preview_start_line: Option<usize>` and `preview_highlights: Vec<HighlightSpan>` to `Overlay::Finder`.
   - Render line-number gutters separately in `theme.line_number`, and sweep `preview_highlights` in O(N) to apply syntax foreground colors (preserving `theme.finder_selected.bg` on the matched line).
3. In `crates/vee-editor/src/editor.rs` (`FinderSession` + `refresh_finder`):
   - Cache `(path, line, display)` -> highlighted `PreviewData` in `FinderSession` so unchanged selections incur zero I/O and zero re-parse.
   - Reuse per-language `SyntaxState` across preview switches to avoid recreating `tree_sitter::Parser`, and parse only the visible preview snippet (~50 lines).
4. Add unit tests verifying Rust syntax highlights in the finder preview and benchmark preview load + highlight latency.
