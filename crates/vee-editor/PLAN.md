# vee-editor Plan: `:restart` / `:restart!` Command

## Goal
Implement a Neovim-style `:restart` / `:restart!` Ex command that cleanly restarts the `vee` process in-place, preserving workspace root and active file/directory target, respecting unsaved changes unless `!` is provided, and seamlessly picking up freshly rebuilt binaries (e.g. after `cargo install --path .` on Linux).

## Changes
- [x] `crates/vee-editor/src/editor.rs`:
  - Add `pub should_restart: bool` and `pub restart_args: Vec<String>` to `Editor`.
  - Add `request_restart(&mut self, force: bool, arg: &str)`:
    - Refuse with `"No write since last change (add ! to override)"` if `!force` and any buffer is dirty.
    - Resolve restart arguments: explicit `arg` > active file path > active Oil directory > last open file buffer > empty (opens workspace root).
    - Set `should_restart = true` and `should_quit = true`.
  - Handle `"restart"` and `"restart!"` in `execute_ex_command`.
  - Add `pub fn resolve_restart_exe(current_exe: PathBuf) -> PathBuf` stripping Linux's `" (deleted)"` suffix when the binary was replaced on disk.
- [x] `src/main.rs`:
  - Scope `TerminalGuard` and `Editor` so terminal state (raw mode, alternate screen, cursor) and editor resources (LSP children) are cleanly dropped before re-exec.
  - When `should_restart` is `true`, re-exec the resolved executable in `workspace_root` with `restart_args` (using `CommandExt::exec` on Unix).
- [x] Tests & Benchmarks:
  - Add E2E tests for `:restart` dirty-buffer guard, `:restart!` override, target argument resolution (file, oil dir, explicit arg), and `resolve_restart_exe` `(deleted)` suffix handling.
  - Run `cargo test --workspace` and `./scripts/bench-vs-helix.sh`.
