# vee

[![CI](https://github.com/davidtelenko/vee/actions/workflows/ci.yml/badge.svg)](https://github.com/davidtelenko/vee/actions/workflows/ci.yml)

**Terminal modal text editor in Rust** — combining Neovim keybindings, a unified "everything is a buffer" architecture, and batteries-included IDE features with zero plugin-manager overhead.

> **Status:** Early alpha — actively developed and dogfooded daily; configuration schemas and defaults may evolve rapidly.

## About

**vee** is a fast, native terminal editor built around a single core rule: **everything is a buffer**. Regular files, directory listings (`oil`), Git status/diff/blame views (`fugitive`), undo history (`undotree`), quickfix lists, extended command windows (`q:`), and LSP hover popups all share the same buffer model, modal motions, window splits, and navigation history.

Instead of wiring together dozens of external Lua plugins, `vee` ships cohesive Rust crates for Tree-sitter syntax & text objects, multi-server LSP, ranked autocompletion, CSpell-compatible spell checking, async fuzzy finding, Git integration, and inline terminal image rendering — all configured declaratively through layered TOML files.

## Highlights

- **Unified buffer & window model** — horizontal/vertical splits, buffer history (`<C-o>` / `<C-i>`), cross-buffer jump stack (`<A-o>` / `<A-i>`), persistent compressed undo files, and linear/branching Undotree.
- **Neovim ergonomics & modal power** — Normal, Visual (char/line/block), Insert, Replace, and Command modes; multicursor (`<C-n>`, visual `M`, `g<C-a>`); subword motions (`spider`); surround (`ys` / `ds` / `cs`); hop jump hints (`sd` / `sf` / `sl`); autopairs; autotag; code folding (`za` / `zA` / `zc` / `zo`); and auto-discovered `which-key` popups.
- **Layout-independent key input** — probes and uses the Kitty Keyboard Protocol on Unix terminals so motions and commands work identically regardless of active keyboard layout.
- **Tree-sitter syntax & text objects** — bundled `tree-sitter` runtime with `nvim-treesitter` queries, on-demand parser installation (`:treesitter install`), and structural text objects (`daf` / `dif`, function/class/parameter/block navigation and swapping).
- **Multi-server LSP & formatting** — run multiple concurrent language servers per buffer with hover (`K`), go-to-definition/references, inline diagnostics (virtual text, squiggly underlines, sign column), rename/extract/inline refactors, and non-blocking format-on-save with LSP fallback.
- **Ranked inline completions (`cmp`)** — built-in `lsp`, `path`, `buffer`, and `spell` completion sources with icons, colorized kinds, and scrollable popups.
- **CSpell-compatible spell checking (`vee-spell`)** — dedicated built-in spell-checking LSP and dictionary manager (`:spell install`, `z=`) supporting JSON/JSONC/YAML/TOML/`package.json` CSpell configs and project dictionaries.
- **Fast fuzzy finder & Oil file browser** — debounced async `fff-search` file search and live grep with previews, Oil-style editable directory buffers (including archive browsing, packing, and unpacking), Grapple branch-scoped marks, and Quickfix lists.
- **Native Git integration** — Fugitive-style status/diff/blame buffers with visual hunk staging and command templating, plus live gutter git signs.
- **Inline terminal images (`vee-image`)** — view images directly from Oil or the fuzzy finder in terminals supporting the Kitty Graphics Protocol (Kitty, Ghostty, and `tmux` passthrough).
- **Declarative TOML configuration** — bundled defaults (`defaults/`) overlaid by user config, with Helix-format TOML theme support (`gruvbox`, `gruvbox-transparent`, `default`, or custom themes).

## Platform Support

| Platform            | Terminal Input                      | Inline Images                          | Config Directory                           |
| ------------------- | ----------------------------------- | -------------------------------------- | ------------------------------------------ |
| **Linux**           | Crossterm + Kitty Keyboard Protocol | Kitty Graphics Protocol (incl. `tmux`) | `$XDG_CONFIG_HOME/vee/` (`~/.config/vee/`) |
| **macOS**           | Crossterm + Kitty Keyboard Protocol | Kitty Graphics Protocol (incl. `tmux`) | `$XDG_CONFIG_HOME/vee/` (`~/.config/vee/`) |
| **Windows 10 & 11** | Native Win32 Console / ConPTY       | Terminals advertising Kitty Graphics   | `%APPDATA%\vee\`                           |

## Quick Start

### Install

Requires a recent **Rust** toolchain (Edition 2024) and a **C compiler** (`cc`) for compiling Tree-sitter grammars. Clone with recursive submodules so `vendor/tree-sitter` is included:

```sh
git clone --recursive https://github.com/davidtelenko/vee.git
cd vee
cargo install --path .
```

### Usage

```sh
# Open the current directory in the Oil file browser
vee

# Open a specific directory (sets workspace root) or one/more files
vee path/to/project
vee src/main.rs Cargo.toml

# Pipe stdin into a buffer (reattaches to /dev/tty for interactive editing)
git diff | vee
vee - < notes.txt

# Require confirmation before closing an unsaved piped buffer
git diff | vee --require-save

# Override log verbosity for a session (off | error | warning | info | debug | trace)
vee --log-level debug src/main.rs
```

### Essential Default Keybindings

All keybindings are defined in [`defaults/config/keymaps.toml`](defaults/config/keymaps.toml) (no hardcoded bindings in editor source) and automatically surfaced by `which-key`. Leader defaults to `<Space>`.

| Key                                        | Action                                              |
| ------------------------------------------ | --------------------------------------------------- |
| `-` / `<leader>o`                          | Open Oil directory buffer                           |
| `<leader>sf` / `<leader>sg`                | Fuzzy find files / live grep                        |
| `<leader>sb` / `<leader>sd`                | Search open buffers / diagnostics                   |
| `<leader>gg` / `<leader>gd`                | Toggle Git status (Fugitive) / diff                 |
| `<leader>u`                                | Toggle Undotree                                     |
| `<leader><leader>` / `<leader>ha`          | Grapple quick list / toggle mark                    |
| `K` / `<leader>e`                          | LSP hover (press twice to focus) / diagnostic float |
| `<leader>rn` / `<leader>ca` / `<leader>rf` | LSP rename / code actions / format buffer           |
| `<C-o>` / `<C-i>`                          | Previous / next buffer in history                   |
| `<A-o>` / `<A-i>`                          | Jump backward / forward across buffers              |
| `za` / `zA` / `z=`                         | Toggle fold / toggle all folds / spell suggestions  |
| `sd` / `sf` / `sl`                         | Hop to word / char / line                           |

### Configuration

`vee` works out of the box using the bundled [`defaults/`](defaults/) configuration. To customize it, create `config.toml` (and optional imported files under `config/`) in your platform config directory — your settings overlay the defaults, and any keymap can be disabled by binding it to `"no_op"`.

- **Config:** `~/.config/vee/config.toml` (or `%APPDATA%\vee\config.toml`)
- **Custom themes (Helix TOML format):** `<config_dir>/themes/<name>.toml`
- **Logs:** `~/.local/share/vee/vee.log` (or `%LOCALAPPDATA%\vee\vee.log`)

## Workspace Layout

| Path                 | Description                                                                                                               |
| -------------------- | ------------------------------------------------------------------------------------------------------------------------- |
| `src/`               | Root `vee` binary: CLI parsing, terminal/TTY setup, Kitty protocol probing, main event loop                               |
| `crates/vee-core`    | Core rope buffer, selections, edits, compressed persistent undo/redo, file logging                                        |
| `crates/vee-editor`  | Modular editor engine: modes, keymap tries, motions, operators, windows, LSP/cmp/finder/git/spell/oil orchestration       |
| `crates/vee-ui`      | Cell-buffered terminal renderer (`Surface`), statusline (`lualine`), Helix theme loader, devicons                         |
| `crates/vee-syntax`  | Tree-sitter runtime integration, parser compilation/installation, `nvim-treesitter` queries, text objects                 |
| `crates/vee-lsp`     | Async JSON-RPC LSP client, multi-server lifecycle, diagnostics, hover, completions, code actions                          |
| `crates/vee-format`  | Async external formatter runner and LSP formatting fallback                                                               |
| `crates/vee-spell`   | Built-in CSpell-compatible spell-checking LSP server, config parser, and dictionary manager                               |
| `crates/vee-finder`  | Fuzzy file finder and live grep backed by `fff-search`                                                                    |
| `crates/vee-oil`     | Editable filesystem & archive buffer engine (`oil.nvim`-style)                                                            |
| `crates/vee-git`     | Git status, diff, hunk staging/reset, blame, and Fugitive command runner                                                  |
| `crates/vee-image`   | Terminal capability detection and Kitty Graphics Protocol image renderer                                                  |
| `defaults/`          | Bundled default `config.toml`, `keymaps.toml`, `lsp.toml`, `format.toml`, `plugins.toml`, `treesitter.toml`, `spell.toml` |
| `vendor/tree-sitter` | Vendored `tree-sitter` git submodule                                                                                      |
| `scripts/`           | Development helpers (`format.sh`, `bench-vs-helix.sh`, `sync-languages.py`, `sync-devicons.py`)                           |

## Development & Benchmarks

```sh
# Format, lint (warnings denied), and run the workspace test suite
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --lib --bins --tests --all-features --locked

# Enable the repository pre-commit formatting hook (Rust + TOML)
git config core.hooksPath .githooks

# Benchmark startup + large-file render time against Helix (`hx`)
./scripts/bench-vs-helix.sh
```

See [`TODO.md`](TODO.md) for the active roadmap and [`HISTORY.md`](HISTORY.md) for completed milestones.
