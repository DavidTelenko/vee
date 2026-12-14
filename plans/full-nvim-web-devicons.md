# Plan: Full `nvim-web-devicons` Support

## Problem
`crates/vee-ui/src/icons.rs` only covers ~132 extensions and ~27 filenames, missing hundreds of languages/filenames, multi-dotted compound extensions (`d.ts`, `spec.ts`, `blade.php`), and filetype mappings from `nvim-web-devicons`.

## Fix
1. **`scripts/sync-devicons.py`**: Repeatable Python generator that parses `/home/david/.local/share/nvim/lazy/nvim-web-devicons/lua/nvim-web-devicons/` (default dark palette + `filetypes.lua`) and emits sorted static `const` slices in `crates/vee-ui/src/icons_data.rs` (zero runtime parsing, zero heap allocation, O(log N) binary search).
2. **`crates/vee-ui/src/icons_data.rs`**: Generated tables (`ICONS_BY_FILENAME`: 221, `ICONS_BY_EXTENSION`: 494, `ICONS_BY_OS`: 60, `ICONS_BY_DE`: 8, `ICONS_BY_WM`: 12, `FILETYPE_TO_KEY`: 233).
3. **`crates/vee-ui/src/icons.rs`**:
   - Look up filenames (lowercased), multi-dotted compound extensions (`foo.spec.ts` -> `spec.ts` -> `ts`; exact case first for `R`/`Dockerfile`, then lowercased), OS/DE/WM fallbacks, and `DEFAULT_FILE_ICON`.
   - Expose `filetype_icon(filetype: &str) -> DevIcon`.

## Tests & Benchmarks
- Unit tests in `crates/vee-ui/src/icons.rs`: sortedness invariant of all static tables, exact counts, compound extensions (`types.d.ts`, `app.spec.tsx`, `view.blade.php`), case-sensitive `R`, `Dockerfile`, `Cargo.toml`, `README.md`, `filetype_icon("rust")` / `filetype_icon("typescriptreact")`.
- Full `cargo test --workspace` + `./scripts/bench-vs-helix.sh` to confirm zero startup regression.
