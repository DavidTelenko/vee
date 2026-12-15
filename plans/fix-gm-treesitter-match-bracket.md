# Plan: Tree-sitter-aware `gm` / `%` Bracket Matching

## Root Cause
`motion::match_bracket` in `crates/vee-core/src/motion.rs` performs a plain-text character scan with no syntax awareness. When matching `{`/`}` (or other brackets) across a file containing unbalanced brackets inside string literals, char literals, or comments (e.g. `}` on the last line of `crates/vee-editor/src/editor.rs`), depth hits 0 inside a string/comment instead of at the real syntax counterpart.

## Changes
1. **`crates/vee-core/src/motion.rs`**:
   - Extract `match_bracket_at_in_range<F>(rope, start, range, skip)` so `match_bracket` and syntax-aware callers share the same scanning logic without duplication.
2. **`crates/vee-syntax/src/lib.rs`**:
   - Add `SyntaxState::has_tree(&self) -> bool` and `SyntaxState::match_bracket(&self, rope: &Rope, char_pos: usize) -> Option<usize>`:
     - Strategy A: When the bracket is a code token (not inside a string/comment/char/regex literal), find its matching sibling delimiter directly in the Tree-sitter AST parent (O(log N) lookup, handles nested scopes, macros, `<T>` type arguments, and avoids false matches on operators like `->`, `=>`, `a < b`).
     - Strategy B: When inside a string/comment/char/regex node, scan strictly within that literal's byte range so brackets inside a string match within that string and never leak out. When in code under an `ERROR` node / incomplete parse, fall back to `match_bracket_at_in_range` while skipping positions inside strings/comments/chars/regexes.
3. **`crates/vee-editor/src/editor.rs`**:
   - Add `Editor::match_bracket_in_active_buffer` and `Editor::move_cursors_to_matching_bracket`.
   - Route `KeyAction::MatchBracket`, Normal/Visual `gm` and `%`, Operator-pending `%` and `gm`, and Surround-add `%` through the Tree-sitter-aware helper (falling back to plain-text `motion::match_bracket` when no Tree-sitter tree is available).
4. **Tests & Benchmarks**:
   - Unit tests in `crates/vee-syntax/src/lib.rs` (including real `editor.rs` last-line `}` regression, strings/raw strings/chars/comments, brackets inside strings, `<T>` vs `a < b` / `->`, `ERROR` fallback).
   - E2E test in `crates/vee-editor/src/editor.rs` verifying `gm` on Rust code with `{`/`}` in strings and comments.
   - Benchmark in `crates/vee-syntax/benches/syntax_bench.rs` comparing Tree-sitter `match_bracket` vs plain-text scan.
5. **Update `TODO.md`**, commit with co-author, and send `notify-send`.
