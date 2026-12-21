# Plan: `display_name` in `lsp.toml` and `:LspInfo` Popup

## Goal
1. Support optional `display_name` on `[lsp.servers.*]` entries in `lsp.toml` so users can customize server labels shown in lualine, `:LspInfo`, and `:LspRestart` without breaking internal server `id` deduplication.
2. Fix `:LspInfo` not showing anything when `hide_cmdline = true` (the default) by rendering a centered `Overlay::Popup` (dismissable with `Esc` / `q`), and support `:lsp info` alongside `:LspInfo`.

## Changes
1. **`crates/vee-editor/src/config.rs`**:
   - Add `#[serde(default)] pub display_name: Option<String>` to `LspServerConfig`.
   - Update `LspConfig::build_resolved` to use trimmed non-empty `spec.display_name` with fallback to binary basename, while keeping `id` independent (`spec.name` -> named key -> binary basename).
   - Add unit test covering single, array, named, and blank `display_name` values.
2. **`crates/vee-editor/src/editor.rs` & `crates/vee-editor/src/fugitive.rs`**:
   - Add `Editor::lsp_display_name` and `Editor::show_lsp_info` opening `Overlay::Popup { title: "LSP Info", lines }` with buffer metadata, configured/attached servers (using `display_name`, status, command/args, and id), and active workspace servers.
   - Wire both `:LspInfo` and `:lsp info` (and add `"info"` to `LSP_SUBCOMMANDS`).
   - Surface `display_name` consistently in lualine (checking active buffer resolved servers first), `:LspInfo`, and `:LspRestart`.
   - Add E2E test verifying lualine display names, `:LspInfo` / `:lsp info` popup rendering under `hide_cmdline = true`, `q`/`Esc` dismissal, and `:LspRestart` message.
3. **`examples/config/config/lsp.toml`**:
   - Document `display_name` in header comments and multi-server examples.
