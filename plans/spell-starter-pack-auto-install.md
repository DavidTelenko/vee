# Plan: Auto-Install Starter-Pack Spell Dictionaries on Editor Launch

## Goal
Automatically install missing starter-pack CSpell dictionaries (`en_US`, `software-terms`, `companies`, `filetypes`) in the background when launching `vee` without them, without blocking startup or breaking offline/test environments.

## Changes
1. **`crates/vee-spell/src/manager.rs` & `lib.rs`**:
   - Add `missing_starter_dictionaries(search_dirs: &[PathBuf]) -> Vec<&'static str>` returning any dictionaries in `DEFAULT_BUNDLE_DICTS` not yet found in `search_dirs` (matching both `vee` and Mason `@cspell/dict-*` layouts).
2. **`crates/vee-editor/src/config.rs` & `examples/config/config/spell.toml`**:
   - Add `auto_install_starter_pack: bool` (default `true`) to `SpellConfig` and document it in `examples/config/config/spell.toml`.
   - Add `SpellConfig::missing_starter_dictionaries(&self) -> Vec<&'static str>` respecting `enabled` and `auto_install_starter_pack`.
3. **`crates/vee-editor/src/editor.rs` & `src/main.rs`**:
   - Add `Editor::ensure_starter_spell_dictionaries(&mut self) -> Vec<String>` which checks `self.config.spell.missing_starter_dictionaries()` and kicks off non-blocking background `install_spell_dictionary` jobs for any missing starter-pack dictionaries.
   - Call `editor.ensure_starter_spell_dictionaries()` during interactive startup in `src/main.rs`.

## Verification
- Unit tests in `crates/vee-spell/tests/spell_tests.rs` and `crates/vee-editor/src/editor.rs` verifying:
  - Empty dir reports all 4 starter-pack dicts as missing.
  - Partially populated dir (e.g. only `en_US`) reports only the remaining 3 dicts.
  - Fully populated dir (or `enabled = false` / `auto_install_starter_pack = false`) reports empty.
- `cargo test -p vee-spell`, `cargo test -p vee-editor spell`, `cargo clippy -p vee-spell --all-targets -- -D warnings`.
