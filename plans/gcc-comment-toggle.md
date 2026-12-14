# Plan: `gcc` Comment Toggle Motion

## Problem
`vee` has no built-in `gcc` / `gc` line-comment toggle motion.

## Fix
1. **`crates/vee-editor/src/editor.rs`**:
   - Add `Operator::Comment` to `Operator`.
   - Handle `c` in Normal `Pending::G` (`gc` -> `Pending::Operator { op: Operator::Comment, op_count }`), doubled `c` in `handle_operator_motion` (`gcc` -> `apply_linewise_operator(Operator::Comment, count)`), and `c` in Visual `Pending::G` (`gc` -> `apply_visual_comment()`).
   - Add `comment_tokens_for_language(lang: Option<&str>) -> Option<(&'static str, &'static str)>` covering all supported languages (`//`, `#`, `--`, `"`, `<!-- -->`, `/* */`).
   - Implement `apply_comment_line_ranges(line_ranges)`:
     - Ignores blank lines unless all target lines are blank.
     - Uncomments if all non-blank lines already start with `prefix` (and end with `suffix` when non-empty); otherwise comments at minimum common indentation.
     - Single undoable `Transaction`.
2. **`crates/vee-editor/src/which_key.rs`**: Add `c` -> `"Comment"` under `Pending::G`.

## Tests
- `e2e_gcc_and_visual_gc_toggle_comments_across_languages`: verifies `gcc` comment/uncomment on Rust (`//`), Python (`#`), Lua (`--`), HTML (`<!-- -->`), `2gcc` with mixed indentation, visual `gc`, and single-step undo.
