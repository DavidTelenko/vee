# Plan

Implement terminal modal text editor in rust. Take inspiration from helix but strictly stick to neovim keybindings and modal philosophy.

Everything is a buffer.

## Requirements

Add yourself as coauthor.
Populate this plan as you go. Read only head and tail.

## Built-in support for

- File system manipulation by manipulating text buffer. Strictly follow the ideas and philosophy of https://github.com/stevearc/oil.nvim.
- Tree sitter. For language specific stuff you can use queries from https://github.com/nvim-treesitter/nvim-treesitter.
- Language server protocol.
- Formatters.
- Built-in lazy finder - https://github.com/nvim-telescope/telescope.nvim. (use https://github.com/dmtrKovalenko/fff as a baseline).
- Built-in git support exact functionality and keybindings as https://github.com/tpope/vim-fugitive + signcolumn git signs https://github.com/lewis6991/gitsigns.nvim.
- Multicursor with simultaneous synced buffer updates (each cursor change is visible at the same time).
- Non linear buffer history (undotree).

## For now omit

- Terminal emulator
- Multiplexing
- Tabs

## Implementation roadmap

Keep roadmap in this file. Edit underneath as needed. If necessary create smaller sub-plans.

### Architecture Overview

`vee` is structured as a modular Cargo workspace inspired by Helix, with Neovim modal keybindings and a unified `Buffer` abstraction ("Everything is a buffer"):

- `crates/vee-core` — Rope buffer, atomic multi-cursor `Transaction`/`ChangeSet`, `CursorSet`, non-linear `UndoTree`, Neovim motions & text objects, registers.
- `crates/vee-syntax` — Tree-sitter incremental parsing, bundled grammars + `nvim-treesitter` queries in `runtime/queries/`, highlighting & text objects.
- `crates/vee-oil` — `oil.nvim` filesystem-as-buffer engine (stable entry IDs, diff-to-`FsOp` planner, confirmation & execution).
- `crates/vee-git` — `gitsigns.nvim` gutter diffs + hunk actions, and `vim-fugitive` interactive status/diff/commit/blame/log buffers & commands.
- `crates/vee-finder` — `telescope.nvim` UX backed by `fff-search` (persistent index, frecency, git-aware fuzzy search, SIMD live grep) using prompt/results/preview buffers.
- `crates/vee-lsp` — Async JSON-RPC 2.0 LSP client over stdio (`tokio`), diagnostics, hover, definition, references, rename, code actions, completion.
- `crates/vee-format` — Per-language external formatter runner (stdin/stdout) + LSP formatting fallback.
- `crates/vee-ui` — Double-buffered `crossterm` cell grid renderer, signcolumn, simultaneous multi-cursor rendering, floating buffer-backed overlays, statusline.
- `crates/vee-editor` — Binary `vee`, TOML config (`config.toml` + `languages.toml`), Neovim modal FSM, Ex command engine, async event loop.

### Roadmap Checklist

- [x] **Phase 1: Workspace & `vee-core`**
  - [x] Cargo workspace scaffold & `.gitignore`
  - [x] `Transaction` / `ChangeSet` (atomic simultaneous multi-cursor edits + inverse + position mapping)
  - [x] `CursorSet` (ordered, deduplicated multi-cursor management)
  - [x] Non-linear `UndoTree` (`undo`, `redo`, `g-`/`g+` chronological, `jump_to`, ASCII tree & diff)
  - [x] Neovim motions (`h/j/k/l`, `w/W/b/B/e/E/ge/gE`, `0/^/$`, `gg/G`, `%`, `f/F/t/T/;/,`, `{/}`, `/` `?` `n` `N` `*` `#`) & text objects (`iw/aw`, `i"/a"`, `i(/a(`, `ip/ap`, etc.)
  - [x] Neovim registers (`""`, `"0`–`"9`, `"a`–`"z`/`"A`–`"Z`, `"_`, `"+`/`"*`)
  - [x] Unified `Buffer` struct (`BufferKind`, `Rope`, `CursorSet`, `UndoTree`, diagnostics, git signs, highlights)
- [x] **Phase 2: `vee-ui` & `vee-editor` Core**
  - [x] Double-buffered terminal cell grid (`crossterm`) & theme
  - [x] Viewport rendering (signcolumn, line numbers, syntax spans, simultaneous primary + secondary cursors, virtual diagnostics)
  - [x] Floating buffer-backed overlays, statusline, command-line
  - [x] TOML config (`config.toml` + `languages.toml`) with zero-config defaults
  - [x] Neovim modal FSM (Normal, Insert, Visual, VisualLine, VisualBlock, Replace, Command, OperatorPending, counts, dot-repeat `.`, macros `q`/`@`)
  - [x] Simultaneous synced multi-cursor (`<C-n>`, `<C-p>`, `<C-Up>`/`<C-Down>`, Visual-Block `I`/`A`/`c`/`d`, `<Esc>` collapse)
  - [x] Interactive `:Undotree` buffer (`j`/`k`/`<CR>` time travel + live diff)
- [x] **Phase 3: `vee-oil` (`oil.nvim`)**
  - [x] Directory buffer with stable entry IDs & hidden file toggle (`g.`)
  - [x] Diff planner (`CreateFile`, `CreateDir`, `Rename` with cycle handling, `Copy`, `Move`, `Delete`)
  - [x] Confirmation overlay & atomic executor on `:w`, parent nav (`-`), open (`<CR>`)
