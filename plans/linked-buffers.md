# Plan: Linked Buffers (Zed-Inspired Multibuffer from Quickfix)

## Goal
Implement a Zed-inspired **linked buffers** concept in `vee` that lets the user view and edit multiple files inside a single unified virtual buffer with the full power of the editor (motions, visual mode, multicursor, regex find/replace, surround, folding, undo/redo, syntax highlighting, etc.).

Workflow:
1. Search files/matches via fuzzy finder (`<leader>sf`, `<leader>sg`, diagnostics, buffers, etc.) with live previews.
2. Add **all** matching results from the fuzzy finder into the quickfix list (`<C-q>`), removing the preview pagination/time-budget truncation.
3. Open the quickfix files as one unified linked buffer via `<leader>Qb` (Normal), `g<CR>` (Quickfix), or `:quickfix link` / `:qf link` / `:linked`.
4. Edit freely across all files in one buffer, fold/unfold entire files (`za` / `zM` / `zR`), jump between files (`]]` / `[[`), open any file standalone at cursor (`<CR>`), and persist all modified files atomically with `:w` / `:wa` / `:wq`.

## Architecture

### 1. Exhaustive Finder Results for Quickfix (`crates/vee-finder` & `features/finder.rs`)
- Add `FffEngine::find_files_all(query, current_file, max_results)` querying all indexed matches (up to `max_results`, e.g. 10,000) instead of the 100-item preview cap.
- Add `FffEngine::live_grep_all(query, mode, max_results)` paginating through `GrepSearchOptions::file_offset` via `GrepResult::next_file_offset` with `time_budget_ms = 0` (`enforce_time_budget = false`) so no grep matches are truncated by the 80ms preview budget or 200-match preview page limit.
- Update `Editor::finder_send_to_quickfix` to fetch exhaustive matches for `FindFiles` and `LiveGrep` before populating the quickfix list.

### 2. Core Buffer Type & Sentinel (`crates/vee-core`)
- Add `BufferKind::Linked` and `SpecialBufferType::Linked` (`modifiable: true`, `listed: true`, `reloadable: true`, `auto_save: false`, display name `"[Linked]"`).
- Export `LINKED_HEADER_SENTINEL: char = '\u{1e}'` and `parse_linked_header_line(&str) -> Option<usize>` as the single source of truth shared across `vee-core`, `vee-ui`, and `vee-editor`.

### 3. Zed-Inspired Multibuffer Rendering (`crates/vee-ui`)
- Add `LinkedHeaderRow` and `LinkedViewportData` (`headers` + sorted `section_starts`) to `ViewportOptions`.
- Render header sentinel lines as full-width Zed-style file header banners: fold chevron (`▼`/`▶`), Nerd Font devicon with language color, relative path, modified (`[+]`) / read-only (`[RO]`) indicators, horizontal rule, and line count.
- Render content lines with each file's own **1-based local line number** (and accurate relative line numbers when `relative_line_numbers = true`), mirrored git signs, diagnostics, indent guides, wrapping, and per-file Tree-sitter syntax highlights.
- Update lualine filename & location components to show `Linked (N files) › <current section path>` and local file line/column.

### 4. Linked Buffer Engine (`crates/vee-editor/src/features/linked.rs`)
- Represent each unique text file/buffer from quickfix as a `LinkedSection` (preserving first-seen order, skipping binary/image/directory/immutable special targets, preserving CRLF and trailing newline round-trip fidelity).
- Link directly to already-open `BufferId`s (capturing unsaved in-memory edits) while keeping unopened files lightweight until saved or explicitly opened.
- **Indestructible header protection**: `sanitize_linked_transaction` runs in `apply_tx_to_buffer`, stripping `\u{1e}` from user inserts and splitting/clipping changes around header intervals `[0..h_end_0]` and `[prev_nl_i..h_end_i]` (and read-only sections), including clean last-line `dd` adjustment before a header.
- **Bidirectional live sync**: edits/undo/redo in the linked buffer sync immediately to any open backing `BufferId` (updating splits, Tree-sitter, git signs, and LSP), and edits/saves in an open backing `BufferKind::File` sync back into the linked buffer (guarded by `syncing_linked`).
- **Viewport-scoped per-section Tree-sitter highlighting**: only parses sections overlapping the visible viewport, reusing open backing buffers' `SyntaxState` where available.
- **Full editor integration**:
  - `:w` / `:w!` / `:wa` / `:wq`: writes all modified sections (open buffers via `save_file_buffer` and disk-only files with mtime conflict checks), preserving exact line endings & trailing newlines.
  - `:e` / `:e!`: reloads sections from open buffers / disk.
  - Folding (`za`/`zc`/`zo`/`zM`/`zR`): fold/unfold entire file sections on headers or code blocks within a section.
  - Comments (`gcc`), indent, trim trailing whitespace, sort, search (`/`, `?`, incsearch), and yank register stripping skip/protect header lines and use each section's language.
  - Section navigation (`]]` / `[[`) and standalone file jump (`<CR>`).

### 5. Keymaps, Commands, and Configs
- Add `KeyAction::{QuickfixOpenLinked, LinkedOpenFile, LinkedNextSection, LinkedPrevSection}` and `[keys.linked]` table registered in `SpecialBufferRegistry`.
- Bind `<leader>Qb = "quickfix_open_linked"` in `[keys.normal]`, `g<CR> = "quickfix_open_linked"` in `[keys.quickfix]`, and `<CR>`, `]]`, `[[` in `[keys.linked]` in both `defaults/config/keymaps.toml` and `~/.config/vee/config/keymaps.toml`.
- Add `:quickfix link` / `:qf link` (and `:linked`) Ex commands with completion.

## Verification
- Unit tests for exhaustive finder queries (`find_files_all`, `live_grep_all` pagination past 200 matches).
- Unit tests for header sentinel parsing, lossless LF/CRLF/trailing-newline reconstruction, `sanitize_linked_transaction` (every Vim edit/delete/visual-across-headers/substitute/readonly case), and register header stripping.
- End-to-end `Editor` tests: finder `<C-q>` -> quickfix (all files) -> `<leader>Qb` linked buffer -> multi-file editing (`:%s`, multicursor, `gcc`, `dd`, visual across headers, undo/redo) -> `:w` persistence -> live bidirectional sync with open buffers -> folding (`za`/`zM`/`zR`) -> `]]`/`[[` & `<CR>` jump -> rendering verification (header banners, local line numbers, lualine).
- `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace --lib --bins --tests`, `scripts/bench-vs-helix.sh`, and `cargo install --path .`.
