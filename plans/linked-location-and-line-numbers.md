# Plan: Linked Buffer Dual Location & Whole-Buffer Line Numbers (`:set lnu` / `:set lrnu`)

## Goal
1. Display both whole-buffer and file-local cursor positions in the statusline for `BufferKind::Linked` buffers using `<linked>:<current>:<position>` (1-based whole-buffer line including header banners, 1-based file-local line with `0` on section header rows, and 1-based column).
2. Add `:set linkednumber` / `:set lnu` (`nolnu` / `nolinkednumber` / `lnu!` / `linkednumber!`) and `linked_line_numbers` config key to show whole-buffer absolute line numbers in linked buffers (mimicking normal `:set nu` across the entire linked buffer).
3. Add `:set linkedrelativenumber` / `:set lrnu` (`nolrnu` / `nolinkedrelativenumber` / `lrnu!` / `linkedrelativenumber!`) and `linked_relative_line_numbers` config key to show whole-buffer relative line numbers across the entire linked buffer independently of global `:set rnu`.

## Changes

### 1. `vee-ui` (`crates/vee-ui/src/viewport.rs`, `crates/vee-ui/src/lualine.rs`)
- Add `LinkedViewportData::format_location(&self, line_idx: usize, col: usize) -> String` returning `<linked>:<current>:<position>` (`{line+1}:{local_or_0}:{col+1}`).
- Use `format_location` in both `lualine.rs` (`"location"` widget) and `viewport.rs` (`render_statusline` fallback).
- Add `linked_line_numbers: bool` and `linked_relative_line_numbers: bool` to `ViewportOptions` (default `false`).
- In `render_buffer_in_rect` for `BufferKind::Linked`:
  - Show line number gutter when `opts.show_line_numbers || opts.linked_line_numbers || opts.linked_relative_line_numbers`.
  - Compute gutter number for content lines:
    - If `(opts.linked_relative_line_numbers || opts.relative_line_numbers) && line_idx != primary_line`: `line_idx.abs_diff(primary_line)` (whole-buffer relative distance matching `Nj`/`Nk`).
    - Else if `opts.linked_line_numbers`: `line_idx + 1` (whole-buffer 1-based line number matching `:N`/`NG`).
    - Else if `opts.show_line_numbers`: `ld.local_line_1based(line_idx).unwrap_or(line_idx + 1)` (file-local 1-based line number).
    - Else: `0` (pure `:set lrnu` when neither `nu` nor `lnu` is active).
  - Non-linked buffers remain completely unaffected by `linked_line_numbers` / `linked_relative_line_numbers`.

### 2. `vee-editor` (`config/mod.rs`, `editor/command.rs`, `editor/render.rs`, `features/git/fugitive.rs`)
- Add `linked_line_numbers` and `linked_relative_line_numbers` (default `false`) to `EditorConfig` and `EditorOverrides`.
- Wire `:set lnu` / `linkednumber` / `nolnu` / `nolinkednumber` / `lnu!` / `linkednumber!` and `:set lrnu` / `linkedrelativenumber` / `nolrnu` / `nolinkedrelativenumber` / `lrnu!` / `linkedrelativenumber!` (plus `nu!` / `rnu!` consistency) in `execute_ex_command`, and add them to `SET_OPTIONS` completions in `fugitive.rs`.
- Pass `linked_line_numbers` and `linked_relative_line_numbers` into `ViewportOptions` and account for them in `render.rs`'s `show_ln` / `gutter_w` calculation for linked buffers so wrapping and horizontal scrolling stay aligned.

### 3. Configs & Documentation
- Add `linked_line_numbers = false` and `linked_relative_line_numbers = false` under `[editor]` in `defaults/config.toml` and `~/.config/vee/config.toml`.
- Record completion in `HISTORY.md`.

## Verification
- Unit tests in `vee-ui` for `LinkedViewportData::format_location`, lualine + fallback statusline `<linked>:<current>:<position>` rendering, and all gutter numbering combinations (`nu`, `lnu`, `lrnu`, `lnu+lrnu`, `nonu+lrnu`, and non-linked isolation).
- E2E tests in `vee-editor` covering `:set lnu`/`nolnu`/`lnu!`, `:set lrnu`/`nolrnu`/`lrnu!`, `:set` completions, rendered gutter numbers, `<linked>:<current>:<position>` statusline on content & header lines, and config parsing.
- `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace --lib --bins --tests`, `scripts/bench-vs-helix.sh`, and `cargo install --path .`.
