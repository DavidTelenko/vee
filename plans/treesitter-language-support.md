# Plan: Comprehensive Tree-sitter Language Support

## Goal
Support file extension detection, filename detection, language identifier normalization, filetype completion, and comment tokens for all installable Tree-sitter parsers in the `nvim-treesitter` catalog (~326 parsers), using a single shared source of truth in `vee-core`.

## Steps
1. **Sync script (`scripts/sync-languages.py`)**:
   - Parse installable parser names from `nvim-treesitter/lua/nvim-treesitter/parsers.lua`.
   - Parse filetype-to-parser aliases from `nvim-treesitter/plugin/filetypes.lua`.
   - Extract extension and filename mappings from Neovim's `vim/filetype.lua`, filtered to valid Tree-sitter parsers, merged with curated mappings for parsers not covered by simple string rules in `filetype.lua`.
   - Emit sorted, deduplicated static tables in `crates/vee-core/src/language_data.rs` for O(log N) binary-search lookup with zero runtime allocations.
2. **Unified language module (`crates/vee-core/src/language.rs`)**:
   - Expose `TREESITTER_LANGUAGES` / `supported_languages()`, `detect_language_from_path(path)`, `normalize_language_id(raw)`, and `comment_tokens_for_language(lang)`.
   - Support exact filenames (case-sensitive + lowercase fallback), prefix/suffix/compound-extension rules (`Dockerfile.*`, `Caddyfile.*`, `*.blade.php`, `*.html.heex`, `*.d.ts`, etc.), and file extensions (case-sensitive + lowercase fallback).
   - Re-export from `vee-core` and keep `vee_core::buffer::detect_language_from_path` delegating to it.
3. **Deduplicate consumers**:
   - `crates/vee-syntax/src/lib.rs`: delegate `normalize_injection_lang` to `vee_core::normalize_language_id`; expand `injections_query` allowlist to markup/template languages (`svelte`, `vue`, `astro`, `angular`, `blade`, `heex`, `eex`, `djot`, `superhtml`).
   - `crates/vee-editor/src/editor.rs`: delegate `normalize_filetype`, `normalize_fence_language`, and `comment_tokens_for_language` to `vee_core`.
   - `crates/vee-editor/src/fugitive.rs`: replace hardcoded `BUILTIN_FILETYPES` with `vee_core::supported_languages()` for `:set ft=` / `:setf` completion.
4. **Tests & Verification**:
   - Pin table invariants (strictly sorted, no duplicates, all targets exist in `TREESITTER_LANGUAGES`), path detection across extensions/filenames/compound extensions, alias normalization, and comment tokens.
   - Run `RUSTFLAGS="-D warnings" cargo test` and benchmark against Helix via `scripts/bench-vs-helix.sh`.
   - Run `cargo install --path .`, commit with co-author, and send notification.
