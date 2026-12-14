# Plan: LSP Refactor Features (`rename`, `extract`, `inline`, `codeAction`)

## Problem
`vee` has no LSP refactoring support (`<leader>rn` prints a placeholder message; `vee-lsp` lacks `rename`, `prepareRename`, `codeAction`, `WorkspaceEdit`, and `workspace/applyEdit`).

## Fix
1. **`crates/vee-lsp/src/lib.rs`**:
   - Advertise `workspace.applyEdit`, `workspace.workspaceEdit` (`documentChanges`, `resourceOperations`), `textDocument.rename` (`prepareSupport: true`), and `textDocument.codeAction` (`codeActionLiteralSupport`, `isPreferredSupport`, `resolveSupport: ["edit"]`) in `initialize`.
   - Track server capabilities (`rename_provider`, `rename_prepare_provider`, `code_action_provider`, `code_action_resolve_provider`).
   - Add `LspTextEdit`, `ResourceOp`, `WorkspaceEdit` (parsing both `changes` and `documentChanges`), `PrepareRenameResult`, `CodeActionItem`, and `LspEvent::ApplyEdit`.
   - Implement `prepare_rename`, `rename`, `code_actions`, `resolve_code_action`, `execute_command`, and handle server-to-client `workspace/applyEdit`.
2. **`crates/vee-editor/src/keymap.rs`, `runtime/config/keymaps.toml`, `crates/vee-editor/src/which_key.rs`**:
   - Add `KeyAction::{LspRename, LspCodeAction, LspRefactorExtract, LspRefactorInline}` and bind `<leader>rn`, `<leader>re`, `<leader>ri`, `<leader>ca` (Normal & Visual).
3. **`crates/vee-editor/src/editor.rs`**:
   - Add `utf16_col_to_char_offset` and `apply_workspace_edit` (open buffers via `apply_tx_to_buffer`, unopened files loaded into buffers so multi-file refactors are undoable, plus `ResourceOp` create/rename/delete).
   - Add `CursorPopupKind::LspRename` (`open_lsp_rename_popup` / `lsp_rename_confirm`) for `<leader>rn` (pre-filled via `prepare_rename` or word under cursor in an editable floating buffer popup starting in Insert mode, supporting `<Esc>` -> Normal mode Vim motions, `<CR>` / `:w` confirm, and `<Esc>` / `q` / `:q` cancel).
   - Add `CodeActionMenuState` (reusing `Overlay::Popup`) for `<leader>re` (`refactor.extract`), `<leader>ri` (`refactor.inline`), and `<leader>ca` (all code actions), with instant apply when a single filtered refactor action is returned and `codeAction/resolve` + `workspace/executeCommand` support.
   - Handle `LspEvent::ApplyEdit` in `poll_lsp_events()`.

## Tests
- `vee-lsp` unit tests: `parse_workspace_edit` (`changes`, `documentChanges`, `resourceOperations`), `parse_code_actions`, `parse_prepare_rename`.
- `vee-editor` e2e tests: `e2e_lsp_workspace_edit_multifile_and_utf16_and_code_action_menu` verifying UTF-16 offset conversion, multi-file undoable `WorkspaceEdit`, `ResourceOp`, and interactive code-action picker selection.
