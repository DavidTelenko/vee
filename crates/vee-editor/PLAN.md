# Plan: Fix Live Config Reload & `:restart` Editor Reinitialization

1. Add `try_load_config() -> anyhow::Result<(EditorConfig, LanguagesConfig)>` in `crates/vee-editor/src/config.rs` so config/import/languages parse errors are surfaced instead of silently resetting to `EditorConfig::default()`.
2. Add `Editor::apply_config(&mut self, cfg: EditorConfig, langs: LanguagesConfig)` and `Editor::reload_config(&mut self)` in `crates/vee-editor/src/editor.rs` to properly reinitialize every config-dependent subsystem on `:reload` / `:config-reload`:
   - Reload `theme` and recompile `keymaps` with the new `leader`.
   - Re-sync `saved_line_numbers`, `saved_signcolumn`, `saved_listchars_enabled`, and `zen_mode` from `cfg.zen` so zen mode and base editor options never drift out of sync.
   - Rebuild `syntax_registry` from `cfg.treesitter`, clear `syntax_states` and `highlight_cache`, and re-initialize syntax for all open file buffers.
   - Reset `lsp_clients`, `lsp_spawning`, `lsp_opened_docs`, `hover_cache`, `completion_items`, `cursor_popup`, clear stale buffer diagnostics, and re-spawn LSP for open file buffers when `enable_lsp` is enabled.
   - Invalidate `grapple_store`, git completion caches, pending custom key sequences, cmdline suggestions, yank highlight, and reset `scroll_col = 0` when `wrap` is enabled.
3. Improve `:restart` and startup in `src/main.rs`:
   - Use `try_load_config()` on startup so config errors are shown in `status_message` instead of silently ignored.
   - Break out of the event loop immediately when `editor.should_quit` is set after `handle_key` (avoiding a redundant frame flush before restart/quit).
   - Drop `editor` (shutting down LSP children and FFF cleanly) BEFORE `TerminalGuard` leaves the alternate screen, and explicitly flush `stdout()` in `TerminalGuard::drop` before `CommandExt::exec`.
   - Canonicalize/absolutize fallback `args` against original `cwd` if `workspace_root` changed before `:restart`.
4. Add E2E tests verifying `apply_config` / `:reload` reinitializes theme, keymaps, zen mode & saved options, syntax registry/highlights, LSP state, grapple/git caches, and preserves existing config on invalid TOML.
5. Run workspace tests and Helix benchmark, then commit with co-author.
