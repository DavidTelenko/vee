# Plan: Implement Indentation & Markdown Folds (`z=`, `za`, `zc`, `zo`, `zM`, `zR`)

## Goal
Implement code/document folding triggered by `z=` (and standard Vim `za`/`zc`/`zo`/`zM`/`zR`), computing fold ranges by indentation level for general files and by Markdown heading/paragraph level for Markdown buffers.

## Changes
- `crates/vee-core/src/buffer.rs`:
  - Add `folded_ranges: Vec<(usize, usize)>` (sorted, non-overlapping inclusive line ranges) to `Buffer` with helpers `is_line_hidden_by_fold`, `fold_end_at`, `add_fold`, `unfold_line`, `clear_folds`, and automatic fold invalidation on edits touching folded lines.
- `crates/vee-core/src/motion.rs`:
  - Add `compute_fold_range(rope, line, is_markdown, tab_size)` and `compute_top_level_folds(rope, is_markdown, tab_size)` supporting Markdown heading sections (`#`..`######`), Markdown paragraphs, and indentation blocks (including optional closing delimiter line).
- `crates/vee-ui/src/viewport.rs`:
  - Skip hidden lines in `render_buffer_in_rect` and render ` ⋯ (+N lines)` fold indicator on closed fold header lines.
- `crates/vee-editor/src/editor.rs` & `crates/vee-editor/src/which_key.rs`:
  - Wire `z=`/`za` (toggle), `zc` (close), `zo` (open), `zM` (close all), `zR` (open all) under `Pending::Z`.
  - Skip closed fold bodies when moving vertically with `j`/`k`.
  - Add unit tests across `vee-core`, `vee-ui`, and `vee-editor`.
