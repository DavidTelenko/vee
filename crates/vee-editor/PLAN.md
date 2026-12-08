# Plan: Fix Count Prefix Across Motions and Actions

1. In `crates/vee-editor/src/editor.rs`:
   - `paste(after, count)`: repeat pasted text `count` times in a single atomic transaction for both linewise (`10p`/`10P`) and charwise (`10p`/`10P`) pastes.
   - `Pending::Operator { op, op_count }`: store operator-prefix count separately from motion-prefix count and multiply them (`count1 * count2`, so `2d3w` deletes 6 words instead of concatenating to `23`).
   - `Pending::ReplaceChar`: honor `count` (`5rx` replaces 5 chars on the current line and lands on the last replaced char).
   - `join_lines(count)`: honor `count` (`3J` joins 3 lines = 2 joins).
   - `apply_operator_to_eol(op, count)`: honor `count` (`2D`/`2C`/`2Y` operates through EOL of `count - 1` lines below).
   - `Ctrl-r` / `Alt-r` (redo), `n`/`N`/`*`/`#`, and `.` (dot repeat): honor `count`.
   - Clear leftover `self.count` on `Pending::OperatorTextObj` so counts do not leak.
2. Add E2E tests covering `10p` (charwise & linewise), `3P`, `5rx`, `3J`, `2D`, `2d3w`, `3n`, and `3.`.
