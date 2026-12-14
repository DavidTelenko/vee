# Plan: `cmp` Colorization, Icons, and `<type> <suggestion>` Layout

## Goal
Upgrade the inline `nvim-cmp` completion popup to match `nvim-cmp` + `lspkind.nvim` + `gruvbox.nvim`:
- Parse LSP `CompletionItemKind` (all 25 LSP 3.17 kinds) and `insertText` in `vee-lsp`.
- Assign every LSP entity kind and every non-LSP source (`Buffer`, `PathFile`, `PathDir`, `Cmdline`) its own Nerd Font icon (using `lspkind.nvim` default preset + `vee-ui::icons` devicons for path files) and semantic color (matching `gruvbox.nvim`'s `CmpItemKind*` highlight groups, resolved adaptively through `Theme`).
- Render completion rows with type/icon BEFORE the suggestion: `<icon> <type> <suggestion> [detail]`, with matched prefix highlighting (`CmpItemAbbrMatch`), full-row selection background, rounded borders, and dynamic width.

## Changes
1. **`crates/vee-lsp/src/lib.rs`**:
   - Add `LspCompletionKind` (all 25 LSP 3.17 kinds, `from_lsp_code(u64)`) and `LspCompletionItem { label, detail, kind, insert_text }`.
   - Update `LspClient::completion` to return `Result<Vec<LspCompletionItem>>`.
2. **`crates/vee-ui/src/viewport.rs` & `crates/vee-ui/src/lib.rs`**:
   - Add `CompletionKind` (all 25 LSP kinds + `Buffer`, `PathFile`, `PathDir`, `Cmdline`) with `.icon(label)`, `.label()`, and `.style(theme)` (theme-adaptive colors matching `gruvbox.nvim` `CmpItemKind*`).
   - Add `CompletionOverlayItem { label, detail, kind }` and update `Overlay::Completion` to carry `items: Vec<CompletionOverlayItem>` and `prefix: String`.
   - Render `Overlay::Completion` with `BorderStyle::Rounded`, dynamic width, aligned `<icon> <type> <suggestion> [detail]` columns, per-kind fg colors, matched-character highlighting in `<suggestion>`, and full-row `float_selected.bg` highlighting while preserving semantic foreground colors.
3. **`crates/vee-editor/src/cmp.rs` & `crates/vee-editor/src/editor.rs`**:
   - Store `kind: CompletionKind` on `CompletionItem` and `prefix: String` on `CmpState`.
   - Map `LspCompletionItem.kind` (defaulting to `Text` if omitted by server), `path` source (`PathDir` / `PathFile`), and `buffer` source (`Buffer`).
   - Update `to_overlay_items()` and `Overlay::Completion` construction in `Editor::render`.
   - Enhance `is_callable` in `apply_cmp_item` to also recognize `Function | Method | Constructor`.
4. **Tests**:
   - Unit tests in `vee-lsp` for parsing `CompletionItemKind` (all 25 codes) and `insertText`.
   - Unit tests in `vee-ui` verifying `<icon> <type> <suggestion>` order, distinct per-kind icons and foreground colors across LSP and non-LSP sources, matched prefix highlighting, and selected-row background fill.
   - Update/add tests in `vee-editor` (`cmp.rs` and `editor.rs`).
