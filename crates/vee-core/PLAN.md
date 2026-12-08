# vee-core Plan: Case-Insensitive & Regex Search

## Goal
Support case-insensitive (`ignorecase` + `smartcase`, plus inline `\c`/`\C` overrides) and regular-expression buffer search (`/` / `?` / `n` / `N` / `*` / `#`), matching `~/.configs/configs/nvim/lua/configs/options.lua` (`vim.o.ignorecase = true`, `vim.o.smartcase = true`).

## Changes
- [x] Workspace & `crates/vee-core`:
  - Add `regex` workspace dependency to `Cargo.toml` and `crates/vee-core/Cargo.toml`.
  - Add `SearchOptions` (`ignore_case`, `smart_case`, `regex`), `escape_regex`, and `search_rope(rope, pattern, opts) -> Result<Vec<(usize, usize)>, String>` in `crates/vee-core/src/motion.rs`.
  - Handle inline Vim `\c` (force case-insensitive) and `\C` (force case-sensitive) flags, plus `\<` / `\>` word-boundary escapes mapped to `\b`.
  - Ensure `smart_case` ignores escaped regex classes (`\S`, `\W`, `\D`, `\B`, `\A`, `\Z`, `\P`) when checking for uppercase characters.
  - Compile with `RegexBuilder::multi_line(true)` so `^` and `$` match line boundaries; zero-copy single-chunk fast path via `rope.slice(..).as_str()`.
- [x] `crates/vee-editor` & `runtime/config.toml`:
  - Add `ignorecase: bool` (default `true`) and `smartcase: bool` (default `true`) to `EditorConfig`, `EditorOverrides`, `runtime/config.toml`, and `:set` (`ic`/`noic`/`ic!`, `scs`/`noscs`/`scs!`, long names).
  - Wire `update_incsearch`, `search_next`, and `search_word_under_cursor` (`*`/`#` with `\b<escaped>\b`) to `motion::search_rope`.
  - Handle invalid regexes gracefully during incremental search (no crash, restore origin) and show error on `<CR>`.
- [x] Tests & Benchmarks:
  - Unit tests in `vee-core` for case-insensitive, smartcase, `\c`/`\C`, regex patterns (`^`, `$`, `\d+`, `a|b`, `\<word\>`), `\S` smartcase interaction, multiline regex, and invalid regex errors.
  - E2E tests in `vee-editor` for `/`, `?`, `n`, `N`, `*`, `#`, `:set noic`, `:set noscs`, `\c`/`\C`, and incremental regex search.
  - Add search benchmarks in `crates/vee-core/benches/core_bench.rs` and run `./scripts/bench-vs-helix.sh`.
