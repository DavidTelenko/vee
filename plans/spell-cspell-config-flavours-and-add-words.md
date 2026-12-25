# Plan: Support All CSpell Config Flavours & `addWords: true` Project Dictionaries

## Goal
1. Respect all official CSpell configuration file flavours and locations (JSON, JSONC, YAML, YML, TOML, dot-prefixed variants, `cspell.config.*`, `.cspell.config.*`, `.vscode/cspell.*`, `.config/cspell.*`, and `package.json`'s `"cspell"` key).
2. Load project `dictionaryDefinitions` and `customDictionaries` (resolving relative paths against the config directory and honoring `addWords: true` and `noSuggest: true`).
3. Adjust the "Add to dictionary" code action in both `vee-spell` LSP and `vee-editor`'s local `z=` fallback so it:
   - Offers `Add "<word>" to dictionary "<name>"` for active project dictionaries configured with `addWords: true`, writing directly to that dictionary file (preserving existing comments/order) and updating in-memory state immediately.
   - Updates project config files in their native format (JSON/JSONC, YAML/YML, TOML, or `package.json`'s `"cspell"` section) with an accurate action title showing the actual config filename.

## Changes
1. **Dependencies (`Cargo.toml`, `crates/vee-spell/Cargo.toml`)**:
   - Add `serde_yaml_ng = "0.10"` to `[workspace.dependencies]` and add `serde_yaml_ng` and `toml` to `crates/vee-spell`.
2. **`crates/vee-spell/src/config.rs`**:
   - Define `CSPELL_CONFIG_SEARCH_PLACES` and `CSPELL_ROOT_MARKERS` covering all official CSpell config locations (`package.json`, `.cspell.json`, `cspell.json`, `.cSpell.json`, `cSpell.json`, `.cspell.jsonc`, `cspell.jsonc`, `.vscode/*`, `.cspell.config.*`, `cspell.config.*`, `.cspell.{yaml,yml,toml}`, `cspell.{yaml,yml,toml}`, `.config/*`).
   - Add `CspellConfigFormat` (`Json`, `Yaml`, `Toml`, `PackageJson`) and parse all formats into `RawCspellConfig`, skipping `package.json` files without a `"cspell"` key.
   - Parse `dictionaryDefinitions`, `customDictionaries`, and `noSuggestDictionaries` into `CspellDictionaryDefinition` (handling `path` + `file` joining, `~` / `${workspaceFolder}` / `${cwd}` expansion, relative-to-config resolution, `addWords`, `noSuggest`, inline `words`/`flagWords`, and `default_enabled`).
   - Add `CspellProjectConfig::writable_dictionaries(language_id)` returning active (or fallback non-negated) `addWords: true` file-backed dictionaries, and `CspellProjectConfig::display_name()` for code action titles.
   - Add `add_word_to_custom_dict(path, word)` (preserves comments/order, deduplicates case-insensitively, creates parent dirs).
   - Upgrade `add_word_to_project_config` to write in the target file's native format (JSON/JSONC, YAML/YML, TOML, or `package.json` `"cspell.words"`).
   - Add `package_json_has_cspell_config(path)` helper for root-marker detection.
3. **`crates/vee-spell/src/trie.rs`, `engine.rs`, `lsp.rs`, `lib.rs`**:
   - Add `Trie::insert_word(&mut self, word: &str)` helper.
   - Load project `dictionaryDefinitions` / `customDictionaries` in `SpellEngine::load` (honoring `noSuggest` during suggestions/completions, and registering empty tries for not-yet-created `addWords: true` files).
   - Add `SpellEngine::add_dictionary_word_in_memory(&mut self, dict_name: &str, word: &str)` and `SpellEngine::writable_dictionaries(language_id)`.
   - Add `CMD_ADD_TO_DICTIONARY = "vee-spell.addToDictionary"` to `executeCommandProvider` and handle it in `lsp.rs`.
   - Update `build_code_actions` to emit `Add "<word>" to dictionary "<name>"` for each writable `addWords: true` dictionary, plus `Add "<word>" to user dictionary` and `Add "<word>" to project <config_name>`.
4. **`crates/vee-editor/src/config.rs`, `editor.rs`, `examples/config/config/spell.toml`**:
   - Sync `DEFAULT_CSPELL_ROOT_MARKERS` with `vee_spell::CSPELL_ROOT_MARKERS` and check `package.json` `"cspell"` key in `SpellConfig::has_root_marker`.
   - Update local `z=` fallback in `editor.rs` to offer and execute `CMD_ADD_TO_DICTIONARY` for `addWords: true` project dictionaries and use the actual project config filename in titles.
5. **Tests & Verification**:
   - Add comprehensive tests in `vee-spell` for YAML/YML/JSON/JSONC/TOML/dot-variant/`.config/`/`.vscode/`/`package.json` discovery & parsing, `addWords: true` dictionary loading + code action + LSP `executeCommand`, format-preserving `add_word_to_project_config` (JSON, YAML, TOML, `package.json`), and `noSuggest`.
   - Add tests in `vee-editor` for expanded root markers (`.config/cspell.yaml`, `.cspell.config.yml`, `package.json` with/without `"cspell"`) and local `z=` `addWords: true` code action execution.
   - Run `RUSTFLAGS="-D warnings" cargo test --workspace`, clippy on modified crates, `./scripts/bench-vs-helix.sh`, and `cargo install --path .`.
