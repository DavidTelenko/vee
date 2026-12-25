# Plan: Tree-sitter & Spell `languages` Auto-Install Semantics

## Goal
Change `[treesitter].languages` and `[spell].languages` from allowlists into declarative install lists:
1. Any language/dictionary listed in `languages` that is **not** present in the configured search/install directories is automatically installed in the background when `vee` loads.
2. Any parser/dictionary **not** listed in `languages` that **is** present in the configured directories is still loaded and used.
3. Document these semantics in the example configs and user configs (`~/.configs/configs/vee/config/treesitter.toml` and `spell.toml`), populating both with all languages from `~/.configs/configs/nvim/lua/plugins/core/treesitter.lua` (mapped to corresponding CSpell dictionary names for `spell.toml`).

## Changes
1. **`crates/vee-syntax`**:
   - Remove `allowed_languages` filtering from `SyntaxRegistry` so any installed parser in `parser_dirs` is always usable even when `languages` is non-empty.
   - Add `missing_parsers<S: AsRef<str>>(languages: &[S], parser_dirs: &[PathBuf]) -> Vec<String>` (re-exported from `vee_syntax`) and `SyntaxRegistry::missing_languages(&self) -> Vec<String>` (trimming, skipping blanks, preserving order, deduplicating).
   - Add process-synchronized `manager::load_or_fetch_catalog` and atomic cache file write in `fetch_and_cache_catalog` so concurrent background installs on startup fetch `parsers.lua` once without racing.
   - Update unit tests to assert unlisted installed parsers still load and `missing_parsers` detects missing vs installed parsers accurately.

2. **`crates/vee-spell`**:
   - Remove `allow_set` filtering in `SpellEngine::load` so all dictionaries discovered in `dict_dirs` are loaded and used even when `options.languages` is non-empty.
   - Add `missing_dictionaries<S: AsRef<str>>(desired: &[S], search_dirs: &[PathBuf]) -> Vec<String>` in `manager.rs` (re-exported from `vee_spell`), handling `"default"` expansion, normalization, and deduplication; reuse it in `missing_starter_dictionaries`.
   - Add tests verifying unlisted installed dictionaries load when `options.languages` is non-empty, and `missing_dictionaries` handles empty/partial/complete/Mason/duplicate/`default` inputs.

3. **`crates/vee-editor` & `src/main.rs`**:
   - Add `TreeSitterConfig::effective_parser_dirs(&self)` and `TreeSitterConfig::missing_languages(&self)`.
   - Add `SpellConfig::missing_dictionaries_to_install(&self)` combining starter-pack dicts (when `auto_install_starter_pack = true`) and configured `languages` (when `enabled = true`), deduplicated.
   - Stop passing `--language` allowlist args in `SpellConfig::resolved_lsp_server` (all installed dictionaries in `effective_search_dirs()` are used).
   - Add `Editor::ensure_configured_treesitter_languages(&mut self) -> Vec<String>` and `Editor::ensure_configured_spell_dictionaries(&mut self) -> Vec<String>` (keeping `ensure_starter_spell_dictionaries` delegating or updated cleanly).
   - Use `vee_syntax::manager::load_or_fetch_catalog` in `Editor::install_treesitter_language`.
   - Invoke `editor.ensure_configured_treesitter_languages()` and `editor.ensure_configured_spell_dictionaries()` during interactive startup in `src/main.rs`.

4. **Config documentation & user configs**:
   - Update comments in `examples/config/config/treesitter.toml` and `examples/config/config/spell.toml`.
   - Update comments and `languages = [...]` in `~/.configs/configs/vee/config/treesitter.toml` (all 27 languages from `nvim` treesitter config) and `~/.configs/configs/vee/config/spell.toml` (matching CSpell dictionaries for those languages).

## Verification
- `cargo test -p vee-syntax`, `cargo test -p vee-spell`, `cargo test -p vee-editor`
- `cargo clippy --workspace --all-targets -- -D warnings`
- Benchmark against Helix via `scripts/bench-vs-helix.sh`
- `cargo install --path .`
