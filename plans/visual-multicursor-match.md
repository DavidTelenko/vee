# Plan: Visual Mode `M` Multicursor Regex Match

1. **Range-scoped regex search in `crates/vee-core/src/motion.rs`**:
   - Add `pub fn search_rope_in_ranges(rope: &Rope, ranges: &[(usize, usize)], pattern: &str, opts: SearchOptions) -> Result<Vec<(usize, usize)>, String>` reusing `preprocess_search_pattern`, `is_plain_literal`, and `regex::RegexBuilder` (multi-line mode, `ignore_case`/`smart_case`, `\c`/`\C`).
   - Only scan the requested char ranges (O(selection) instead of O(file)), using zero-alloc `.as_str()` on single-chunk `RopeSlice`s and fast-path plain literal matching when applicable.
2. **Keymap action & command prompt in `crates/vee-editor`**:
   - Add `KeyAction::MulticursorMatch` (`"multicursor_match"`) in `crates/vee-editor/src/keymap.rs`.
   - Add `VisualKind { Char, Line, Block }` and `CmdKind::MulticursorMatch { visual_kind }` in `crates/vee-editor/src/editor.rs`.
   - Bind `M` in visual mode (`Visual`, `VisualLine`, `VisualBlock`) and `KeyAction::MulticursorMatch` to `Editor::start_multicursor_match()`.
   - Render `Match: <pattern>` in the command line while preserving the underlying visual selection highlight and showing live regex match highlights via `incsearch_matches`.
   - On `<Esc>` or empty `<Backspace>`, restore the previous visual mode without losing the selection.
   - On `<Enter>`, create a `CursorSet` with one cursor per match (`Cursor::selection(ms, me - 1)` for non-empty matches, `Cursor::point(ms)` for zero-width matches like `^`) and enter `Mode::Visual` so the user can immediately edit (`c`, `d`, `I`, `A`, etc.) or `<Esc>` to Normal multicursors.
   - Preserve selection and report a status message on invalid regex or zero matches.
3. **Tests & Benchmark**:
   - Unit tests in `crates/vee-core/src/motion.rs` for `search_rope_in_ranges` (regex, multi-range, zero-width, case sensitivity, UTF-8, invalid regex).
   - E2E tests in `crates/vee-editor/src/editor.rs` covering Visual, VisualLine, VisualBlock, live preview highlights, `<Esc>` cancel, invalid regex, zero matches, chained `M` on existing multicursors, and simultaneous edit after `M`.
   - Benchmark `search_rope_in_ranges` in `crates/vee-core/benches/core_bench.rs` and compare against helix.
4. **Update `TODO.md`** to check off the item and commit.
