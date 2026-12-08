# Plan: Fix Leaked `reverse: true` on `selection`, `float_selected`, and `finder_selected`

1. In `crates/vee-ui/src/theme.rs` (`build_theme`):
   - Only use `normal.reverse()` as fallback when `ui.selection` is absent; when `ui.selection` is defined in the theme, apply it over `normal` so `reverse: true` does not leak.
   - Apply `ui.menu.selected` over `normal` when present (fallback `selection.bold()`).
   - Apply `ui.finder.selected` over `normal` when present (fallback `float_selected`) so neither `reverse: true` nor `bold: true` leaks into `theme.finder_selected` (which previously swapped `fg`/`bg` making the selected finder row background cream/white `#ebdbb2` while icons rendered dark gray `#504945`).
2. Add assertions in `theme.rs` unit tests verifying `selection`, `float_selected`, and `finder_selected` all have `reverse == false` and `finder_selected` has the exact `dark2` `#504945` background and `bold == false`.
