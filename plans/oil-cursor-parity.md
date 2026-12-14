# Plan: Normal-Buffer-Identical Cursor Behavior in Oil Buffers

1. **Preserve `sticky_col` in `clamp_oil_cursors`**:
   - Stop wiping `c.sticky_col` when clamping oil cursors.
2. **Visible-column vertical motions in oil buffers**:
   - Add `oil_move_vertical` helper in `crates/vee-editor/src/editor.rs` that tracks `sticky_col` in visible-column coordinates (offset by `oil_line_prefix_len` per line), so `j`, `k`, `<Up>`, `<Down>`, `G`, `gg`, `<C-d>`, `<C-u>`, `<C-f>`, `<C-b>` move straight vertically across lines with different prefix lengths (`../`, `/001 file`, `new_file`).
3. **Word & find-char motions across concealed `/NNN ` prefixes**:
   - `b` / `B` (and `ge` / `gE`): when at the start of the visible filename (`head <= line_start + prefix`), start backward word search from `line_start` so cursor moves to the previous line's last word instead of getting stuck.
   - `e` / `E`: when crossing onto a new line and landing inside the concealed prefix, advance to the end of the first visible word on that line.
   - `f` / `F` / `t` / `T` / `;` / `,`: ignore matches inside the concealed `/NNN ` prefix (treat as not found).
4. **Protect concealed prefix in charwise operators and `X`**:
   - Clamp charwise (non-linewise) operator ranges in `apply_operator_ranges` (`d0`, `c0`, `d^`, `c^`, `db`, `dh`, `dF`, etc.) to `line_start + prefix` while keeping linewise operators (`dd`, `yy`) full-line.
   - Protect `/NNN ` prefix in Normal-mode `X`.
5. **E2E tests**:
   - Add comprehensive E2E test `e2e_oil_cursor_behavior_matches_normal_buffers` covering visible-column `j`/`k` + `sticky_col` across `../`, `/001 ...`, and unsaved entries; `b`/`w`/`e` across lines; `F`/`T` ignoring concealed prefix; `d0`/`c0`/`X` protecting prefix; and `I`/`A`/`$`/`0`/`^`.
