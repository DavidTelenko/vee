# Plan: Fix LSP `tsc` Pull Diagnostics, Language IDs, and Autoformat Fallback

## Root Causes
1. `tsc --lsp --stdio` (TypeScript 7.0 native compiler) uses LSP 3.17 pull diagnostics (`diagnosticProvider` + `textDocument/diagnostic`) instead of push diagnostics (`textDocument/publishDiagnostics`), so `vee` never received diagnostics from `tsc`.
2. `vee-editor` passed Tree-sitter language names directly as LSP `languageId` (e.g. `"tsx"` instead of `"typescriptreact"`, `"jsx"` instead of `"javascriptreact"`).
3. `window/logMessage` from `tsc` overwrote `Editor::status_message` with multi-line debug logs.
4. `Editor::dispatch_format_buffer` fell back to LSP `textDocument/formatting` even when a configured external formatter (e.g. `oxfmt`) ran and failed due to syntax errors, causing `tsc` to reformat broken files incorrectly on save.

## Changes
- `crates/vee-lsp/src/lib.rs`:
  - Advertise `textDocument.diagnostic` and `workspace.diagnostic.refreshSupport` capabilities in `initialize`, and record `capabilities.diagnosticProvider`.
  - Add `LspClient::supports_pull_diagnostics`, `LspClient::pull_diagnostics`, `PullDiagnosticsResult`, `LspEvent::DiagnosticRefresh`, and shared `parse_lsp_diagnostics`.
  - Handle `workspace/diagnostic/refresh` server requests and restrict `LspEvent::LogMessage` to `window/showMessage`.
- `crates/vee-editor/src/editor.rs`:
  - Map canonical language IDs + path extensions to LSP `languageId` via `lsp_language_id`.
  - Trigger non-blocking `textDocument/diagnostic` pulls on `didOpen`, `didChange`, `didSave`, and `DiagnosticRefresh` for servers advertising `diagnosticProvider`.
  - In `dispatch_format_buffer`, only fall back to LSP formatting when no external formatter is configured or its binary is `NotFound`; never fall back when an external formatter ran and failed.
- Tests: unit tests in `vee-lsp` and `vee-editor` pinning pull diagnostics, `workspace/diagnostic/refresh`, `lsp_language_id`, and no-LSP-fallback on external formatter error.
