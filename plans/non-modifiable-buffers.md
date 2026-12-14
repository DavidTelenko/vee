# Non-Modifiable Special Buffer Enforcement

## Problem
Read-only / non-modifiable special buffers (such as `GitStatus`, `UndoTree`, `GitDiff`, `GitBlame`, `GitLog`, `GitObject`, `GitGrep`, `GitOutput`) could still be mutated via `p`/`P` (paste), `i`/`a`/`o`/`O`/`R` (Insert/Replace mode), `x`/`dd`/`cc`, etc. In particular, pressing `p` in Fugitive followed by `<Esc>` or an unbound key replayed `p` into built-in `paste`, mutating the status buffer.

## Fix
1. **`vee-core/src/buffer.rs`**:
   - Add `Buffer::is_modifiable(&self) -> bool` (`!self.readonly && self.kind.traits().modifiable`).
   - Initialize `Buffer.readonly = !kind.traits().modifiable` in `Buffer::new`.
2. **`vee-editor/src/editor.rs`**:
   - Add `Editor::guard_modifiable(&mut self) -> bool`.
   - Enforce `is_modifiable()` in `apply_tx_to_buffer`, `paste`, Insert/Replace entry keys (`i`, `a`, `I`, `A`, `o`, `O`, `R`), and `dispatch_builtin_key` mode guard.
   - Cancel `pending_custom_keys` cleanly on `<Esc>` instead of replaying the cancelled prefix into built-in Normal dispatch.
3. **Tests**:
   - Add tests verifying `p`, `p<Esc>`, `i`, `x`, `dd` cannot modify `GitStatus` or `UndoTree` buffers and cannot enter Insert mode.
