# vee-editor Plan: Ex Command Autocompletion

## Goal
Extend the existing Ex command-line suggestion popup (`CmdSuggestion` + `<Tab>`/`<S-Tab>`/`<C-n>`/`<C-p>`/`<Up>`/`<Down>`) from `:Git`-only completion to full Ex command and argument autocompletion.

## Changes
- [x] `crates/vee-editor/src/fugitive.rs` & `crates/vee-editor/src/editor.rs`:
  - Add static catalogs of all Ex commands (`EX_COMMANDS`), `:set` options (`SET_OPTIONS`), `:Grapple` subcommands, and `:lsp` subcommands with concise descriptions.
  - Extend `update_cmdline_suggestions` to dispatch:
    - `:Git` / `:G` (with space) -> existing Git subcommand/alias/ref/file/flag completer.
    - First token (command name, no space) -> fuzzy/prefix-ranked Ex commands (case-insensitive, prioritizing exact prefix matches).
    - `:set <arg>` -> option completion (`ic`, `ignorecase`, `scs`, `smartcase`, `wrap`, `nu`, `rnu`, `list`, `undofile`, `clipboard=...`, `format_on_save`, etc.).
    - `:theme` / `:colorscheme` / `:colo` -> built-in + user theme names from `themes_dir()`.
    - `:Grapple` / `:grapple` -> Grapple subcommands.
    - `:lsp` -> `restart`.
    - File/dir commands (`:e`, `:edit`, `:w`, `:write`, `:sp`, `:vs`, `:Oil`, `:restart`, etc.) -> fast directory-scoped filesystem path completion (directories with trailing `/`, hidden files shown when prefix starts with `.`).
  - Allow `<Tab>` / `<S-Tab>` / `<C-n>` / `<C-p>` on empty `:` cmdline to populate and cycle all Ex commands.
- [x] Tests & Benchmarks:
  - Add E2E tests for command name completion (`:res<Tab>` -> `:restart`), `:set` option completion, `:theme` completion, filesystem path completion (`:e sub/<Tab>`), and verifying `:Git` completion remains intact.
  - Run `cargo test --workspace` and `./scripts/bench-vs-helix.sh`.
