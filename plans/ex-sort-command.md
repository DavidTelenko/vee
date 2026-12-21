# Plan: Implement `:sort` Ex Command

## Goal
Implement Vim-style `:sort[!] [i][n][u]` supporting lexicographical sort, reverse (`!`), case-insensitive (`i`), numeric (`n`), and deduplication (`u`), as a single undoable transaction preserving line endings and trailing newline.

## Changes
1. **`crates/vee-core/src/motion.rs`**:
   - Add `SortOptions { reverse, ignore_case, numeric, unique }` and `pub fn sort_lines(lines: &[&str], opts: SortOptions) -> Vec<String>` with signed decimal integer extraction for `n`, stable ordering, and equivalence-class deduplication for `u`.
   - Add unit tests covering basic, reverse (`!`), ignore-case (`i`), numeric (`n`, including negative numbers and lines without numbers), unique (`u`), combined flags (`!inu`), and stability.
2. **`crates/vee-editor/src/editor.rs` & `crates/vee-editor/src/fugitive.rs`**:
   - Add `parse_sort_flags`, `Editor::execute_sort_lines(start_line, end_line, opts)` (reusable for line ranges in the visual-mode task), and dispatch `:sort` / `:sort!` in `execute_ex_command`.
   - Register `("sort", ...)` in `EX_COMMANDS`.
   - Add E2E test pinning `:sort`, `:sort!`, `:sort i`, `:sort n`, `:sort u`, `:sort! iu`, invalid flags, trailing newline preservation, and single-step undo.
