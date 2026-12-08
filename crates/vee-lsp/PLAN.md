# vee-lsp Plan: Fix LSP Diagnostics Clearing on Save

## Problem
After fixing an error in a file and saving (`:w`), LSP diagnostics can remain stale and continue reporting the fixed error due to several protocol and editor synchronization gaps:
1. `LspClient::initialize` did not declare `textDocument.synchronization.didSave: true` or `textDocument.publishDiagnostics.versionSupport: true`.
2. `LspClient` did not respond to server-to-client JSON-RPC requests (`client/registerCapability`, `window/workDoneProgress/create`, `workspace/configuration`, `workspace/diagnostic/refresh`), which can stall servers like `rust-analyzer`.
3. `LspClient::did_save` never sent `text` even when the server requested `textDocumentSync.save.includeText`, and `workspace/didChangeWatchedFiles` was never sent on save.
4. `Editor::ensure_lsp_for_buffer` sent `didOpen` in the spawn task and then `ClientReady` sent a duplicate `didOpen`.
5. `Editor::resync_after_undo` and `:Undotree` jump never sent `textDocument/didChange`, leaving the server with stale buffer text when errors were fixed via undo/redo.
6. `LspEvent::Diagnostics` used strict `Path` equality without canonical fallback and ignored `PublishDiagnosticsParams.version`, risking path mismatches or stale diagnostic overwrites.

## Changes
- [x] `crates/vee-lsp/src/lib.rs`:
  - Advertise `synchronization.didSave`, `publishDiagnostics.versionSupport`, and `workspace.didChangeWatchedFiles.dynamicRegistration`.
  - Parse `textDocumentSync.save.includeText` from `InitializeResult`.
  - Respond to server-to-client JSON-RPC requests in the reader loop.
  - Add `version: Option<i64>` to `LspEvent::Diagnostics`.
  - Update `did_save(path, text: Option<&str>)` and add `did_change_watched_files(path, change_type)`.
- [x] `crates/vee-editor/src/editor.rs`:
  - Send `didOpen` once in `ClientReady` (avoiding duplicate `didOpen` and capturing edits made during startup).
  - Send `didChange` in `resync_after_undo` and `:Undotree` jump.
  - Send `did_save(&target, Some(&text))` and `did_change_watched_files(&target, 2)` in `save_active_buffer`.
  - Match diagnostic paths with canonical fallback and discard stale versioned diagnostics (`v < buf.version`).
- [x] Tests:
  - Mock LSP unit test in `vee-lsp` verifying server request replies, `didSave` with `includeText`, `didChangeWatchedFiles`, and empty `publishDiagnostics` clearing diagnostics.
  - Editor e2e test verifying fixing an error (both by editing and by undo) + `:w` clears `buf.diagnostics`, and stale-version diagnostics are ignored.
