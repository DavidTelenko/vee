# Plan: Smart Indentation for `o` Motion

1. Fix `SyntaxState::enclosing_block_start_row` in `crates/vee-syntax/src/lib.rs` so a cursor sitting at or after a complete closing delimiter (`byte_pos >= node.end_byte() && !node.has_error()`) is not treated as still inside that closed block (e.g. pressing `o` or `<CR>` after `}` or `fn main() {}`).
2. Extract a shared `Editor::insert_newline_at_cursors(&mut self, label: &str)` helper in `crates/vee-editor/src/editor.rs` encapsulating the `autopairs::plan_enter` smart-indent / block-opener / Tree-sitter / file-formatting (tabs vs spaces) logic with plain `"\n"` fallback (preserving Oil behavior when `autopairs_active()` is false).
3. Call `insert_newline_at_cursors` from both Insert-mode `KeyCode::Enter` and Normal-mode `KeyCode::Char('o')` (after moving cursors to EOL).
4. Add unit/E2E tests covering `o` on:
   - block-opener lines (`fn main() {`, `if true {`, `def other():`) in 4-space, 2-space, and tab-indented files,
   - indented body lines (preserving current indent),
   - closed-block lines (`}`, `fn main() {}`) without over-indenting,
   - multi-cursor `o` across different indentation contexts,
   - Oil buffer (no unwanted indentation).
5. Run `cargo test --workspace`, build release binary, benchmark against Helix (`./scripts/bench-vs-helix.sh`), mark task done in `TODO.md`, and commit with co-author.
