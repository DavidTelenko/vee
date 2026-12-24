# Plan: Trim Long Filenames in Lualine

## Root Cause
`render_lualine` rendered left sections (`a`, `b`, `c`) across the full terminal width before placing right sections (`x`, `y`, `z`) at `(w - right_w).max(x)`. A long filename in `section_c` pushed `x` rightward and clipped or hid right-side widgets (`lsp_status`, `diff`, `location`).

## Changes
- `crates/vee-ui/src/lualine.rs`:
  - Build fixed-priority sections (`a`, `b`, `x`, `y`, `z`) first and compute exact remaining column budget for `section_c` (accounting for powerline separators).
  - Add `trim_filename_to_width(name: &str, max_width: u16) -> String` that preserves the tail/basename with a leading `…` (preferring `…/<tail_components>` on path separators, falling back to character-width tail truncation).
  - Pass the remaining width budget to `"filename"` (reserving space for leading/trailing spaces, devicon, and modified/readonly suffixes) and cap `section_c` rendering at `w - right_w` so right widgets always fit.
  - Add unit tests pinning long path trimming, long basename trimming, narrow terminal widths, and visibility of all widgets (`mode`, `diagnostics`, `lsp_status`, `diff`, `location`).
