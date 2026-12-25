# Plan: Clean Up & Actualize Example Config

## Goal
Make `examples/config/` a clean, self-contained, drop-in configuration for any `vee` user:
1. Remove all references to personal Neovim/Mason/machine-specific paths, comments (`~/.configs/configs/nvim/...`, `lua/plugins/...`), and personal git aliases (`:git restack`).
2. Actualize every section and file against the current `EditorConfig` and `KeysConfig` code (`crates/vee-editor/src/config.rs` and `crates/vee-editor/src/keymap.rs`), including newly added fields, defaults, LSP servers, formatters, completion sources, and keymap sections.
3. Update and expand unit tests in `crates/vee-editor/src/config.rs` to pin that `examples/config/` parses cleanly, has no machine-specific/Neovim paths or personal references, validates every keybinding entry, and stays aligned with code defaults.

## Changes
1. **`examples/config/config.toml`**:
   - Clean drop-in header with Unix and Windows config path instructions.
   - Align `[editor]` with `EditorConfig::default()` (`relative_line_numbers = true`, add `cmdline_completion_delay_ms = 500`, optional commented `undodir`), remove personal `options.lua` / `zen.lua` comments.
   - Align `[auto_save]` default (`mode = "off"`).
   - Document `[log]` optional `file` and `max_size_bytes` fields.
2. **`examples/config/config/treesitter.toml`**:
   - Set `parser_dirs = []` and `query_dirs = []` instead of Neovim local paths.
3. **`examples/config/config/spell.toml`**:
   - Set `dict_dirs = []` instead of Neovim Mason paths.
4. **`examples/config/config/lsp.toml`**:
   - Set `bin_dirs = []` instead of Neovim Mason paths.
   - Document `name`, `display_name`, `root_markers`, `filetypes`, and multi-server configurations.
   - Sync `[lsp.servers.*]` with `LspConfig::default_servers()` (add `jsx`, `c`, `cpp`, `zig`, `c3`, `nu`, `gleam`).
5. **`examples/config/config/format.toml`**:
   - Set `bin_dirs = []` instead of Neovim Mason paths.
   - Sync `[format.formatters.*]` with `FormatConfig::default_formatters()` (add `jsx`, `sh`, `c`, `cpp`, `kotlin`).
6. **`examples/config/config/plugins.toml`**:
   - Remove all personal Neovim config references (`inferred from ...`, `replicates ... from Neovim`).
   - Add missing `[[cmp.sources]]` `"spell"` source matching `CmpConfig::default()`, optional commented `save_path` under `[grapple]`, and document available `[lualine]` components.
7. **`examples/config/config/keymaps.toml`**:
   - Remove personal `:git restack` alias from `[keys.fugitive]`.
   - Actualize keymaps with `[keys.undotree]`, `g.x = "open_external"`, `<leader>hx = "grapple_reset"`, `<leader>Sa/SA/Sf/SF/Sc/SC/Sb/SB` text-object swaps, visual `M = "multicursor_match"`, and Oil actions (`g.`, `?`, `gx`, `<leader>7u`, `<leader>7a`).
8. **Tests & History**:
   - Update `runtime_config_toml_parses_cleanly` in `crates/vee-editor/src/config.rs` and add strict validation checks for drop-in cleanliness, all keymap entries, and default parity.
   - Record completion in `HISTORY.md`.

## Verification
- `cargo test --workspace`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `scripts/bench-vs-helix.sh`
- `cargo install --path .`
