# Plan: Add `vij` / `aj` / `iq` / `aq` Any-Quote Text Object

1. In `crates/vee-core/src/motion.rs`, handle `'j' | 'q'` in `text_object_range` via `any_quote_text_object(rope, pos, inner)`:
   - Scans unescaped `"`, `'`, and `` ` `` pairs on the current line.
   - Prefers the innermost quote pair enclosing `pos`; otherwise selects the nearest upcoming quote pair on the line.
   - Works automatically in Visual (`vij`, `vaj`, `viq`, `vaq`) and Operator-pending (`dij`, `cij`, `yij`, `daj`, ...) modes.
2. Add unit tests in `vee-core` and an E2E test in `vee-editor` verifying `vij`, `vaj`, and `dij` across `"..."`, `'...'`, `` `...` ``, and nested quotes.
