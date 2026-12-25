# Plan: Fix `z=` to Trigger Spelling Suggestions (Even for Correct Words)

## Goal
Rebind `z=` from fold toggling (`za` remains fold toggle) to triggering spelling suggestions for the word under the cursor (or visual selection), working even when the word is spelled correctly and regardless of whether `vee-spell` LSP is attached to the active buffer.

## Changes
1. **`crates/vee-spell`**:
   - Add `word_at_position(line, line_idx, utf16_col)` and `word_at_range(line, line_idx, start_col, end_col)` in `tokenizer.rs` (handling UTF-16 columns, apostrophes, and camelCase sub-words without filtering by `min_word_length`).
   - Add `SpellEngine::word_span_at_line(...)` and improve `SpellEngine::suggest(...)` to fall back to `max_dist = 2` for short words if `max_dist = 1` yields no candidates.
   - Export `CODE_ACTION_KIND_SPELL = "quickfix.spell"` and `CMD_ADD_USER_WORD` / `CMD_ADD_PROJECT_WORD` from `vee_spell`.
   - In `lsp.rs` `build_code_actions`:
     - Respect `context.only` (avoid emitting spell quickfixes for non-quickfix requests like `refactor.extract`).
     - When `context.only` contains `"quickfix.spell"`, emit up to 9 suggestions even if the word under the cursor has no diagnostic (i.e. is already spelled correctly), extracting the word at the requested position/range. Omit "Add to dictionary" actions when the word is already valid.
2. **`crates/vee-editor`**:
   - Add `KeyAction::SpellSuggest` (`"spell_suggest"` / `"spell_suggestions"`) in `keymap.rs`.
   - Update `Pending::Z` in both Normal and Visual modes so `z=` calls `self.spell_suggestions(is_visual).await` while `za` stays `toggle_fold_at_cursor()`.
   - Update `which_key.rs` so `z=` is documented as `"Spell suggestions"` and `za` as `"Toggle fold"`.
   - Implement `Editor::spell_suggestions(&mut self, is_visual: bool)`:
     - Prefer an attached `"vee-spell"` LSP client (`code_actions` with `only: Some(&[CODE_ACTION_KIND_SPELL])`).
     - Fall back to a lazily cached in-process `SpellEngine` (invalidated on `restart_spell_lsp` and `reload_config_from_dir`) so `z=` also works in unsaved buffers or when `require_root_markers = true` omits the LSP.
     - Always open the `"Spell Suggestions"` menu (`open_code_action_menu`) without auto-applying a single candidate, supporting local/unnamed buffer edits and dictionary commands cleanly.
3. **Tests & Verification**:
   - Add unit tests in `vee-spell` for `word_at_position`, `suggest` on correct words, and LSP `codeAction` with `only: ["quickfix.spell"]` on both correct and misspelled words.
   - Update the fold test in `vee-editor` to use `za` and add end-to-end tests for `z=` on correct words, misspelled words, visual selections, and unnamed buffers.
   - Run `RUSTFLAGS="-D warnings" cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, and `./scripts/bench-vs-helix.sh`.
