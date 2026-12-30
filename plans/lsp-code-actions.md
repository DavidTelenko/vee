# LSP Code Action Support

## Root Causes

1. **Lossy diagnostic round-tripping broke `tsc` (and other strict LSP servers)**:
   - `parse_lsp_diagnostics` converted numeric LSP diagnostic codes (e.g. `tsc`'s `"code": 2304`) to strings (`"2304"`) and discarded `data`, `tags`, `codeDescription`, and `relatedInformation`.
   - `LspClient::code_actions` reconstructed JSON diagnostics with `"code": "2304"` (string instead of integer), causing `tsc --lsp --stdio` to ignore every diagnostic and return `[]`.
   - `Editor::lsp_code_actions` also passed merged `buf.diagnostics` from all servers (e.g. `vee-spell` + `tsc`) to every server instead of each server's own diagnostics.
2. **Incomplete LSP 3.17 code action capabilities & dynamic registration**:
   - Client capabilities omitted `dataSupport`, `disabledSupport`, `"command"` in `resolveSupport.properties`, `"source.fixAll"` in `codeActionKind.valueSet`, and dynamic capability registration handling (`client/registerCapability` / `client/unregisterCapability`).
   - `CodeActionContext` omitted `triggerKind: 1` (`Invoked`).
3. **Code action resolution, execution, and `WorkspaceEdit` edge cases**:
   - `execute_code_action_item` attempted `codeAction/resolve` on raw LSP `Command` objects, ignored `disabled` actions, and swallowed resolution errors.
   - `WorkspaceEdit` separated `file_edits` and `resource_ops` (applying edits before `Create` ops), matched open buffers with raw `==` instead of `paths_match`, and clamped out-of-range EOF lines in `utf16_col_to_char_offset` to the start of the last line.
   - `Mode::VisualLine` did not expand code action ranges to full lines, and sequential server requests added unnecessary latency.
4. **Source code actions & picker UX**:
   - Servers such as `tsc` only return `source.organizeImports` / `source.removeUnusedImports` / `source.sortImports` / `source.fixAll` when `context.only` requests `"source"`. No `:lsp action [kind]` command or `lsp_source_action` / `lsp_organize_imports` key actions existed.

## Plan

1. **`crates/vee-lsp`**:
   - Add `LspDiagnostic { diagnostic: Diagnostic, raw: Value }` and preserve verbatim server diagnostics across `publishDiagnostics` and `pull_diagnostics`.
   - Advertise full LSP 3.17 `codeAction` capabilities, store advertised `codeActionKinds`, and handle `client/registerCapability` / `client/unregisterCapability`.
   - Send verbatim per-server diagnostics and `triggerKind: 1` in `LspClient::code_actions`, with point/range/source diagnostic filtering and `code_action_matches_kinds` hierarchical prefix matching.
   - Track `is_command` and `disabled` on `CodeActionItem`; preserve ordered `WorkspaceEditOp`s in `WorkspaceEdit`.
2. **`crates/vee-editor`**:
   - Store per-server `Vec<LspDiagnostic>` and diagnostic buffer versions; refresh stale pull diagnostics before requesting code actions.
   - Request code actions concurrently across attached servers with per-server verbatim diagnostics, `VisualLine` full-line ranges, client-side `only_kinds` filtering, and preferred/disabled ordering.
   - Harden `execute_code_action_item`, `apply_workspace_edit` (ordered ops + `paths_match`), `utf16_col_to_char_offset` (EOF), and scrollable/server-attributed code action menu.
   - Add `:lsp action [kind...]` (with `codeActionKinds` completion), `KeyAction::LspSourceAction` (`<leader>cs`), and `KeyAction::LspOrganizeImports` in `defaults/config/keymaps.toml` and `~/.config/vee/config/keymaps.toml`.
3. **Verification**:
   - Add unit and E2E tests pinning integer diagnostic codes, `data` round-tripping, multi-server isolation, dynamic registration, `codeAction/resolve`, `disabled` actions, ordered `WorkspaceEdit` ops, `VisualLine`, and `:lsp action`.
   - Verify live against `tsc --lsp --stdio`, run `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `scripts/bench-vs-helix.sh`, and `cargo install --path .`.
