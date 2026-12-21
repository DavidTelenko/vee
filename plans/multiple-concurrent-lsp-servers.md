# Plan: Support Multiple Concurrent LSP Servers

## Goal
Allow multiple LSP servers to be configured and run concurrently for the same language/buffer (e.g. `vscode-html-language-server` + `emmet-language-server`, `rust-analyzer` + `cspell`, `tsgo` + `eslint`), without overwriting each other's diagnostics or blocking shared server reuse across languages.

## Steps
1. **Tag LSP clients & events with server identity (`crates/vee-lsp/src/lib.rs`)**:
   - Add `pub server_id: String` to `LspClient` alongside `pub language: String`, with `spawn_named` / `from_streams_named` constructors (keeping `spawn` / `from_streams` backwards-compatible).
   - Add `server: String` to `LspEvent::Diagnostics`, `LspEvent::ClientReady`, and `LspEvent::SpawnFailed` so the editor can track each concurrent server independently.
2. **Multi-server LSP configuration (`crates/vee-editor/src/config.rs`, `examples/config/config/lsp.toml`)**:
   - Add optional `name: Option<String>` and `filetypes: Vec<String>` (alias `languages`, supports `"*"` wildcard) to `LspServerConfig`.
   - Wrap server entries in `#[serde(untagged)] pub enum LspServerEntry { One(LspServerConfig), Many(Vec<LspServerConfig>) }` so configs support:
     - Single language server `[lsp.servers.rust]` (existing format, 100% compatible)
     - Multiple servers per language `[[lsp.servers.html]]`
     - Named multi-filetype / global servers `[lsp.servers.emmet]` with `filetypes = ["html", "tsx"]` or `["*"]`
   - Add `id: String` to `ResolvedLspServer` and `LspConfig::resolve_servers` / `resolve_servers_for_buffer`, keeping `resolve_server` as a thin wrapper.
3. **Concurrent multi-server lifecycle & fan-out (`crates/vee-editor/src/editor.rs`)**:
   - Key `lsp_clients`, `lsp_spawning`, `lsp_spawn_errors`, and `lsp_opened_docs` by `server_id`.
   - Store per-server diagnostics in `lsp_diagnostics: HashMap<(BufferId, String), Vec<Diagnostic>>` and merge/sort into `buf.diagnostics` on updates so concurrent servers never clobber each other.
   - Add `clients_for_buffer(id)` and unified broadcast helpers `notify_lsp_did_change` / `notify_lsp_did_save`.
   - Spawn all resolved servers in `ensure_lsp_for_buffer(id)` and send `didOpen` to newly ready servers for all matching open buffers.
   - Fan out `lsp_hover`, `trigger_cmp`, `lsp_goto_definition`, `lsp_references`, `lsp_document_symbols`, `lsp_code_actions` (tracking owning `server_id` per menu item), `lsp_rename`, and LSP formatting fallback across attached servers.
   - Update `:LspInfo`, `:LspRestart` / `:lsp restart`, and lualine LSP indicator to display/manage all attached servers.
4. **Tests & Verification**:
   - Add config parsing & resolution unit tests (`One`, `Many`, `filetypes`, `"*"`, deduplication, disable override).
   - Add E2E multi-LSP test with TWO concurrent mock LSP servers attached to the same buffer, verifying:
     - Both receive `didOpen`, `didChange`, `didSave`
     - Diagnostics from both servers merge cleanly and updating/clearing one server never clobbers the other
     - Hover combines responses from both servers
     - Completions merge items from both servers
     - Goto-definition falls through to whichever server returns a location
     - Lualine and `:LspInfo` report both active servers
   - Run `RUSTFLAGS="-D warnings" cargo test` and verify zero warnings.
