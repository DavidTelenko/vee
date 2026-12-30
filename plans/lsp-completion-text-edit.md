# LSP Completion `textEdit` Support (TypeScript Optional Chaining)

## Root Cause

When completing an optional-chaining member in TypeScript (e.g., `user.` or `user.na` where `user` is nullable/optional, or a nested optional property like `u.inner.`), `tsc --lsp --stdio` (and other TypeScript LSP servers) returns an LSP `CompletionItem` with:

- `label`: `"name?"`
- `filterText`: `".name"`
- `insertText`: `"?.name"`
- `textEdit`: `{ range: { start: <dot>, end: <cursor> }, newText: "?.name" }`

Previously:
1. `vee-lsp`'s `parse_completion_items` only parsed `label`, `detail`, `kind`, and `insertText`, ignoring `textEdit` (as well as `InsertReplaceEdit`, `CompletionList.itemDefaults.editRange`, `filterText`, and `additionalTextEdits`).
2. `vee-editor`'s `collect_lsp_source` always computed `replace_len = word_prefix.chars().count()`, which stopped at `.`. Confirming with `<Tab>` therefore kept the existing `.` and inserted `"?.name"` after it, producing `<value>.?.<completion>`.
3. `Editor::trigger_cmp` passed raw Rope char column instead of UTF-16 column to `LspClient::completion`.
4. `CmpState` tracked a single `active_len` and `prefix`, which would corrupt surrounding punctuation (like `.`) when cycling (`<Down>`/`<Up>`) or aborting (`<C-e>`) across items with differing replacement ranges.

## Plan

1. **`crates/vee-lsp`**:
   - Extend `LspCompletionItem` with `filter_text: Option<String>`, `text_edit: Option<LspTextEdit>`, and `additional_text_edits: Vec<LspTextEdit>`.
   - Parse `textEdit` (both `TextEdit` and `InsertReplaceEdit`), `CompletionList.itemDefaults.editRange` + `textEditText`, `filterText`, and `additionalTextEdits` in `parse_completion_items`.
2. **`crates/vee-editor`**:
   - Share `utf16_col_to_char_col` between `features/cmp.rs` and `features/lsp.rs`.
   - Pass UTF-16 column from `Editor::trigger_cmp` to `LspClient::completion`.
   - Honor `textEdit` ranges (`replace_len` before cursor, `replace_after` after cursor, `new_text`) and `filter_text` in `collect_lsp_source`.
   - Track `(original_before, original_after, active_before_len, active_after_len)` in `CmpState` with `preview_replacement` so mixed-range `<Down>`/`<Up>` cycling, `<C-e>` abort, and `<Tab>` confirm are lossless.
   - Replace `replace_cmp_text` with `replace_cmp_span` and apply `additional_text_edits` in `finish_cmp_confirm`.
3. **Verification**:
   - Add unit tests in `vee-lsp` and `vee-editor` (`cmp`) covering optional chaining (`user.` and `user.na`), bracket properties (`?.["foo-bar"]`), UTF-16 lines, `InsertReplaceEdit`, `itemDefaults.editRange`, `filterText`, and mixed-range `<Down>`/`<Up>`/`<C-e>`/`<Tab>` behavior.
   - Add an E2E mock-LSP test exercising TypeScript optional chaining completion via `<Tab>`, `<Down>`/`<Up>`, `<C-e>`, and `additionalTextEdits`.
   - Run `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `scripts/bench-vs-helix.sh`, and `cargo install --path .`.
