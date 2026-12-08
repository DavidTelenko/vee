# Plan: Lualine Statusline with Devicons & Gruvbox Theme

1. Add `crates/vee-ui/src/lualine.rs` implementing a modular `lualine.nvim`-style 6-section statusline (`a`, `b`, `c` left; `x`, `y`, `z` right):
   - Configurable section/component separators (`left = ""`, `right = ""` by default), icons toggle, single-char mode option, filename path style + modified/readonly symbols (``/``), diff symbols (` `/` `/` `), lsp_status icon/done/ignore_lsp (``/``).
   - Built-in components: `mode`, `diagnostics`, `filename` (with `nvim-web-devicons` colored icon from `icons::file_icon`/`icons::directory_icon`), `lsp_status`, `diff`, `location`, `branch`, `filetype`, `progress`, `multicursor`.
   - Exact Gruvbox lualine per-mode palette matching `~/.configs/configs/nvim/lua/helpers/lualine/themes/gruvbox.lua`, with proper powerline separator fg/bg transitions and empty-section collapsing.
2. Expose `LualineOptions` in `ViewportOptions` and delegate `render_statusline` in `crates/vee-ui/src/viewport.rs` to `lualine::render_lualine`.
3. Add `[lualine]` configuration to `crates/vee-editor/src/config.rs` and `runtime/config.toml` mirroring `~/.configs/configs/nvim/lua/plugins/core/lualine.lua`.
4. Pass `relative_path`, active `lsp_clients`, and `lualine` options from `Editor::render`.
5. Add unit tests verifying devicon rendering, section separators, mode colors, diagnostics, diff counts, and LSP status.
