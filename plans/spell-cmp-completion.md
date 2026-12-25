# Plan: Spell Checker Autocompletion Target in `cmp`

## Goal
Add a configurable `"spell"` autocompletion source to `cmp` that surfaces the top N (default 5, configurable via `max_item_count`) dictionary prefix completions and spelling suggestions from `vee-spell` without duplicating dictionary memory in the editor process.

## Architecture
1. **`crates/vee-spell/src/trie.rs`**:
   - Add `Trie::complete_prefix(&self, prefix: &str, limit: usize) -> Vec<String>` using bounded BFS from the matched prefix node (checking exact case, lowercase, and `~` case-insensitive subtree), skipping control edges (`!`, `+`, `:`, `~`), so shorter words rank naturally before longer derivatives.
2. **`crates/vee-spell/src/engine.rs`**:
   - Add `SpellEngine::complete(&self, prefix: &str, language_id: Option<&str>, limit: usize) -> Vec<String>` merging user words, project words, active dictionary prefix matches, and `suggest()` fallback when fewer than `limit` prefix matches are found.
3. **`crates/vee-spell/src/lsp.rs`**:
   - Advertise `completionProvider: {}` in `initialize` capabilities.
   - Handle `textDocument/completion`: extract the word prefix immediately before `(line, character)` and return top dictionary completions (`kind: 1`, `detail: "spell"`).
4. **`crates/vee-ui/src/viewport.rs`**:
   - Add `CompletionKind::Spell` with Nerd Font icon `'󰓆'`, label `"Spell"`, and string highlight color.
5. **`crates/vee-editor/src/config.rs`**:
   - Add default `"spell"` source to `CmpConfig::default()` (`group_index: 3`, `priority: 300`, `keyword_length: Some(3)`, `max_item_count: Some(5)`, `enabled: true`).
6. **`crates/vee-editor/src/cmp.rs` & `crates/vee-editor/src/editor.rs`**:
   - Add `spell_items` to `CompletionContext` and `"spell"` source handling (`collect_spell_source`) in `cmp.rs`, respecting `max_item_count`, `keyword_length`, and `enabled`.
   - In `Editor::trigger_cmp`, route `"vee-spell"` client completion results into `spell_items` separately from regular `"lsp"` clients.

## Verification
- Unit tests in `crates/vee-spell/tests/spell_tests.rs` for `Trie::complete_prefix`, `SpellEngine::complete` (prefix + typo fallback), and LSP `textDocument/completion`.
- Unit tests in `crates/vee-editor/src/cmp.rs` for `"spell"` source ranking, top-N (`max_item_count`) truncation, and `CompletionKind::Spell`.
- `cargo test -p vee-spell && cargo test -p vee-editor cmp && cargo clippy -p vee-spell --all-targets -- -D warnings`.
