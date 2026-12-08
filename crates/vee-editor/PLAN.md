# Plan: Implement Complete Base Vim `J` and `gJ` (Normal & Visual)

1. `crates/vee-editor/src/editor.rs`:
   - Refactor `join_lines(count, add_spaces)` to build a single atomic `Transaction` across `count.saturating_sub(1).max(1)` joins (clamped to the real last line so trailing `\n` is never corrupted).
   - Follow base Vim `:help J` whitespace rules: strip leading indentation on joined lines, insert a single space unless the left side is empty or already ends in whitespace, or the right side is empty or starts with `)`.
   - Support `gJ` (`add_spaces = false`) in `Pending::G` (Normal & Visual) to join lines without modifying whitespace.
   - Support Visual-mode `J` and `gJ` (`visual_join_lines`) joining all selected lines (or current + next if single line) and returning to Normal mode.
   - Record `J` / `gJ` in `last_edit_keys` so `.` dot-repeat works.
2. Add comprehensive e2e test `e2e_vim_join_lines_normal_visual_and_gj` covering `J`, `3J`, empty lines, trailing whitespace, `)` rule, last-line no-op, atomic undo, dot-repeat `.`, `gJ`, and Visual `J`/`gJ`.
