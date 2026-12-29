# Plan: Drive Linked Buffer Directly from Quickfix (Single Source of Truth)

## Goal
Make `Editor.quickfix` the sole source of truth for the linked multibuffer (`BufferKind::Linked`), removing redundant `:linked add/remove/reset` commands and `<leader>La`/`<leader>Lr`/`<leader>Lx` bindings. Quickfix serialization (`:qf export` / `:qf import`, `<leader>Qs` / `<leader>Ql`) now automatically serializes and restores linked buffer membership.

## Design

### 1. Unified Sync (`crates/vee-editor/src/features/linked.rs`)
- Replace `linked_add`, `linked_remove`, `linked_reset`, and `open_or_focus_linked` with:
  - `sync_linked_with_quickfix(&mut self)`: reconciles an open `BufferKind::Linked` buffer in-place against `self.quickfix.entries`:
    - Computes ordered unique `LinkedTarget`s from `self.quickfix`.
    - Removes sections no longer present in quickfix by deleting their exact char ranges (preserving remaining sections' unsaved edits and folds).
    - Appends new quickfix targets directly to the end of the linked buffer rope (preserving existing edits and folds).
    - Closes and purges the linked buffer if quickfix becomes empty.
  - `open_quickfix_as_linked(&mut self)`: if a linked buffer already exists, runs `sync_linked_with_quickfix()` (preserving unsaved edits and folds) and focuses it at the active quickfix entry; otherwise builds a fresh linked buffer from `self.quickfix`.
  - Helper `linked_section_has_unsaved_disk_only(&self, target) -> bool` and `linked_has_unsaved_disk_only(&self) -> bool` so quickfix removal/clear can refuse to discard unsaved disk-only linked edits unless `!` is passed, keeping quickfix and linked strictly in sync.

### 2. Quickfix Operations Drive Linked Buffer (`crates/vee-editor/src/features/quickfix.rs`)
- `set_quickfix_entries`: calls `sync_linked_with_quickfix()` after updating quickfix.
- `clear_quickfix(force: bool)` (`:qf clear` / `:qf clear!`): guards against unsaved disk-only linked edits unless `force`, clears quickfix, and calls `sync_linked_with_quickfix()` (closing the linked buffer).
- `quickfix_add(arg)` (`:qf add` / `<leader>Qa`): adds to quickfix and calls `sync_linked_with_quickfix()` (appending new file into open linked buffer automatically).
- `quickfix_remove(force: bool)` (`:qf remove` / `:qf remove!` / `<leader>Qr`):
  - Inside `BufferKind::Linked`: targets the file section under the cursor, guards against unsaved disk-only edits unless `force`, removes all quickfix entries for that file, syncs quickfix buffer, and calls `sync_linked_with_quickfix()` (removing that section or closing the linked buffer if empty).
  - Inside `BufferKind::Quickfix`: removes the focused entry under cursor (checking dirty disk-only guard if it's the last quickfix entry for that file) and calls `sync_linked_with_quickfix()`.
  - Outside both: removes the entry matching current file/line (or `quickfix.current`) and calls `sync_linked_with_quickfix()`.

### 3. Simplify Commands, Keymaps & Configs
- Remove `KeyAction::{LinkedAdd, LinkedRemove, LinkedReset}` and `LINKED_SUBCOMMANDS`.
- Simplify `:linked` to simply invoke `open_quickfix_as_linked()`.
- Support `:qf remove!` and `:qf clear!`.
- Remove `<leader>La`, `<leader>Lr`, `<leader>Lx` from `defaults/config/keymaps.toml` and `~/.config/vee/config/keymaps.toml`, and `"<leader>L" = "Linked"` from `defaults/config/plugins.toml`.

## Verification
- Update E2E test to verify single-source-of-truth workflow: `<leader>Qa` / `:qf add` dynamically appending into open linked buffer (preserving edits & folds), `<leader>Qr` / `:qf remove[!]` removing cursor's section inside linked buffer and focused entry inside quickfix, `:qf clear[!]` closing linked buffer, and `:qf export` -> `:qf clear` -> `:qf import` -> `<leader>Qb` round-trip serialization of the linked buffer!
- `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace --lib --bins --tests`, `scripts/bench-vs-helix.sh`, and `cargo install --path .`.
