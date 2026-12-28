# Add `:lsp restart/stop/start <lsp>` with Ex-Command Autocompletion

## Problem
`:lsp` only supported `:lsp info` and `:lsp restart` (restarting every LSP server attached to the buffer). With multiple concurrent LSP servers (e.g. `typescript-language-server`, `eslint`, `vee-spell`), users need to selectively restart, stop, or start individual servers with ex-command autocompletion.

## Plan
1. Track `lsp_manually_stopped: HashSet<String>` on `Editor` so explicitly stopped servers stay stopped until `:lsp start [name]` or `:lsp restart [name]` is invoked.
2. Factor single-server spawning in `crates/vee-editor/src/features/lsp.rs` into `spawn_lsp_server_for_buffer` and skip manually stopped servers in `ensure_lsp_for_buffer`.
3. Implement `stop_lsp_for_active_buffer(&mut self, target: Option<&str>)`, `start_lsp_for_active_buffer(&mut self, target: Option<&str>)`, and `restart_lsp_for_active_buffer(&mut self, target: Option<&str>)` matching either server `id` or `display_name` (case-insensitively).
4. Add `lsp_completion_candidates_for_active_buffer(&self, subcmd: &str) -> Vec<(String, String)>` returning buffer-relevant LSP names + status details.
5. Wire `:lsp stop [name]`, `:lsp start [name]`, and `:lsp restart [name]` in `crates/vee-editor/src/editor/command.rs`.
6. Update `LSP_SUBCOMMANDS` and `"lsp"` completion in `crates/vee-editor/src/features/git/fugitive.rs` to suggest `info`, `restart`, `stop`, `start` as 1st argument and active/configured LSP server names as 2nd argument for `restart`/`stop`/`start`.
7. Add tests in `crates/vee-editor/src/editor/tests/lsp.rs` verifying selective stop/start/restart and ex-command autocompletion.
