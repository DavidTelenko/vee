# Plan: LSP Configuration in `config.toml` (Mason Piggyback + Custom Binary Paths)

1. `crates/vee-lsp/src/lib.rs`:
   - Add `LspEvent::SpawnFailed { language: String, error: String }` so the editor can clear in-flight spawn state on failure.
2. `crates/vee-editor/src/config.rs`:
   - Add `LspServerConfig` (`command`, `args`, `enabled`, `root_markers`) and `LspConfig` (`enabled`, `bin_dirs`, `servers`) to `EditorConfig` (`[lsp]` and `[lsp.servers.<lang>]` in `config.toml`).
   - Default `bin_dirs` to `["~/.local/share/nvim/mason/bin"]` to piggyback off Neovim's Mason binaries, with `~` expansion and fallback to `PATH`.
   - Provide default server definitions matching `~/.configs/configs/nvim/lua/plugins/core/lsp.lua`, while merging user `[lsp.servers.*]` entries on top so overriding one language does not wipe out defaults.
   - Add `LspConfig::resolve_server(&self, lang, fallback_langs)` supporting explicit binary paths (absolute or `~/...`), `bin_dirs` lookup, and `PATH` fallback.
3. `crates/vee-editor/src/editor.rs`:
   - Track `lsp_spawning: HashSet<String>` to prevent duplicate concurrent spawns for the same language.
   - Resolve LSP binary & args via `self.config.lsp.resolve_server(...)` in `ensure_lsp_for_buffer`, send `did_open` for all open buffers of that language upon `ClientReady`, and clean up on `SpawnFailed`.
   - Display server binary basename in statusline and enhance `:LspInfo` / add `:LspRestart`.
4. `crates/vee-core/src/buffer.rs` & `runtime/config.toml`:
   - Add missing filetype mappings (`html`, `svelte`, `odin`, `elixir`, `gleam`) to `detect_language_from_path`.
   - Document `[lsp]` and `[lsp.servers.*]` in `runtime/config.toml`.
5. Add unit and integration tests for `[lsp]` TOML parsing, `bin_dirs` / Mason resolution, explicit binary path overrides, and server disabling.
