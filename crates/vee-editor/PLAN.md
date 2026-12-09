# Plan: Implement Multicursor & Visual `g<C-a>` / `g<C-x>` (and `<C-a>` / `<C-x>`)

1. In `crates/vee-editor/src/editor.rs`:
   - Add a compact helper `find_number_on_line` that locates the signed decimal (or `0x`/`0X` hex) integer at or after `start_col` on a line (respecting optional `end_col` for visual selections) and preserves leading-zero padding.
   - Add `Editor::increment_numbers(&mut self, direction: i128, sequential: bool)`:
     - Mirrors `multicursor.nvim`'s `sequenceIncrement` / Vim's `g<C-a>` / `g<C-x>` and `<C-a>` / `<C-x>`.
     - Iterates cursors (and selected lines in Visual/VisualLine/VisualBlock mode) in document order, incrementing each line containing a number by `step * 1, step * 2, step * 3, ...` when `sequential == true` (skipping lines without numbers without advancing the sequence, matching `multicursor.nvim`), or by `step` uniformly when `sequential == false`.
     - Applies all replacements in a single atomic `Transaction::from_changes` so undo/redo, Tree-sitter, LSP, and git signs stay in sync.
   - Wire `g<C-a>` / `g<C-x>` in Normal `Pending::G` and Visual `Pending::G`, and `<C-a>` / `<C-x>` in Normal Ctrl-key dispatch.
2. Add E2E test `e2e_multicursor_and_visual_g_ctrl_a_sequence_increment` covering:
   - Multicursor Normal-mode `g<C-a>` (including skipping non-numeric lines, counts like `2g<C-a>`, negative numbers, zero-padding, `g<C-x>`, and single-step undo `u`).
   - Visual-line `Vg<C-a>` sequential increment.
   - Plain `<C-a>` / `<C-x>` uniform increment/decrement.
3. Run workspace tests and Helix benchmark, mark item done in `TODO.md`, and commit with co-author.
