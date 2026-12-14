# Plan: Global OilCache & Multi-Buffer Mutator (`oil.nvim` parity)

1. **`crates/vee-oil/src/lib.rs`**:
   - Add `OilCache` (mirroring `oil.nvim/lua/oil/cache.lua`):
     - Monotonic globally unique `next_id: u32` across all directories.
     - `dir_entries: HashMap<PathBuf, HashMap<String, OilEntry>>`, `entries_by_id: HashMap<u32, OilEntry>`, `parent_dir_by_id: HashMap<u32, PathBuf>`.
     - `open_view(&mut self, dir, show_hidden)` refreshes a directory while preserving existing IDs for unchanged names and assigning fresh globally unique IDs to newly discovered entries.
     - `format_id(id)` pads to `max(3, digits(next_id))`.
     - `apply_op(&mut self, op)` updates cache entries after execution (create/delete/rename/copy).
   - Add `OilDiff`, `ParseError`, and `parse_buffer(&OilCache, &OilView, buffer_text)` (mirroring `oil.nvim/lua/oil/mutator/parser.lua`):
     - Detects new files/dirs/symlinks, deletes (respecting `show_hidden`), renames/moves/copies, symlink target changes (ignoring trailing slashes), entry type changes (file <-> dir), and David's `feat/rename-move` moving into new nested directories (`/001 new/a.txt`).
     - Reports structured `ParseError`s: malformed ID, empty filename after ID, unknown ID, leading `/` on new entry, duplicate filename.
   - Add `try_plan_multi_buffer_operations(&OilCache, &[(&OilView, &str)]) -> Result<Vec<FsOp>>` and `enforce_action_order(Vec<FsOp>) -> Result<Vec<FsOp>>` (mirroring `oil.nvim/lua/oil/mutator/init.lua` + `trie.lua`):
     - Cross-buffer diff aggregation by global entry ID:
       - Deleted in source buffer + pasted in dest buffer -> `FsOp::Rename` (MOVE) (+ `FsOp::Copy` if pasted multiple times).
       - Kept in source buffer + pasted in dest buffer -> `FsOp::Copy` (COPY).
       - Deleted in source buffer + not pasted -> `FsOp::Delete`.
     - Nested path creation and brace alternation (`foo.{js,test.js}`).
     - Dependency-ordered topological sort via path-component Trie: parent creates before child ops, child ops before parent delete/move/copy, vacating deletes/moves before creates/moves/copies to the same path, move-cycle resolution via temp path, parent-into-self loop rejection.
     - Rejects overwriting existing files/dirs/symlinks on disk unless vacated in the same batch.
2. **`crates/vee-editor/src/editor.rs`**:
   - Add `pub oil_cache: vee_oil::OilCache` to `Editor`.
   - Reuse existing oil buffer for the same directory in `open_oil_selecting` (preserving dirty edits if modified; refreshing clean buffers from disk with preserved IDs).
   - On `:w` in an oil buffer, gather all modified oil buffers (plus active) and plan via `oil_cache.try_plan_multi_buffer_operations`.
   - On confirm, execute operations, update moved open file/oil buffer paths (`update_moved_buffers`), and refresh all open oil buffers + mark them clean (`dirty = false`).
3. **Tests**:
   - Unit tests in `crates/vee-oil` for cross-directory move, cross-directory copy, no ID collision across directories, parser errors, rename-into-new-dir, dependency ordering, move cycles, parent-into-self rejection.
   - E2E tests in `crates/vee-editor` for `dd` in dirA + `p` in dirB -> moves file (not copying dir above!), `yy` in dirA + `p` in dirB -> copies file, all buffers marked clean after `:w`, and open file buffer path updated on rename/move.
