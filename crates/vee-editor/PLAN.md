# Plan: Fix Hop Symbol Offset in Oil File Browser

1. In `crates/vee-ui/src/viewport.rs` (`render_pane` step 3b):
   - When rendering `opts.hop_hints` in an Oil buffer (`is_oil`), compute the line's concealed ID prefix length via `parse_oil_display_line(...).id_prefix_bytes` and subtract it from `hint.col` (`vis_col = hint.col.saturating_sub(conceal)`) before calculating `x0 = gutter_w + (vis_col - buf.scroll_col) as u16`.
2. In `crates/vee-editor/src/editor.rs` (`start_hop_word`, `start_hop_char1`, `start_hop_lines`, `start_hop_pattern`):
   - When the active buffer is `BufferKind::Oil(_)`, skip the concealed `/NNN ` prefix (`Self::oil_line_prefix_len(&buf.rope, line_idx)`) so hop targets only visible entry names (and `sl` targets the first visible character of each entry).
3. Add an E2E test `e2e_hop_in_oil_aligns_labels_with_visible_filenames` in `crates/vee-editor/src/editor.rs` that opens Oil, triggers `sd`, `sf`, and `sl`, renders to a `Surface`, and asserts every hop label cell aligns exactly with the visible filename column (no +5 offset) and jumps to the exact character.
4. Run workspace tests, mark task done in `TODO.md`, and commit with co-author.
