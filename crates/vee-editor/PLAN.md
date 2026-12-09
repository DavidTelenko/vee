# Plan: `nvim-autopairs` Plugin with Smart Enter & Tree-sitter Block Indentation

1. Tree-sitter context helpers (`crates/vee-syntax/src/lib.rs`):
   - Add `SyntaxState::is_in_string_or_comment(&self, byte_pos: usize) -> bool`.
   - Add `SyntaxState::enclosing_block_start_row(&self, byte_pos: usize) -> Option<usize>` returning the start row of the innermost enclosing Tree-sitter block/container node (e.g. `block`, `compound_statement`, `statement_block`, `declaration_list`, `field_declaration_list`, `match_block`, `suite`, `table_constructor`, `object`, `array`, `arguments`, `parameters`, `function_definition`, `if_statement`, `for_statement`, `while_statement`, etc.), returning `None` when inside a string or comment.
2. Configuration (`crates/vee-editor/src/config.rs` & `runtime/config/plugins.toml`):
   - Add `AutopairsConfig` under `[autopairs]` (`enabled`, `map_cr`, `map_bs`, `enable_moveright`, `enable_check_bracket_line`, `enable_bracket_in_quote`, `check_ts`, `cmp_confirm_parens`, `disable_in_oil`).
3. Autopairs Engine (`crates/vee-editor/src/autopairs.rs`, exported from `crates/vee-editor/src/lib.rs`):
   - Implement `detect_indent_unit(rope, default_tab_size)` to detect tabs vs N-space indentation from the current buffer's formatting in O(1) bounded lines.
   - Implement bracket/quote auto-closing (`()`, `[]`, `{}`, `""`, `''`, `` `` ``), moveright skip-over, `enable_check_bracket_line`, escaped/alnum quote guards, and `<BS>` pair deletion.
   - Implement smart `<CR>` (`plan_enter`) for both matching bracket pairs (`(|)`, `[|]`, `{|}`) and Tree-sitter block contexts / block openers, inserting the detected spaces or tabs spacer automatically and supporting simultaneous multi-cursor edits.
4. Editor Integration (`crates/vee-editor/src/editor.rs`):
   - Wire `autopairs` into `handle_insert_key` for `KeyCode::Char`, `KeyCode::Backspace`, and `KeyCode::Enter`.
   - Wire `cmp_confirm_parens` into `apply_cmp_item` for `Function`/`Method`/`Constructor` completions.
5. Add unit tests in `autopairs.rs` and E2E tests in `editor.rs`, run workspace tests, mark task done in `TODO.md`, and commit with co-author.
