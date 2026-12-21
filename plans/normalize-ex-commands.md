# Plan: Remove Capitalized and Multiword Ex Commands

## Goal
Enforce a consistent lowercase command grammar across all Ex commands: `<command>` or `<category> <command> [subcommand...]`, removing all capitalized and compound/multiword commands (`LspInfo`, `LspRestart`, `TSInstall`, `TSUninstall`, `TSUpdate`, `TreeSitter`, `Oil`, `OilUnpack`, `OilArchive`, `Git`, `Undotree`, `Format`, `Grapple`, `FindFiles`, `LiveGrep`, `Buffers`, `TrimWhitespace`, `config-reload`, `qnext`/`qprev`/`qopen`/`qclose`/`qtoggle`/`qclear`/`qexport`/`qimport`).

## Command Mapping
- `:lsp info`, `:lsp restart` (replaces `:LspInfo`, `:LspRestart`)
- `:treesitter [install [lang...] | uninstall [lang...] | update]` (replaces `:TreeSitter`, `:TSInstall`, `:TSUninstall`, `:TSUpdate`)
- `:oil [dir | unpack | archive [fmt]]` (replaces `:Oil`, `:OilUnpack`, `:OilArchive`)
- `:git [subcommand...]` / `:git! [subcommand...]` (replaces `:Git`, `:Git!`)
- `:finder <files | grep | buffers>` (replaces `:FindFiles`, `:LiveGrep`, `:Buffers`)
- `:quickfix <open | close | toggle | next | prev | clear | export [path] | import [path]>` (and `:qf <...>`) (replaces `:qnext`..`:qimport`)
- `:config reload` / `:reload` (replaces `:config-reload`)
- `:undotree`, `:format`, `:grapple <subcmd>`, `:trim` (removes capitalized aliases)

## Changes
1. **`crates/vee-editor/src/editor.rs`**:
   - Refactor `execute_ex_command` and `execute_treesitter_ex_command` to strictly use lowercase single-word or `<category> <command>` forms.
   - Update internal call sites (`git diff`, `git blame`, Oil help text, Grapple usage) and existing tests.
   - Add E2E test pinning that legacy capitalized/multiword commands are rejected and every `EX_COMMANDS` entry is lowercase without compound/camelCase names.
2. **`crates/vee-editor/src/fugitive.rs`**:
   - Match `"git"` in `execute_fugitive_ex_command` and `"git! "` / `"git "` in `strip_git_cmd_prefix`.
   - Normalize `EX_COMMANDS`, add subcommand tables (`OIL_SUBCOMMANDS`, `FINDER_SUBCOMMANDS`, `TREESITTER_SUBCOMMANDS`, `QUICKFIX_SUBCOMMANDS`, `CONFIG_SUBCOMMANDS`), and update all `populate_ex_cmdline` prefills and help text to `:git ...`.
3. **`crates/vee-editor/src/special_buffer.rs`**, **`crates/vee-editor/tests/quickfix_e2e.rs`**, **`examples/config/config/{keymaps,lsp}.toml`**:
   - Update Fugitive default prefills, quickfix E2E tests, and example configs to lowercase `<category> <command>` syntax.
