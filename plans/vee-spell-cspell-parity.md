# Plan: `vee-spell` CSpell High-Impact & Config Parity

## Goal
Bring `vee-spell` in line with CSpell's default programming-language spell checking, noise-minimization behavior, and `cspell.json` / `cspell-ext.json` configuration semantics.

## Changes

### 1. JSONC Support & `cspell.json` / `cspell-ext.json` Parity
- Add `regex.workspace = true` to `crates/vee-spell/Cargo.toml`.
- Implement `strip_jsonc_comments` in `crates/vee-spell/src/config.rs` (strips `//`, `/* ... */`, and trailing commas while preserving strings) and use it for both `cspell.json` and `cspell-ext.json`.
- Expand `CspellProjectConfig` to support:
  - `words`, `ignoreWords`, `flagWords`, `dictionaries` (including `!dict` negation)
  - `ignorePaths` (glob matcher supporting `*`, `**`, `?`, basename & workspace-relative paths)
  - `ignoreRegExpList` and named `patterns` (supporting `/pattern/flags`, plain regexes, and built-in CSpell pattern names)
  - `minWordLength`, `ignoreRandomStrings`, `minRandomLength`, `maxNumberOfProblems`, `maxDuplicateProblems`, `enabled`
  - `languageSettings` (`languageId`, `dictionaries`, `ignoreRegExpList`, `enabled`, `minWordLength`)
- Update `crates/vee-spell/src/manager.rs`:
  - Parse top-level `dictionaries` and `languageSettings[].dictionaries` in `cspell-ext.json` so per-definition active/default-enabled status is preserved (e.g., `software-terms` enables its 6 default sub-dicts while keeping optional ones available for `cspell.json` opt-in).
  - Add `DEFAULT_BUNDLE_DICTS` (`["en_US", "software-terms", "companies", "filetypes"]`).

### 2. Code-Aware Tokenization & Noise Reduction (`crates/vee-spell/src/tokenizer.rs`)
- Two-pass inline directives:
  - Collect `cspell:ignore` / `cspell:words` across the entire document so they apply file-wide.
  - Exclude `cspell:...` directive text itself from spell checking so directive keywords never false-positive.
- Pre-tokenization ignore spans (built-in CSpell defaults + language-aware + `cspell.json` `ignoreRegExpList`):
  - URLs, emails, UUIDs, `0x...` hex, `#rrggbb` CSS hex, 7+ char commit hashes (with ≥1 digit), `U+XXXX` Unicode refs, SHA/hash strings, SSH keys, PEM certs, single-line Base64 blobs.
  - Language-aware: HTML entities (`&nbsp;`), `href="..."`, Markdown inline link targets (`](url)`), reference links (`][ref]`), link footers (`[ref]: url`), and `<a id="...">` anchors.
- Whole-word-first `TokenGroup` output (`full` + camelCase/PascalCase `parts`), while preserving `tokenize_document` for backwards compatibility.
- Noise filters:
  - ALL-CAPS + English suffix handling (`URLs`, `UUIDs`, `APIs`, `HTTPs`, `LSPs`).
  - Repeated-character filter (`aaaa`, `xxxx`).
  - CSpell `is_random_string` heuristic (`ignore_random_strings = true`, `min_random_length = 40`).

### 3. Engine, LSP & Editor Integration
- `crates/vee-spell/src/engine.rs`:
  - Add `check_document(&self, text, language_id, file_path)` (with `check_text` delegating to it).
  - Skip disabled filetypes (`map`, `image`, `binary`), default lockfiles/minified files (`Cargo.lock`, `package-lock.json`, `*.min.js`, `*.min.css`, `*.map`, etc.), and `cspell.json` `ignorePaths`.
  - Apply `cspell.json` `dictionaries` (`+name` / `!name`), `languageSettings`, `minWordLength`, `ignoreRegExpList`, `maxNumberOfProblems` (default 100), and `maxDuplicateProblems` (default 5).
  - Perform whole-word-first lookup before checking camelCase sub-parts.
- `crates/vee-spell/src/lsp.rs`:
  - Convert document URI to `PathBuf` and call `engine.check_document`.
- `crates/vee-editor/src/editor.rs`:
  - Support `:spell install default` to install `DEFAULT_BUNDLE_DICTS`.

## Verification
- Unit & integration tests in `crates/vee-spell/tests/spell_tests.rs` covering JSONC parsing, `software-terms` active sub-dictionaries, whole-word-first lookup, all noise patterns (UUID, `#hex`, commit hashes, Base64, random strings, repeated chars, Markdown/HTML, ALL-CAPS plurals), file-wide `cspell:ignore` without flagging `cspell`, `cspell.json` (`ignorePaths`, `ignoreRegExpList`, `dictionaries` enable/disable, `languageSettings`, `minWordLength`, `maxNumberOfProblems`), and default lockfile/minified skipping.
- `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings`.
- Benchmark vs helix, `cargo install --path .`, update `HISTORY.md`, commit with coauthor, and send notification.
