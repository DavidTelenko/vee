# Plan: `vee-spell` CSpell-compatible Spell Checker LSP Server

## Goal
Implement a lightweight, fast, CSpell-compatible LSP server in a dedicated workspace crate (`crates/vee-spell`) that piggybacks off official `cspell-dicts` dictionaries and integrates into `vee` with the exact same UX as `:treesitter` (`:spell`, `:spell install`, `:spell uninstall`, `:spell update`, fuzzy picker, and config directory overrides).

## Architecture

### 1. New Crate: `crates/vee-spell`
- **`trie.rs`**:
  - `Trie` supporting CSpell `TrieXv3` / `TrieXv4` (`.trie` and `.trie.gz` via `flate2`) and plain word lists (`.txt` and `.txt.gz`).
  - Handles CSpell prefixes: `~` (case-insensitive normalized), `!` (forbidden words), `+` (compound parts).
  - Fast O(len) lookup + branch-and-bound Damerau-Levenshtein suggestion generator over the Trie.
- **`tokenizer.rs`**:
  - Code-aware word splitting (camelCase, PascalCase, snake_case, kebab-case, punctuation/digits).
  - Skips URLs, emails, hex literals, UUIDs, escape sequences, and words shorter than `min_word_length`.
  - Honors inline `cspell:disable-next-line`, `cspell:disable-line`, `cspell:disable`, `cspell:enable`, `cspell:ignore`, `cspell:words`.
  - Produces 0-based `(line, start_utf16_col, end_utf16_col)` spans.
- **`config.rs`**:
  - Discovers and reads workspace `cspell.json` / `.cspell.json` / `.cSpell.json` / `cspell.config.json` (`words`, `ignoreWords`, `flagWords`, `dictionaries`).
  - Helper to append new words to user dictionary (`user-words.txt`) or project `cspell.json`.
- **`manager.rs`**:
  - Default install dir: `$XDG_DATA_HOME/vee/spell/dictionaries` (or OS equivalent), overridable via config `dict_dir`.
  - Additional search dirs via config `dict_dirs` (supports `~/...`, `%VAR%`, and `@cspell/dict-*` layouts such as Mason's cspell installation).
  - Catalog fetched & cached from `streetsidesoftware/cspell-dicts` (`dictionaries/` directory via GitHub API, cached in `$XDG_CACHE_HOME/vee/spell/catalog.json`, with built-in fallback list).
  - `install_dictionary` downloads `cspell-ext.json` and all referenced `.trie.gz`/`.trie`/`.txt.gz`/`.txt` files with `SpellInstallEvent` progress callbacks.
  - `uninstall_dictionary` removes `<install_dir>/<name>`.
- **`engine.rs`**:
  - Loads installed dictionaries matching active language/filetype (`languageId == "*"` or matching buffer filetype, plus user-configured `languages` allowlist).
  - Merges workspace `cspell.json` words and user dictionary words.
  - Checks documents and generates top spelling suggestions.
- **`lsp.rs` & `main.rs`**:
  - Stdio JSON-RPC 2.0 LSP server (`Content-Length` framing).
  - Handles `initialize`, `initialized`, `textDocument/didOpen`, `didChange`, `didSave`, `didClose`, `textDocument/codeAction` (spelling fix edits + add to user/project dictionary), `workspace/executeCommand`, `shutdown`, `exit`.
  - Exposed both via `vee-spell` standalone binary and `vee --spell-lsp` CLI flag in `src/main.rs`.

### 2. Integration into `vee`
- **`Cargo.toml`**: Add `crates/vee-spell` to workspace members, default-members, and `[workspace.dependencies]`; depend on `vee-spell` in root `vee` and `vee-editor`.
- **`src/main.rs`**: Dispatch `--spell-lsp` to `vee_spell::run_cli`.
- **`crates/vee-finder/src/lib.rs`**: Add `PickerKind::Spell` (`"Spell Dictionaries"`).
- **`crates/vee-editor/src/config.rs`**: Add `SpellConfig` under `[spell]` (`enabled`, `dict_dir`, `dict_dirs`, `languages`, `min_word_length`, `severity`, `dicts_repo`, `dicts_branch`).
- **`crates/vee-editor/src/editor.rs` & `fugitive.rs`**:
  - Add `:spell`, `:spell install [langs...]`, `:spell uninstall [langs...]`, `:spell update` ex commands and completions.
  - Fuzzy picker with live install/uninstall status, `<CR>` to install (or uninstall in uninstall mode), `<C-d>` to uninstall, and background progress notifications.
  - Auto-attach built-in `vee-spell` LSP server to file buffers when `[spell] enabled = true` and at least one dictionary is installed; auto-restart when dictionaries are installed/uninstalled.
- **`examples/config/config/spell.toml`**: Document `[spell]` config options.

## Verification
- Unit tests in `vee-spell` for `TrieXv3` (including real `en_US.trie.gz` if present), `.txt`/`.txt.gz`, tokenizer & cspell directives, suggestions, manager install/uninstall, and end-to-end LSP stdio protocol (`initialize` -> `didOpen` -> `publishDiagnostics` -> `codeAction` -> `executeCommand`).
- Integration tests in `vee-editor` for `:spell` picker, config `dict_dir` override, and LSP auto-attachment.
- `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, benchmark vs helix, and `cargo install --path .`.
