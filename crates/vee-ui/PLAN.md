# vee-ui Plan: Fix Rare Lingering Buffer Text (`Surface::flush` & Wide/Non-ASCII Cell Integrity)

## Root Cause
`Surface::flush` elides `cursor::MoveTo` escapes for contiguous changed cells on the same row by assuming every emitted `char` advances the terminal cursor by exactly 1 column (`last_pos = Some((x, y))`).
When a row contains any non-ASCII glyph whose terminal display width differs from 1 (e.g. Nerd Font icons, emojis, CJK, combining/zero-width marks), a control character, a wide continuation sentinel `'\0'`, or a write in the rightmost column (`x == width - 1`, terminal pending-wrap state):
1. The terminal's real cursor position desyncs from `last_pos` by ±1 column.
2. Subsequent contiguous clearing spaces stop 1 column short (or shift by 1), leaving a single character (e.g. a trailing `;`) from the previous buffer lingering on the terminal while `Surface::previous` believes that cell was overwritten with `' '`.
3. Additionally, `Surface::set`, `Surface::put_str`, and `viewport::render_buffer_in_rect` did not maintain 2-column wide-char continuation cells (`'\0'`) or sanitize raw control characters.

## Changes
- [x] `crates/vee-ui/src/surface.rs`:
  - Sanitize raw control characters in `Surface::set` (other than internal `'\0'` continuation sentinel) to `' '`.
  - Maintain wide-character cell invariants in `Surface::set` (overwriting a `'\0'` continuation cell clears the left half; overwriting the left half clears the right `'\0'` continuation cell).
  - Update `Surface::put_str` to respect `UnicodeWidthChar::width` (skip zero-width chars, write `'\0'` continuation cell for width-2 chars, avoid writing width-2 chars in the rightmost column).
  - Fix `Surface::flush`:
    - Only preserve `last_pos = Some((x, y))` after printable ASCII (`0x20..=0x7E`) not in the rightmost column (`x + 1 < width`). For any non-ASCII char, continuation sentinel `'\0'`, or rightmost column, set `last_pos = None` so the next changed cell emits an explicit `cursor::MoveTo(x, y)`.
    - When a previously non-ASCII cell changes, invalidate the adjacent right cell (`x + 1`) if unchanged so terminals that rendered an ambiguous/Nerd-Font glyph across 2 columns never leave residual pixels/characters.
- [x] `crates/vee-ui/src/viewport.rs`:
  - Respect `UnicodeWidthChar::width` in `render_buffer_in_rect` so wide buffer characters write a `'\0'` continuation cell and advance `x += 2`, and zero-width characters do not desync column positions.
- [x] Tests & Benchmarks:
  - Add unit tests in `crates/vee-ui/src/surface.rs` verifying:
    - Explicit `MoveTo` is emitted after non-ASCII / wide / rightmost-column cells so trailing characters like `;` from a previous buffer can never linger.
    - Changing a non-ASCII cell invalidates its right neighbor for clean terminal redraw.
    - Control characters are sanitized and wide-char half-overwrites clean up cleanly.
  - Run `cargo test --workspace`, `cargo bench -p vee-ui`, and `./scripts/bench-vs-helix.sh`.
