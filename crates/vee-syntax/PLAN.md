# Plan: Standalone Tree-sitter Integration

1. Submodules & Workspace Dependencies:
   - Remove `runtime/nvim-treesitter` submodule and delete `scripts/build-parsers.sh`.
   - Add `vendor/tree-sitter` submodule (`v0.25.10`) and wire `tree-sitter` and `tree-sitter-generate` from it.
   - Add pure-Rust `cc`, `ureq` (`rustls`), `tar`, and `toml_edit` workspace dependencies.
2. Remove Hardcoded Neovim Paths (`crates/vee-syntax` & `crates/vee-editor/src/config.rs`):
   - `default_parser_dirs()` and `default_query_dirs()` search only standard `vee` OS directories (`%LOCALAPPDATA%\vee\{parsers,queries}`, `$XDG_DATA_HOME/vee/{parsers,queries}`, `$XDG_CONFIG_HOME/vee/queries`).
   - Remove `default_mason_bin_dirs()` from `LspConfig` and `FormatConfig` so Neovim/Mason reuse is strictly user-configured in `config.toml`.
   - Default `[treesitter].languages = []`.
3. Standalone Parser & Query Manager (`crates/vee-syntax/src/manager.rs`):
   - Fetch and cache `nvim-treesitter`'s `lua/nvim-treesitter/parsers.lua` catalog over HTTPS.
   - Download parser source tarballs over HTTPS, optionally generate `parser.c` from `grammar.json` via `tree-sitter-generate`, and compile via direct `cc::Build` (warning-free, supporting both C and C++ scanners).
   - Download `.scm` queries and recursively resolve `; inherits:` parent language queries.
4. Floating Toast UI (`crates/vee-ui`) & `:treesitter` Picker (`crates/vee-finder`, `crates/vee-editor`):
   - Add stacked bottom-right `render_notifications` toasts in `vee-ui`.
   - Add `PickerKind::TreeSitter` and `:treesitter` (`:TSInstall`, `:TSUninstall`, `:TSUpdate`) commands.
   - Install in the background with live progress toasts, write installed language to active config file via `toml_edit` preserving comments, and hot-reload syntax highlighting in open buffers.
5. Verify with `cargo test --workspace` and `vee-syntax` benchmarks.
