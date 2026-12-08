# Plan: Prioritize Diagnostics Over Git Signs and Left-Align Sign Column

1. `crates/vee-ui/src/viewport.rs`:
   - In `render_buffer_in_rect`, render all signcolumn entries left-aligned at `ox` (col 0), leaving `ox + 1` (col 1) empty so there is always at least one empty column between signs and code/line numbers.
   - Prioritize diagnostics (highest severity first: Error > Warning > Info > Hint) over git status signs at `ox` (col 0).
   - Add unit test `signcolumn_prioritizes_diagnostics_over_git_and_leaves_padding_column` verifying priority and empty padding column with `show_line_numbers = false`.