- [x] **Phase 4: `vee-syntax` (Tree-sitter + `nvim-treesitter` queries)**
  - [x] Bundled grammars (Rust, Python, JS/TS, JSON, TOML, Markdown, C, Bash)
  - [x] `scripts/fetch-queries.sh` & bundled `runtime/queries/` from `nvim-treesitter`
  - [x] Incremental re-parsing on `Transaction`, viewport highlighting, Tree-sitter text objects (`af`/`if`, `ac`/`ic`, `aa`/`ia`)
- [x] **Phase 5: `vee-git` (`vim-fugitive` + `gitsigns.nvim`)**
  - [x] `gitsigns.nvim`: diff vs index/HEAD, signcolumn markers, `]c`/`[c`, `<leader>hs`/`hr`/`hp`/`hb`
  - [x] `vim-fugitive`: interactive `:Git`/`:G` status buffer (`s`, `u`, `-`, `=`, `X`, `cc`, `ca`, `<CR>`, `r`) + `:Gwrite`, `:Gread`, `:GMove`, `:GDelete`, `:Gblame`, `:Gclog`, `:Gdiff`
- [x] **Phase 6: `vee-finder` (`telescope.nvim` + `fff-search`)**
  - [x] Background `fff-search` index + frecency + git-status boosting + SIMD live grep
  - [x] Buffer-backed Telescope overlay (Prompt, Results, Preview buffers)
  - [x] Pickers: `<leader>ff` (files), `<leader>fg` (live grep), `<leader>fb` (buffers), `<leader>fd` (diagnostics), `<leader>fs` (LSP symbols), `<leader>gc` (git commits)
- [x] **Phase 7: `vee-lsp` & `vee-format`**
  - [x] Async JSON-RPC 2.0 stdio client (`initialize`, `didOpen`, `didChange`, `didSave`, `didClose`)
  - [x] Diagnostics, `K` hover, `gd` definition, `gr` references, `<leader>rn` rename, `<leader>ca` code actions, completion popup
  - [x] External formatters + LSP formatting fallback (`:Format`, `gq`, `format_on_save`)
- [x] **Phase 8: Integration, End-to-End Tests & Verification**
  - [x] Headless modal editor integration tests across all subsystems
  - [x] `cargo test --workspace`, `cargo clippy --workspace --all-targets`, `cargo build --release`
- [x] **Phase 9: Benchmarking & Engine Optimization (Helix Baseline)**
  - [x] Criterion benchmark suite (`vee-core`, `vee-syntax`, `vee-ui`, `vee-editor`)
  - [x] Head-to-head Helix (`hx`) startup & large-file open harness (`scripts/bench-vs-helix.sh`)
  - [x] Zero-copy Tree-sitter Rope parsing & viewport-only highlighting
  - [x] Linear `O(N + M)` multi-cursor mapping & chunked search
  - [x] Single-pass `O(1)`-amortized viewport render & contiguous `Surface::flush`
  - [x] Cached git index base text (zero subprocesses on keystroke)
- [x] **Phase 10: Helix-Style Theming, TOML Keybindings & `oil.nvim` Polish**
  - [x] `..` parent directory entry in `vee-oil` (navigation + diff-planner safety)
  - [x] Helix-compatible TOML theme engine (`inherits`, `[palette]`, UI & Tree-sitter scopes)
  - [x] Built-in `gruvbox` (black `#000000` background, no italics), `gruvbox-transparent`, and `default` themes + `:theme` command
  - [x] 1:1 Neovim keybindings matching `~/.configs/configs/nvim`
  - [x] Configurable keybindings via `[keys.normal]`, `[keys.insert]`, `[keys.visual]`, `[keys.oil]` in `config.toml` (supports Helix & Neovim key notation, nested tables, action macros, and `:ex` commands)
  - [x] Configurable theme selection & hot-reload (`:reload` / `:config-reload`) in `config.toml`
  - [x] Configurable finder popup size, layout (`[finder]`: width/height, prompt_position, preview_position, preview_size, flex_size, border), and theme scopes (`ui.finder.*`) replicating Neovim `fff.lua` / `telescope.lua` with pure black background
  - [x] Reference `runtime/config.toml` & end-to-end TOML config tests

- [x] Display hidden directories and hidden files in grey. (Similar to oil)
- [x] Win32 platform support while preserving Linux support (Win32 `LoadLibraryW` Tree-sitter parser loading, native Win32 UTF-16 clipboard, ConPTY release-event filtering, `cmd.exe /C` + `raw_arg` shell execution, `APPDATA`/`LOCALAPPDATA`/`USERPROFILE` config/state/data paths, Windows `.exe`/`.cmd`/`.bat` binary resolution, verbatim `\\?\` path normalization, Windows symlink handling).
- [x] Built-in `quicker.nvim`-inspired quickfix list (`BufferKind::Quickfix`, gutter columns with left-truncated filenames, `┃` borders, right-aligned source line numbers, active-line highlight, Tree-sitter syntax highlighting, `:qnext`/`:qprev`/`]q`/`[q`, `<leader>q` toggle, Finder `<C-q>` send-to-quickfix, `:qexport`/`:qimport`/`<leader>Qs`/`<leader>Ql` with non-file export guard, magic editable buffer applying changes on `:w` with immutable-entry guard, and fully configurable keybindings).
