# Plan: Optimize Finder Cursor Movement Performance

1. In `crates/vee-editor/src/editor.rs`:
   - Split `update_finder_results()` into query-driven `update_finder_results()` and selection-only `update_finder_selection()`.
   - Call `update_finder_selection()` on `Up`/`Down`/`Ctrl-n`/`Ctrl-p`/`Ctrl-j`/`Ctrl-k` so cursor movement never re-runs `fff.find_files`, `fff.live_grep_with_mode`, or `filter_items`, and never re-allocates `results: Vec<FinderResultItem>` (updating `Overlay::Finder` in place).
   - Replace the single-entry `cached_preview` with a bounded `HashMap` preview cache (up to 64 entries) in `FinderSession` so moving back and forth across files skips disk I/O and Tree-sitter re-parsing completely.
2. In `crates/vee-syntax/src/lib.rs`:
   - Use zero-copy `Cow<str>` from `RopeSlice::as_str()` in `eval_general_predicates` and add zero-allocation fast-paths for the hot `nvim-treesitter` `#lua-match?` patterns (`^[A-Z]`, `^[A-Z][A-Z%d_]*$`, etc.).
3. Re-run `cargo bench -p vee-editor --bench editor_bench -- finder_cursor_move` and compare before/after latencies.
