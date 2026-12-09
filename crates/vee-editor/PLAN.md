# Plan: Support Running Terminal Commands via `:!<command>`

1. In `crates/vee-editor/src/editor.rs`:
   - Add `last_shell_cmd: Option<String>` to `Editor` to support `:!!` (re-running the previous shell command).
   - Intercept `trimmed.strip_prefix('!')` in `execute_ex_command` and route to `Editor::execute_shell_command`.
   - In `execute_shell_command`:
     - Expand standalone `%` tokens to the active file path (or Oil directory).
     - Run `sh -c <cmd>` in the active Oil directory (if in Oil) or `self.workspace_root` via `tokio::process::Command`.
     - Check external file modifications / refresh Oil view if the active buffer is Oil (so filesystem commands like `:!touch` or `:!mkdir` update immediately).
     - Show single-line / empty output in `status_message`; open multi-line output or error output in a `BufferKind::Scratch("!<cmd>")` buffer so it can be navigated/yanked like any buffer.
2. Add E2E test `e2e_ex_bang_runs_shell_commands` verifying:
   - `:!echo hello` reports `"hello"` in `status_message`.
   - Multi-line `:!printf 'line1\nline2\nline3\n'` opens a scratch output buffer with all 3 lines.
   - `:!!` repeats the previous shell command.
   - Non-zero exit status is reported clearly.
   - Running `:!touch created.txt` in an Oil buffer executes in the Oil directory and refreshes the Oil view.
3. Run workspace tests and Helix benchmark, mark item done in `TODO.md`, and commit with co-author.
