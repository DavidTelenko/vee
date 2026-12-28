# Fix Fold-Aware Line Actions

## Problem
When a closed fold `(start_line, end_line)` is present and the cursor rests on the fold header:
1. Pressing `o` (`InsertEntry::OpenBelow`) inserted a newline at the end of `start_line`, which placed the new line *inside* the fold instead of below `end_line`.
2. Linewise actions (`dd`, `yy`, `cc`, `>>`, `<<`, `gcc`, `]space`, `p`, `V` visual line selection, `dj`/`dk`) operated only on `start_line` instead of treating the closed fold as a single atomic line covering `start_line..=end_line`.
3. `Buffer::apply_transaction` did not shift `folded_ranges` when lines were inserted/deleted before a fold or remove folds whose lines were deleted.

## Plan
1. In `crates/vee-core/src/buffer.rs`:
   - Add `Buffer::expand_line_range_for_folds(&self, start_line, end_line) -> (usize, usize)`.
   - Add `Buffer::adjust_folds_for_transaction(&mut self, tx: &Transaction)` called before `tx.apply(&mut self.rope)` in `apply_transaction` so edits above a fold shift it, edits appending after `fold_end` leave it intact, edits deleting the fold drop it, and in-place same-line edits (like indent/comment) preserve it.
2. In `crates/vee-editor/src/editor/normal.rs`:
   - Update `InsertEntry::OpenBelow` (`o`) to move to `line_last_char(rope, fold_end, true)` when on a closed fold header.
   - Update `insert_blank_lines(below)` (`]space`) to insert after `fold_end`.
3. In `crates/vee-editor/src/editor/operators.rs`:
   - Update `apply_linewise_operator` and `k` operator motion to step by visible lines (`step_visible_lines_down` / `step_visible_lines_up`) and expand ranges across folds.
   - Normalize ranges in `apply_linewise_line_ranges` via `expand_line_range_for_folds`.
4. In `crates/vee-editor/src/editor/surround.rs`:
   - Update linewise `paste(after = true, ...)` (`p`) to paste below `fold_end`.
5. In `crates/vee-editor/src/editor/visual.rs`:
   - Expand `VisualKind::Line` ranges via `expand_line_range_for_folds`.
6. Add comprehensive tests covering `o`, `O`, `dd`, `yy`, `p`, `P`, `]space`, `[space`, `Vd`, and fold shifting on edits above/below folds.
