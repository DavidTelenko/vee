# Plan: Visual Indicator for Pressed `<count>` in Lualine

## Goal
Display a clear, live visual indicator in lualine whenever a numeric `<count>` prefix is active (e.g. `12`, `2d3` -> `6×`, `<C-w>5` -> `5×`), and clear it immediately when the command completes or is cancelled.

## Changes
1. **`crates/vee-ui/src/viewport.rs`**:
   - Add `pub active_count: Option<usize>` to `ViewportOptions` (default `None`).
   - Show `{n}×  ` in the fallback (non-lualine) statusline when `active_count` is `Some(n)`.
2. **`crates/vee-ui/src/lualine.rs`**:
   - Add `"count"` lualine component:
     - Returns empty when `opts.active_count` is `None`.
     - When `Some(n)`: renders ` {n}× ` in bold accent foreground (`theme.line_nr_active.fg` on dark section backgrounds, or `base.fg` bold on bright pill sections).
   - Include `"count"` in `LualineOptions::default().section_x` (`["lsp_status", "count"]`) so it appears cleanly on the right side (like Vim's `showcmdloc=statusline`) and dynamically preserves visibility via lualine's filename width budgeting.
3. **`crates/vee-editor/src/editor/mod.rs` & `render.rs`**:
   - Remove `#[allow(dead_code)]` on `Editor::active_count(&self) -> Option<usize>` and pass `active_count: self.active_count()` into `ViewportOptions`.
4. **Configs (`defaults/config/plugins.toml` & `~/.config/vee/config/plugins.toml`)**:
   - Update `section_x = ["lsp_status", "count"]` and document `"count"` in the section components comment.
5. **Tests & Bookkeeping**:
   - Unit test in `crates/vee-ui/src/lualine.rs` verifying `"count"` renders `12×` in accent style when `Some(12)` and disappears when `None` (plus fallback statusline).
   - E2E test in `crates/vee-editor` verifying live statusline updates across `12` -> `j` (clears), `2d3` -> `2×` -> `6×` -> `w` (clears), `<C-w>5` -> `5×` -> `<Esc>` (clears).
   - Move completed item from `TODO.md` to `HISTORY.md` and commit.
