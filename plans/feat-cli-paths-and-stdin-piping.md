# CLI Path/Directory Arguments and Stdin Piping

## Problem
`vee` only opened `args.first()`, did not root the workspace when passed a directory, and did not support piping standard input (like `cmd | nvim` / `cmd | vee -`) with optional unsaved-buffer enforcement.

## Plan
1. Add `Editor::open_piped_input(&mut self, content: &str, require_save: bool) -> BufferId` in `crates/vee-editor/src/editor/buffers.rs`:
   - Loads piped text into a `[Stdin]` scratch buffer (reusing the initial empty `[No Name]` buffer when untouched).
   - Sets `buf.dirty = require_save` so by default `:q` exits cleanly without requiring a save, while `require_save = true` marks the buffer dirty and notifies the user (both via status message and via `:q` refusal until saved or `:q!`).
   - Also check `abs.is_dir()` in `Editor::open_path`.
2. Add `CliArgs` and `parse_cli_args` in `src/main.rs` supporting:
   - Multiple file/directory path arguments (and `--` end-of-options).
   - When a single directory is passed, root `workspace_root` at that directory and open it in Oil.
   - Explicit `-` or non-TTY stdin (`!std::io::stdin().is_terminal()`) to read piped stdin before entering raw mode, then reopen `/dev/tty` on Unix as `STDIN_FILENO` so the TUI reads keyboard input interactively.
   - `--require-save` (and `--confirm-stdin`) flag to mark piped input as requiring save and notify the user.
   - `--log-level <level>` / `--log-level=<level>`.
3. Add unit tests for `parse_cli_args` in `src/main.rs` and `Editor::open_piped_input` in `crates/vee-editor/src/editor/tests/buffers_and_windows.rs`.
