# Plan: Fix Next/Previous Diagnostic Skipping Words on Same Line

## Root Cause
`Editor::jump_diagnostic` in `crates/vee-editor/src/editor.rs` only compared `d.line > cur_line` (forward) and `d.line < cur_line` (backward), ignoring column offsets (`d.col`). Whenever multiple diagnostics (such as multiple misspelled words from `vee-spell`) existed on the same line, `]d` and `[d` skipped all remaining diagnostics on that line.

## Fix
1. Extract both `(cur_line, cur_col)` from the primary cursor position in `jump_diagnostic`.
2. Sort filtered diagnostics by `(d.line, d.col)` (preserving severity ordering for ties).
3. Compare `(d.line, d.col) > (cur_line, cur_col)` when jumping forward and `(d.line, d.col) < (cur_line, cur_col)` when jumping backward, picking the highest-severity diagnostic at the matched `(line, col)` position and wrapping around at buffer boundaries.
4. Add unit tests verifying forward, backward, and wrap-around navigation across multiple diagnostics on the same line and across multiple lines.
