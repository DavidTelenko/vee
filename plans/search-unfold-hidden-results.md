# Plan: Unfold Hidden Lines on Search Results

## Goal
Ensure searching (`/`, `?`, `n`, `N`, `*`, `#`) automatically unfolds any closed fold hiding a matched line so results are always visible, while preserving Neovim-like `incsearch` behavior (temporarily unfolding during live typing and restoring original folds if cancelled with `<Esc>` or refined).

## Changes
- `crates/vee-editor/src/editor.rs`:
  - Replace the 5-tuple `search_origin` with a `SearchOrigin` struct that also snapshots `folded_ranges` and add a shared `restore_search_origin` helper.
  - In `update_incsearch`: restore original `folded_ranges` before jumping to the active match, and call `buf.unfold_line(line)` when a match lands inside a closed fold.
  - In `search_next` (shared by `<Enter>` confirmation, `n`, `N`, `*`, `#`): call `buf.unfold_line(line)` whenever landing on a match inside a closed fold.
  - Add unit test pinning live incsearch unfolding, `<Esc>` fold restoration, `<Enter>` confirming unfold, and `n`/`N` unfolding subsequent folded matches.
