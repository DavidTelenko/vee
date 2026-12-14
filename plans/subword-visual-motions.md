# Plan: Subword Visual Motions (`vis`, `vas`)

## Goal
Support `vis` (select inner subword) and `vas` (select around subword), as well as operator-pending (`dis`, `das`, `cis`, `cas`, `yis`, `yas`) and surround (`ysis`/`ysas`) via the unified `text_object_range` API, matching `nvim-various-textobjs`'s `subword` semantics and `vee`'s existing `nvim-spider` subword segmentation.

## Changes
1. **`crates/vee-core/src/motion.rs`**:
   - Extract `next_subword_end(chars: &[char], start: usize) -> usize` from `spider_line_tokens_into` so spider motions and subword text objects share one subword boundary definition.
   - Add `subword_text_object(rope: &Rope, pos: usize, inner: bool) -> Option<(usize, usize)>`:
     - Scans alphanumeric subwords on the current line.
     - Selects the subword containing `pos`, or if `pos` is not on a subword (e.g. on `_`, `-`, or whitespace), selects the nearest upcoming subword on the same line.
     - For `inner == false` (`as`), includes a trailing `_` or `-` if present, otherwise a leading `_` or `-` if on the last segment of a snake_case / kebab-case word (matching `nvim-various-textobjs`).
   - Wire `'s' => subword_text_object(rope, pos, inner)` in `text_object_range`.
2. **`crates/vee-editor/src/which_key.rs`**:
   - Add `item("s", "Subword")` to the text-object which-key hints.
3. **Tests**:
   - Unit tests in `vee-core` covering camelCase, PascalCase, snake_case, kebab-case, SCREAMING_SNAKE_CASE, acronyms (`XMLHttpRequest`), digits, single-char subwords, and cursor on separator/whitespace.
   - E2E tests in `vee-editor` covering `vis`, `vas` (Visual selection + delete/yank) and `dis`/`das` operator-pending motions.
