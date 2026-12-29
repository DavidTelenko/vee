# Plan: Visual Mode Search Motion (`/`, `?`, `n`, `N`)

## Goal
Enable standard Vim visual search motions (`/`, `?`, `n`, `N`) in Visual (`v`), Visual-Line (`V`), and Visual-Block (`<C-v>`) modes:
- Pressing `/` or `?` in visual mode searches the buffer with live incremental selection preview, keeping the visual selection highlighted while typing.
- Pressing `<Enter>` stays in the originating visual mode (`Visual`, `VisualLine`, or `VisualBlock`) with each cursor's anchor preserved and head extended to the match (supporting counts like `2/foo<CR>` and auto-unfolding hidden folded matches).
- Pressing `<Esc>` or backspacing past an empty search prompt cancels cleanly and returns to the originating visual mode with the original selection, scroll, and folds restored.
- Pressing `n` or `N` in visual mode extends/adjusts the visual selection head to the next/previous match while staying in visual mode.

## Changes

### 1. Keymaps (`defaults/config/keymaps.toml`)
- Bind `"/" = "search_forward"`, `"?" = "search_backward"`, `n = "search_next"`, and `N = "search_prev"` under `[keys.visual]`. (`~/.config/vee/config/keymaps.toml` inherits these automatically.)

### 2. Editor Search & Rendering (`editor/mod.rs`, `editor/command.rs`, `editor/render.rs`)
- Add `visual_kind: Option<VisualKind>` and `count: usize` to `SearchOrigin`.
- Capture `VisualKind::from_mode(self.mode)` and `self.take_count()` in `begin_incsearch()`.
- Return `Option<VisualKind>` from `cancel_incsearch()` so `<Esc>` and empty `<Backspace>` in `handle_command_key` restore the originating visual mode.
- Extract a small `pick_search_match(matches, pos, forward, inclusive)` helper reused by both `update_incsearch` and `search_next`:
  - In `update_incsearch`: when `visual_kind.is_some()`, preserve each cursor's origin `anchor` and advance `head` live to the match (unfolding hidden lines).
  - In `confirm_incsearch`: restore origin, restore `self.mode` to `visual_kind.to_mode()` (or `Mode::Normal`), and advance `count` times via `search_next(forward)`.
  - In `search_next`: when in a visual mode (`VisualKind::from_mode(self.mode).is_some()`), preserve each cursor's `anchor` and move only `head` to the next/previous match (unfolding hidden lines).
- In `editor/render.rs`: keep `is_visual` / `is_visual_line` active during `Mode::Command(CmdKind::SearchForward | CmdKind::SearchBackward)` whenever `search_origin.visual_kind` is `Some(_)`, so the expanding visual selection stays highlighted live alongside `incsearch_matches`.

### 3. Tests & Bookkeeping
- Add E2E tests in `crates/vee-editor/src/editor/tests/visual_and_multicursor.rs` covering:
  - `v` + `/`, live incsearch selection rendering + match highlight, `<Esc>` restoring `Mode::Visual` & original selection, empty `<BS>` canceling back to `Mode::Visual`.
  - `v` + `/<CR>` staying in `Mode::Visual` with anchor preserved and head at match, followed by `n`/`N` and visual `d`/`y`.
  - `V` (Visual-Line) + `?` backward search + `n`/`N` staying in `Mode::VisualLine` with full-line selection highlighting.
  - `<C-v>` (Visual-Block) + `/` staying in `Mode::VisualBlock`.
  - `2/foo<CR>` count support, pattern-not-found keeping visual mode intact, and folded-line auto-unfolding + restore on `<Esc>`.
- Record in `HISTORY.md`, run `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `./scripts/bench-vs-helix.sh`, `cargo install --path .`, commit, and notify.
