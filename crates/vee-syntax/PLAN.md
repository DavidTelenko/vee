# Plan: Use `nvim-treesitter` Queries and Dynamically Loaded Compiled Parsers

1. Remove hand-maintained queries (`runtime/queries/`) and `scripts/fetch-queries.sh`, and remove the 8 bundled `tree-sitter-*` Rust grammar crates from `Cargo.toml` and `crates/vee-syntax/Cargo.toml`.
2. In `crates/vee-syntax/src/lib.rs`:
   - Add `SyntaxConfig` (`languages`, `parser_dirs`, `query_dirs`) and `SyntaxRegistry::with_config(...)`.
   - Dynamically load compiled `<lang>.so` parsers via `libc::dlopen`/`dlsym` (`tree_sitter_<lang>`) from `parser_dirs` (`~/.local/share/vee/parsers`, `runtime/parsers`, `~/.local/share/nvim/site/parser`), validating ABI compatibility with `tree_sitter::MIN_COMPATIBLE_LANGUAGE_VERSION..=LANGUAGE_VERSION`.
   - Load `highlights.scm` and `textobjects.scm` (with recursive `; inherits:` resolution) from `query_dirs` (`~/.config/vee/queries`, `runtime/nvim-treesitter/runtime/queries`, `~/.local/share/nvim/lazy/nvim-treesitter/runtime/queries`, `~/.local/share/nvim/lazy/nvim-treesitter-textobjects/queries`).
3. In `crates/vee-core/src/buffer.rs`:
   - Expand `detect_language_from_path` to cover all languages in the user's Neovim config (`bash`, `c`, `c3`, `caddy`, `cpp`, `css`, `diff`, `go`, `javascript`, `json`, `lua`, `markdown`, `nu`, `python`, `rust`, `sql`, `toml`, `tsx`, `typescript`, `typst`, `vim`, `yaml`, `zig`).
4. In `crates/vee-editor/src/config.rs`, `crates/vee-editor/src/editor.rs`, and `runtime/config.toml`:
   - Add `[treesitter]` (`TreeSitterConfig`) with `languages`, `parser_dirs`, and `query_dirs`, defaulting to all languages from the user's Neovim config (+ `toml`).
   - Pass `config.treesitter` into `SyntaxRegistry::with_config(...)`.
5. Add `scripts/build-parsers.sh` to compile any parser from `runtime/nvim-treesitter/lua/nvim-treesitter/parsers.lua` into `~/.local/share/vee/parsers/<lang>.so`.
6. Test loading and highlighting across all 28 Neovim-configured languages and run existing syntax/editor tests + benchmarks.
