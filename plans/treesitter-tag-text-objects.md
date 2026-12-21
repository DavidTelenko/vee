# Plan: Tree-sitter Tag Text Objects (`vat`/`vit`) and Tag Navigation (`]t`/`[t`)

## Goal
Implement Tree-sitter-powered tag text objects (`it` / `at`) for all operators (`v`, `d`, `c`, `y`, surround `ys`), repeated parent-tag expansion in Visual mode, empty tag handling (`cit` enters Insert mode inside; `vit` collapses inside without selecting), JSX fragments (`<>...</>`) and HTML void/self-closing elements, plus `]t` / `[t` tag navigation.

## Changes
1. **`crates/vee-syntax/src/lib.rs`**:
   - Add `TagElementBounds`, `extract_tag_element_bounds`, `SyntaxState::tag_text_object_at`, and `SyntaxState::tag_jump_target` (strictly Tree-sitter AST based; returns `None` when no parser/tree is active).
   - Handle paired elements (`html`, `xml`/`svg`, `tsx`/`jsx`, `svelte`, `vue`, `astro`, `heex`), JSX fragments (`<>...</>`), HTML void tags (`<br>`, `<img>`, `<input>`), self-closing tags (`<Foo />`), forward-on-line lookup, and strict ancestor expansion for repeated `vat`/`vit`.
   - Add unit tests pinning HTML, XML/SVG, TSX, JSX fragments, void/self-closing elements, empty tags, nested expansion, and `]t`/`[t`.
2. **`crates/vee-editor/src/editor.rs` & `crates/vee-editor/src/which_key.rs`**:
   - Extract shared `Editor::resolve_text_object_range` used by `apply_operator_text_object`, `compute_text_object_ranges`, and `select_visual_text_object`.
   - Track `visual_tag_selected` on `Editor` so repeated `vat`/`vit` in Visual mode expands outward to enclosing parent tags (even for 1-char tag bodies).
   - Handle zero-width inner ranges on empty tags (`<div></div>`): `cit` places cursor inside and enters Insert mode; `vit` collapses cursor inside and exits Visual mode.
   - Add `Editor::jump_tag(forward, visual)` wired to `]t` and `[t` in Normal and Visual modes, plus `which_key.rs` entries.
   - Add E2E tests covering `vat`/`vit`, repeated expansion, `dit`/`dat`/`cit`/`cat`/`yit`/`yat`, empty tags, void/self-closing tags, JSX fragments, `]t`/`[t`, and parser-less no-op.
