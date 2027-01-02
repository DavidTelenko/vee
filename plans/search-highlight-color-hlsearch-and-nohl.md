# Plan: Pleasant Search Highlight Color, `hlsearch` Default-Off Config, and `:nohl` / `:nohighlight`

## Goal
1. Replace the muddy dark-yellow search highlight background (`#372a0a` / `#39332a`) with a pleasant, calm soft slate-teal background tint that preserves syntax foreground contrast.
2. Add `[editor] hlsearch` option (default `false`, matching Neovim `vim.o.hlsearch = false`) plus `:set hlsearch` / `:set nohlsearch` / `:set hls` / `:set nohls` / `:set hlsearch!` / `:set hls!` so confirmed searches keep lualine `<curr>/<total>` active without lingering buffer highlights unless enabled.
3. Replace `:nosh` / `:nosearch` with Neovim-aligned `:nohl` / `:nohighlight` (plus `:noh` / `:nohlsearch` aliases) and update Ex command completions.

## Changes
1. **Theme Colors (`vee-ui`)**:
   - Set `"ui.search" = { bg = "#263c42" }` in `crates/vee-ui/themes/gruvbox.toml` and local `themes/gruvbox.toml`.
   - Set `"ui.search" = { bg = "#23434e" }` in `crates/vee-ui/themes/default.toml` and local `themes/default.toml`.
   - Update `Theme::search_match_bg` automatic fallback in `crates/vee-ui/src/theme.rs` to `alpha_blend_bg(diag_info.fg, normal.bg, 0.28)` for clean cool-toned highlights on custom themes.
2. **Config & `:set` Option (`vee-editor`, `defaults/config.toml`, local `config.toml`)**:
   - Add `pub hlsearch: bool` (default `false`) to `EditorConfig` and `EditorOverrides`.
   - Add `hlsearch = false` to `defaults/config.toml` and local `%APPDATA%\vee\config.toml`.
   - Support `hls`/`hlsearch`, `nohls`/`nohlsearch`, and `hls!`/`hlsearch!` in `:set` and `SET_OPTIONS` completions.
   - Gate confirmed-search persistent `search_highlight_ranges` in `render.rs` on `self.config.hlsearch` while keeping live incsearch highlights while typing `/` / `?` and lualine `<curr>/<total>` active.
3. **Ex Commands (`vee-editor`)**:
   - Replace `"nosh" | "nosearch"` with `"nohl" | "nohighlight" | "noh" | "nohlsearch"` in `execute_ex_command` and update `EX_COMMANDS` completions (`nohl`, `nohighlight`, `nohlsearch`).
4. **Verification**:
   - Update `vee-ui` theme test and `vee-editor` E2E tests covering default `hlsearch = false`, live incsearch highlights, `:set hlsearch`/`nohlsearch`/`hlsearch!`, `:nohl`/`:nohighlight`/`:noh`/`:nohlsearch`, and Ex completions.
   - Run `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, benchmarks, `cargo install --path .`, update `HISTORY.md`, commit, and notify.
