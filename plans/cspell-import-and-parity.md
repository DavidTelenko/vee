# Plan: Full CSpell Config Inheritance, Ignore Accumulation, and Self-Check Parity

## Goal
Bring `vee-spell` to full parity with CSpell configuration inheritance (`import`), word/ignore/flag precedence, per-file `overrides`, non-alphabetic compound word matching, CSpell config file self-check avoidance, and live config hot-reload across monorepo workspaces.

## Root Causes Addressed
1. **Missing `"import"` inheritance**: `RawCspellConfig` ignored CSpell's `"import"` field, so nested configs (e.g. `libs/pkg/.cspell.json` importing `"../../.cspell.json"`) dropped all parent words, ignore paths, regexes, dictionaries, and settings.
2. **Word/ignore/flag precedence & accumulation**: `ignoreWords` was folded into `words` instead of taking precedence over `flagWords` and forbidden dictionary entries (and staying out of suggestions/completions); `userWords`, `overrides`, `enableFiletypes`, `enabledFileTypes`, and `enabledLanguageIds` were not parsed.
3. **False positives in `.cspell.*` and on non-alphabetic exception words**:
   - Dedicated CSpell config files (`.cspell.json`, `cspell.yaml`, `cspell.config.toml`, etc.) and custom dictionary word lists were spell-checked like regular source files.
   - `tokenize_line` split on `.`, `-`, `_`, `+`, and digits before checking `words` / `ignoreWords` / dictionaries, causing entries like `bellsouth.net`, `uuidv4`, `amex-au`, and alphanumeric tokens to fail.
4. **No live config reload**: Editing and saving a `.cspell.*` file (or an imported parent config) did not reload `CspellProjectConfig` until LSP restart.

## Design
1. **Config loader & inheritance (`crates/vee-spell/src/config.rs`)**:
   - Parse `import` (`String | Vec<String>`), `userWords`, `enableFiletypes`, `enabledFileTypes`, `enabledLanguageIds`, and `overrides`.
   - Recursively resolve imports relative to each config's directory (with `~`, `${workspaceFolder}`, `${cwd}`, and ancestor `node_modules` fallback) with canonicalized cycle detection.
   - Merge in CSpell precedence order (`imported[0] .. imported[n]` -> importing config): union `words`, `ignore_words`, `flag_words`; append `dictionaries`, `no_suggest_dictionaries`, `ignore_reg_exp_list`, `language_settings`, `overrides`; merge `patterns` and `dictionary_definitions` (child wins on name conflict); child wins on scalar overrides; track `source_paths` for all loaded configs.
   - Anchor every `ignorePaths` entry to its defining config directory (`AnchoredIgnorePath`) and honor `!pattern` re-inclusion rules.
   - Expose `is_cspell_config_file(path)` and skip dedicated CSpell config files, loaded `source_paths` (excluding generic `package.json`), and custom plain-text dictionary files in `should_ignore_path`.
2. **Compound tokenization & inline directives (`crates/vee-spell/src/tokenizer.rs`, `crates/vee-spell/src/engine.rs`)**:
   - Support full CSpell inline word-list directives (`cspell:ignore`, `cspell:words`, `cspell:word`, `cspell:ignore-words`, `cspell:ignoreWords`) preserving compound tokens (`bellsouth.net`, `uuidv4`, `amex-au`).
   - Add compound-first checking (`tokenize_document_compounds`): check whole compound runs (`alphanumeric`, `'`, `’`, `.`, `-`, `_`, `+`) and `.`/`_`/`+`-delimited sub-compounds against `ignoreWords`, `flagWords`, `words`, `userWords`, `inline_ignored`, and dictionaries before falling back to alphabetic/camelCase splitting.
   - Enforce CSpell precedence in `SpellEngine`: `ignore_words` > `flag_words` > `user_words` / `words` > dictionaries, and exclude `ignore_words` from `complete()`.
   - Apply matching `overrides` for `file_path` via zero-copy `Cow::Borrowed` fast path when no override matches.
3. **Live hot-reload (`crates/vee-spell/src/engine.rs`, `crates/vee-spell/src/lsp.rs`, `crates/vee-editor/src/features/lsp.rs`)**:
   - Separate global vs project `LoadedDictionary` entries so `SpellEngine::reload_project_config()` reloads configs and project/user dictionaries in <1 ms without re-parsing global tries.
   - Track mtimes for `source_paths`, `user_dict_path`, and custom dict paths; reload on `textDocument/didSave`, `workspace/didChangeWatchedFiles`, and stale-mtime check on `textDocument/didOpen`, republishing diagnostics for all open documents.
   - Have `vee-editor` broadcast `workspace/didChangeWatchedFiles` to active `vee-spell` clients whenever a CSpell config file is saved so sibling/child LSP instances refresh immediately when an imported parent config changes.

## Verification
- Unit & LSP integration tests in `crates/vee-spell/tests/spell_tests.rs` covering:
  - Recursive `"import"` chains, multi-file imports, cycle protection, scalar override precedence, anchored `ignorePaths` with `!` negation.
  - `ignoreWords` vs `flagWords` vs `words` / `userWords` accumulation and completion exclusion.
  - `overrides` matching by glob, `enableFiletypes` / `enabledFileTypes`.
  - Non-alphabetic exception words (`bellsouth.net`, `uuidv4`, `amex-au`, alphanumeric tokens) in source files and inline `cspell:ignore`.
  - Skipping dedicated CSpell config files (`.cspell.json`, `.cspell.yaml`, `cspell.config.toml`, etc.) even while editing unsaved words, while keeping `package.json` spell-checked.
  - Live LSP reload on `didSave` and `workspace/didChangeWatchedFiles` (including editing an imported parent config).
- Verify directly against real monorepo nested `.cspell.json` + `.ts` and root `.cspell.json` (zero issues).
- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`
- `cargo test --workspace --all-features --locked`
- `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features --locked`
- `cargo install --path .`
- `./scripts/bench-vs-helix.sh`
