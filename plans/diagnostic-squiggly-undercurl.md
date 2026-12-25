# Plan: Add Squiggly Line (Undercurl) Highlighting for Diagnostics

## Goal
Render colored squiggly underlines (`undercurl`, SGR `4:3` + SGR `58` underline color, matching Neovim) under diagnostic ranges for errors, warnings, info, and hints/suggestions.

## Changes
- `crates/vee-ui/src/theme.rs`: Add `pub undercurl_color: Option<Color>` to `Style` and `.undercurl(color)` builder.
- `crates/vee-ui/src/surface.rs`: Emit `Attribute::Undercurled` + `SetUnderlineColor(color)` in `Surface::write_diff_cells` when `style.undercurl_color` is `Some(color)`.
- `crates/vee-ui/src/viewport.rs`: Apply highest-severity diagnostic `undercurl_color` (`theme.diag_error/warn/info/hint.fg`) to every cell covered by a diagnostic span (single-line, multi-line, or zero-width).
- `crates/vee-ui/src/lualine.rs`: Populate `undercurl_color: None` in `Style` literals.
- Tests in `surface.rs` and `viewport.rs` pinning SGR undercurl output and diagnostic range severity coloring.
