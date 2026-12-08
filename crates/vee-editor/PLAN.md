# vee-editor Plan: Per-Branch Quick List (`grapple.nvim`)

## Goal
Implement a `grapple.nvim`-compatible quick list persisted per git branch (`scope = "git_branch"`), matching `~/.configs/configs/nvim/lua/plugins/menus/grapple.lua` and `/home/david/.local/share/nvim/lazy/grapple.nvim`.

## Changes
- [x] `crates/vee-editor/src/grapple.rs` (new module):
  - `GrappleTag { path, name, cursor }` + `GrappleScope` (`git_branch` -> `<repo_root>:<branch>` with `cwd` fallback, `git`, `cwd`, `global`).
  - Percent-encoded per-scope JSON persistence in `$XDG_DATA_HOME/vee/grapple` (or `~/.local/share/vee/grapple`, overridable via `[grapple].save_path`) with atomic temp+rename writes.
  - `GrappleStore` supporting `toggle`, `tag`, `untag`, `remove_at`, `move_tag`, `select_index`, `select_name`, `cycle`, `update_cursor`, `reset`.
- [x] `crates/vee-ui/src/viewport.rs` & `crates/vee-ui/src/lib.rs`:
  - Add `GrappleItem` and `Overlay::Grapple { title, items, selected, width, height, border, footer }` rendering a floating menu with quick-select indices, devicons, relative paths, current-buffer marker, missing-file indicator, and selected-row highlight.
- [x] `crates/vee-editor/src/config.rs`, `keymap.rs`, `which_key.rs`, `runtime/config.toml`:
  - Add `GrappleConfig` (`[grapple]`: `scope`, `quick_select`, `width`, `height`, `border`, `save_path`).
  - Add `KeyAction` variants (`GrappleToggle`, `GrappleToggleTags`, `GrappleCycleNext`, `GrappleCyclePrev`, `GrappleReset`).
  - Add built-in Neovim bindings matching `grapple.lua`: `<leader>ha` (toggle), `<leader><leader>` (toggle tags menu), `]h` (next tag), `[h` (prev tag), plus `which-key` guide entries and `:Grapple` Ex commands.
- [x] `crates/vee-editor/src/editor.rs`:
  - Add `GrappleSession` modal handling (`j`/`k`, `<CR>`, `<C-v>`, `<C-h>`, `1`-`9` quick select, `d`/`x` remove, `J`/`K` reorder, `c` clear, `q`/`<Esc>` close).
  - Resolve current git branch dynamically so switching branches automatically switches to that branch's saved quick list.
  - Restore saved cursor `(line, col)` when jumping to a tagged file, and update cursor on toggle/jump/save.
- [x] Tests & Benchmarks:
  - Unit tests in `grapple.rs` for per-branch isolation, persistence across reload, toggle/reorder/cycle/reset.
  - E2E test in `editor.rs` exercising `<leader>ha`, `<leader><leader>` menu (`j`/`k`/`<CR>`/`1`-`9`/`d`/`J`/`K`), `]h`/`[h` cycling, cursor restoration, and separate per-branch quick lists in a real temp git repo.
  - Benchmark against Helix with `./scripts/bench-vs-helix.sh`.
