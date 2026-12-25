# Plan: Implement `:new` Command

## Goal
Implement `:new` (and `:enew` / `:vnew`) Ex command to create and switch to a new empty `[No Name]` buffer (or open an optional filename argument), registered in buffer history and Ex command completion.

## Changes
- `crates/vee-editor/src/editor.rs`:
  - Handle `"new" | "enew"` in `execute_ex_command` to create a fresh empty `BufferKind::Scratch("[No Name]")` buffer and activate it (or open `arg` if provided).
  - Handle `"vnew"` to create a vertical split with a fresh empty buffer.
  - Add unit test pinning `:new` creating a distinct empty buffer, preserving previous buffer in history, and `:new <path>`.
- `crates/vee-editor/src/fugitive.rs`:
  - Add `("new", "Create new empty buffer")`, `("enew", "Create new empty buffer")`, and `("vnew", "Vertical split with new empty buffer")` to `EX_COMMANDS` and file-path completion.
