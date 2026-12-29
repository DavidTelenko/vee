# Plan: Prettier Nerd Font Devicons for Diagnostic Sign Column

## Goal
Replace plain ASCII `E`/`W`/`I`/`H` diagnostic signs in the sign column with the Nerd Font glyphs configured in Neovim (`~/.configs/configs/nvim/lua/plugins/core/lsp.lua`), falling back to ASCII when `nerd_font = false`.

## Changes
1. **`crates/vee-ui/src/icons.rs` & `crates/vee-ui/src/lib.rs`**:
   - Add `pub const fn diagnostic_sign_icon(severity: DiagnosticSeverity, nerd_font: bool) -> char`:
     - `Error`: `'󰅚'` (`\u{f015a}`) / `'E'`
     - `Warning`: `'󰀪'` (`\u{f002a}`) / `'W'`
     - `Info`: `'󰋽'` (`\u{f02fd}`) / `'I'`
     - `Hint`: `'󰌶'` (`\u{f0336}`) / `'H'`
2. **`crates/vee-ui/src/viewport.rs`**:
   - Use `icons::diagnostic_sign_icon(diag.severity, opts.nerd_font)` in the sign column renderer while keeping the 1-cell padding column (`sign_w = 2`) and diagnostic-over-git priority intact.
3. **`crates/vee-editor/src/features/popups.rs`**:
   - Reuse `vee_ui::diagnostic_sign_icon(d.severity, nerd)` so the sign column and diagnostic popup share one source of truth.
4. **Tests & Bookkeeping**:
   - Update `signcolumn_prioritizes_diagnostics_over_git_and_leaves_padding_column` and add test coverage for all 4 severities (`Error`, `Warning`, `Info`, `Hint`) with both `nerd_font = true` and `nerd_font = false`.
   - Move completed item from `TODO.md` to `HISTORY.md` and commit.
