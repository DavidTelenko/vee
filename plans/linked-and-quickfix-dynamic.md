# Plan: Dynamic Quickfix (`qf add/remove`) & Linked Buffer (`:linked add/remove/reset`)

## Goal
Add dynamic element management to both the quickfix list and the linked multibuffer:
- Quickfix: `:quickfix add` / `:qf add [path[:line[:col]]]`, `:quickfix remove` / `:qf remove`, bound to `<leader>Qa` and `<leader>Qr`.
- Linked buffer: `:linked add [path]`, `:linked remove[!] [path]`, `:linked reset[!]`, bound to `<leader>La`, `<leader>Lr`, and `<leader>Lx`.

## Design

### 1. Quickfix Add & Remove (`crates/vee-editor/src/features/quickfix.rs`)
- `QuickfixList::add_entry(entry, root, trim_mode) -> Result<usize, usize>`:
  - Deduplicates exact `(target, line)` entries (returning existing index if already present).
  - Assigns monotonic `id`, computes `display_path`, re-applies `TrimWhitespaceMode`, updates `current` to the newly added index.
- `QuickfixList::remove_entry(idx, trim_mode) -> Option<QuickfixEntry>`:
  - Removes entry at `idx`, adjusts `current` (clamping to remaining entries or `None` when empty), re-applies `TrimWhitespaceMode`.
- `Editor::quickfix_add(arg: Option<&str>)`:
  - With `arg`: parses `<path>[:<line>[:<col>]]`, resolves against `workspace_root`, loads line text from open buffer or disk.
  - Without `arg`: adds current file/scratch buffer at cursor `(line, col)` (or active section + local line/col when inside `BufferKind::Linked`, or file under cursor in `BufferKind::Oil`).
  - Syncs `BufferKind::Quickfix` if open.
- `Editor::quickfix_remove()`:
  - Inside `BufferKind::Quickfix`: removes the focused entry on the cursor's current line (resolved via concealed `/<id> ` prefix).
  - Outside `BufferKind::Quickfix`: removes matching entry for current buffer/line (or current buffer, or `quickfix.current` fallback).
  - Syncs `BufferKind::Quickfix`.

### 2. Linked Buffer Add, Remove & Reset (`crates/vee-editor/src/features/linked.rs`)
- `Editor::linked_add(arg: Option<&str>) -> Option<BufferId>`:
  - Resolves target from `arg` or active buffer (`File`, `Scratch`, `Oil` entry under cursor, or `Quickfix` entry under cursor).
  - Rejects images, directories, binaries, and duplicates already present in the linked buffer.
  - If a linked buffer already exists, appends `\n\u{1e}<id>\n<body>` directly to its rope via a single transaction so existing unsaved edits and folds remain intact.
  - If no linked buffer exists yet, creates one containing the added file (keeping focus on the current file so multiple files can be queued with `<leader>La`, then opened with `:linked`).
- `Editor::linked_remove(arg: Option<&str>, force: bool)`:
  - Inside `BufferKind::Linked` (with no arg): removes the section containing the cursor.
  - Outside `BufferKind::Linked` (with no arg): removes the section matching the active file/buffer.
  - With `arg`: matches section by path or display path.
  - Refuses to drop a dirty disk-only section unless `force` (`:linked remove!`).
  - Deletes exact section char range (preserving all other sections' edits and folds), or closes/purges the linked buffer when removing its last section.
- `Editor::linked_reset(force: bool)`:
  - Refuses if any disk-only section has unsaved changes unless `force` (`:linked reset!`).
  - Closes and purges the linked buffer and clears `linked_views`.
- `:linked` (no args / `open`): focuses existing linked buffer if already populated, otherwise builds from quickfix.

### 3. Keymaps, Commands & Configs
- Add `KeyAction::{QuickfixAdd, QuickfixRemove, LinkedAdd, LinkedRemove, LinkedReset}`.
- Update `EX_COMMANDS`, `QUICKFIX_SUBCOMMANDS`, and add `LINKED_SUBCOMMANDS` (`open`, `add`, `remove`, `reset`) for command-line autocompletion.
- Update `defaults/config/keymaps.toml`, `defaults/config/plugins.toml` (`"<leader>L" = "Linked"`), and `~/.config/vee/config/{keymaps,plugins}.toml`.

## Verification
- Unit & E2E tests covering `:qf add/remove`, `<leader>Qa`/`<leader>Qr` (in files and focused in quickfix), `:linked add/remove/reset`, `<leader>La`/`<leader>Lr`/`<leader>Lx` (dynamic append preserving edits & folds, removing cursor's section inside linked buffer, removing last section, dirty disk-only guard + `!` override, and reset).
- `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace --lib --bins --tests`, `scripts/bench-vs-helix.sh`, and `cargo install --path .`.
