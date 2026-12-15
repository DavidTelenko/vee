# Plan: Windows Mason `bin_dirs` Resolution & Config Symlink

1. Symlink `%APPDATA%\vee` to `runtime/` on Windows and use portable `%LOCALAPPDATA%/nvim-data/mason/bin` in `runtime/config/lsp.toml` and `runtime/config/format.toml`.
2. Add `expand_path_vars` in `crates/vee-editor/src/config.rs` to expand leading `~`, `%VAR%`, `$VAR`, and `${VAR}`, normalizing `/` to `\` on Windows.
3. Update `resolve_binary_in_dirs` to use `expand_path_vars` and check Windows executable extensions (`.exe`, `.cmd`, `.bat`) before falling back to extensionless files.
4. Track `LspEvent::SpawnFailed` errors in `Editor` and display them in `:LspInfo`.
5. Pin behavior with unit tests in `crates/vee-editor/src/config.rs` and an end-to-end Windows `.cmd` formatter test in `crates/vee-format/src/lib.rs`, then commit with co-author.
