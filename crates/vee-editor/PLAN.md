# vee-editor Plan: Fugitive Custom Keybindings, Templating & `:Git` Passthrough Auto-Suggestions

## Goal
1. Support custom buffer-local keybindings for Fugitive screens (`[keys.fugitive]` in `config.toml`), with a templating system (`<commit>`, `<file>`, `<branch>`, `<head>`, `<upstream>`, `<stash>`, `<section>`, `<cword>`, `<root>`, `<line>`, and `{var}` equivalents) and both immediate Ex execution (`":Git ..."`) and command-line prefill (`"prompt:Git reset <commit>^"` or `{ prompt = "Git reset <commit>^" }`).
2. Improve `:Git` / `:G` passthrough to support shell-quoted arguments (e.g., `:Git auto-commit "msg"`), custom git aliases (`:Git auto-commit`, `:Git stack`, `:Git restack`), `--paginate`/`-p`, `GIT_TERMINAL_PROMPT=0`, and refreshing all open Fugitive status buffers + git gutter signs.
3. Add live command-line auto-suggestions for `:Git ` / `:G ` (custom git aliases from `git config`, standard git subcommands, git refs, repo files, and flags) with `<Tab>`/`<S-Tab>`/`<C-n>`/`<C-p>`/`<Down>`/`<Up>` cycling and a floating suggestion list above the command line.

## Changes
- [x] `crates/vee-git/src/ops.rs` & `crates/vee-git/src/lib.rs`:
  - Add `list_git_aliases`, `list_git_refs`, `list_git_files`, and `STANDARD_GIT_SUBCOMMANDS`.
- [x] `crates/vee-editor/src/keymap.rs`:
  - Add `KeyAction::CmdlinePrefill(String)` supporting `"prompt:..."`, `"cmdline:..."`, and TOML table syntax (`{ prompt = "..." }`, `{ cmdline = "..." }`, `{ run = "..." }`, `{ command = "...", execute = false }`).
  - Add `fugitive: toml::Table` to `KeysConfig` and `fugitive: KeyTrie` to `Keymaps`.
- [x] `crates/vee-ui/src/viewport.rs` & `crates/vee-ui/src/lib.rs`:
  - Add `CmdSuggestion` and `render_cmdline_suggestions` floating popup rendered above the command line.
- [x] `crates/vee-editor/src/fugitive.rs` & `crates/vee-editor/src/editor.rs`:
  - Wire `[keys.fugitive]` lookup for Fugitive buffers (`GitStatus`, `GitLog`, `GitBlame`, `GitDiff`, `GitObject`, `GitGrep`).
  - Implement `expand_fugitive_template` for both `KeyAction::CmdlinePrefill` and `KeyAction::ExCommand`.
  - Implement `split_shell_args` and enhanced `:Git` passthrough with alias execution, `GIT_TERMINAL_PROMPT=0`, pagination, and status/sign refresh.
  - Implement `:Git` command-line auto-suggestions with lazy cached alias/ref discovery and `<Tab>`/`<S-Tab>`/`<C-n>`/`<C-p>` cycling.
- [x] `runtime/config.toml`:
  - Document `[keys.fugitive]` with examples (`X = "prompt:Git reset <commit>^"`, `rI = ":Git restack"`, `gd = ":Git show <cword>"`, `gD = ":Git show --name-only <cword>"`).
- [x] Tests & Benchmarks:
  - Unit tests for keymap parsing (`[keys.fugitive]`, `CmdlinePrefill`), shell argument splitting, and template expansion.
  - E2E tests in `editor.rs` covering custom `[keys.fugitive]` bindings (`X` pasting `Git reset <commit>^`), `:Git` alias passthrough (`:Git auto-commit`, `:Git stack`), and `:Git ` auto-suggestions + `<Tab>` completion.
  - Benchmark against Helix with `./scripts/bench-vs-helix.sh` (1k: 0.64x, 10k: 0.09x, 50k: 0.18x).
