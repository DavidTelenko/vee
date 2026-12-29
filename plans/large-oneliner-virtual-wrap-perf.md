# Plan: High-Performance Virtual Wrapping & Windowed Highlighting for Large One-Liner Files

## Problem
On really large single-line files (e.g., 500 KB–5 MB minified JSON, JS, HTML, CSS, or logs):
1. `motion::wrap_line_row_starts` allocates a `Vec<usize>` and scans the **entire** line on every frame, scroll adjustment, and vertical motion (`j`/`k`/`zz`).
2. `Editor::render` passes `line_to_byte(start_line)..line_to_byte(end_line)` to Tree-sitter `highlights_in_range` — for a 1-line file, that highlights **every byte in the entire file** on open and on every edit, producing hundreds of thousands of `HighlightSpan`s.
3. `render_buffer_in_rect` linearly scans `highlights` from index 0, scans from col 0 to `scroll_col` and past `x >= w` in nowrap mode, and computes `trail_start_char` from the far end of the line.
4. `apply_tx_to_buffer` gates live `refresh_git_signs` only on `line_count() <= 2_000`, so a 1-line 2 MB file allocates a full 2 MB `String` diff on every keystroke.

## Design: Treat Giant Lines as Virtual Multi-Line Buffers

### 1. `LineWrapLayout` in `crates/vee-core/src/motion.rs`
- Introduce `pub const VIRTUAL_WRAP_LINE_THRESHOLD: usize = 4_096` and `pub enum LineWrapLayout`:
  - `WordBreaks { vis_len, breaks: Vec<usize> }` for normal lines (`<= 4,096` chars) — preserves exact word-boundary wrapping.
  - `VirtualFixed { vis_len, row_chars, row_count }` for giant lines (`> 4,096` chars) — **zero heap allocation, O(1) arithmetic** (`row = col / row_chars`, `row_start = row * row_chars`, `row_count = vis_len.div_ceil(row_chars)`). Pure ASCII uses `row_chars = wrap_width` in O(1); non-ASCII samples up to 256 chars and uses `(wrap_width / 2).max(1)` if wide glyphs are present.
- Update `move_down_wrapped_folded`, `move_up_wrapped_folded`, `step_visual_back_folded`, and `visual_rows_between_folded` to use `LineWrapLayout::for_line`.

### 2. Windowed Viewport Byte-Range Highlighting (`crates/vee-editor/src/editor/render.rs`, `crates/vee-syntax/src/lib.rs`)
- Compute the exact **visible byte window** per pane (`visible_viewport_byte_range`):
  - For normal lines, keeps `line_to_byte(start_line)..line_to_byte(end_line)`.
  - For giant lines (`> VIRTUAL_WRAP_LINE_THRESHOLD`), slices strictly to the visible wrapped virtual rows (`scroll_sub_row .. scroll_sub_row + text_h`) or visible horizontal columns (`scroll_col .. scroll_col + text_w`) plus a small ±512-byte token boundary margin!
- Key `Editor::highlight_cache` on `(buf.version, start_byte, end_byte)` so scrolling within a giant line smoothly shifts the small highlighted window in microseconds without ever highlighting the whole line.
- In `vee-syntax::SyntaxState::highlights_in_range`:
  - Clamp captured spans to `byte_range.start..byte_range.end` so enclosing root/container nodes don't produce out-of-viewport ranges.
  - Avoid O(N) `RopeSlice::to_string()` allocation in `eval_general_predicates` (`any-of?` / `not-any-of?`) when node byte length matches none of the candidate strings.
- Gate live per-keystroke `refresh_git_signs` in `apply_tx_to_buffer` on `b.line_count() <= 2_000 && b.rope.len_bytes() <= 256 * 1024`.

### 3. O(viewport) Rendering (`crates/vee-ui/src/viewport.rs`)
- Use `LineWrapLayout::for_line` in `render_buffer_in_rect` (zero-allocation O(1) virtual row breaks for giant lines).
- In nowrap mode (`!wrap && line_previews.is_empty() && conceal_chars == 0`), seek directly to `buf.scroll_col` via `line_slice.chars_at(start_char_in_line)` and `break` as soon as `x >= w`.
- Binary-search `span_idx` into `highlights` at line start (`partition_point`) instead of O(H) linear sweep.
- Skip end-of-line `trail_start_char` scan when the end of a giant line is off-screen, and skip `line_leading_indent` when `start_char_in_line > 0`.

### 4. Tests & Benchmarks
- Unit tests in `vee-core`, `vee-ui`, and `vee-editor` verifying virtual wrapping navigation (`j`/`k`), scroll clamping, nowrap horizontal scrolling, and windowed Tree-sitter highlighting on a large single-line file.
- Criterion benchmarks in `vee-core/benches/core_bench.rs`, `vee-ui/benches/ui_bench.rs`, and `vee-editor/benches/editor_bench.rs` covering 1 MB single-line virtual navigation, viewport render, windowed highlighting, and keystroke-to-frame latency.
- Add a 1 MB single-line case to `scripts/bench-vs-helix.sh` and compare against Helix (`hx`).
- Move completed item from `TODO.md` to `HISTORY.md` and commit.
