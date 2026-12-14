# Phase 2: Async Git Runner, Output Split & `GIT_EDITOR` IPC Shim

## Goal
Replace the synchronous/virtual `BufferKind::GitCommit` and push-only background runner with:
1. A real `GIT_EDITOR` / `GIT_SEQUENCE_EDITOR` localhost TCP IPC shim (`vee --editor-shim <addr> <file>`) so any interactive git prompt opens as a regular `BufferKind::File` buffer and resumes git on close (`:x`, `:wq`, `:q`, `:q!`, `:cq`).
2. A general async streaming git command runner that streams live output into a bottom split (`BufferKind::GitOutput`), keeps focus in the current window, auto-closes on exit `0` for mutating/interactive commands, and stays open on errors or read-only output commands.

## Steps
1. **`vee-core/src/buffer.rs` & `vee-ui/src/lualine.rs`**:
   - Add `SpecialBufferType::GitOutput` and `BufferKind::GitOutput { title: String, repo_root: PathBuf }`.
   - Remove `BufferKind::GitCommit`.
2. **`vee-editor/src/special_buffer.rs`**:
   - Register `GitOutputSpecialBuffer` with `q` / `gq` -> `KeyAction::WindowClose`.
3. **`vee-editor/src/git_runner.rs`**:
   - Implement `EditorShimServer` (localhost ephemeral TCP listener), `EditorShimRequest`, `run_editor_shim_cli(args)` (TCP client returning exit code `0` or `1`), and `format_git_editor_command(exe, addr)` (POSIX-quoted forward-slash path for Windows MSYS2 + Unix compatibility).
   - Implement `GitJobSpec`, `GitJobEvent`, `is_auto_close_subcommand(args)`, and `spawn_git_job(...)` streaming stdout/stderr with `GIT_TERMINAL_PROMPT=0`, `GIT_PAGER=cat`, and `GIT_EDITOR`/`GIT_SEQUENCE_EDITOR`.
4. **`src/main.rs`**:
   - Handle `--editor-shim <addr> <file>` at process startup before entering raw terminal mode, exiting with the shim's exit code.
5. **`vee-editor/src/editor.rs` & `fugitive.rs`**:
   - Wire `EditorShimServer`, `git_editor_sessions`, and `git_job_tx`/`git_job_rx` into `Editor` and `poll_lsp_events()`.
   - Add `:cq` / `:cquit` Ex command (sends exit code `1` for shim buffers; otherwise quits with exit code semantics).
   - Hook `:x`, `:wq`, `:q`, `:q!`, `:bd` / `window_close` to complete `git_editor_sessions` with `0` (or `1` for `:cq`) without setting `should_quit = true`.
   - Route `cc`/`ca`/`ce`/`cw`/`ri`/push/pull/fetch and `:Git <args>` through the async streaming runner + output split.
   - Remove `BufferKind::GitCommit`, `git_commit_opts`, `git_push_tx`/`git_push_rx`.
6. **Tests & Verification**:
   - Unit tests for `EditorShimServer` + `run_editor_shim_client`, `is_auto_close_subcommand`, and `format_git_editor_command`.
   - Real end-to-end integration tests (`tests/fugitive_git_editor.rs` using `env!("CARGO_BIN_EXE_vee")` + real temp git repos) covering `:x` commit, `:q` empty-message abort, `:cq` explicit abort, streaming output split auto-close on exit `0`, keep-open on non-zero exit, and keep-open for read-only commands.
   - Update existing `editor.rs` fugitive tests that previously asserted `BufferKind::GitCommit`.
   - Run `cargo test --workspace`.
