# Plan: Route Non-Interactive Fugitive Commit/Amend Actions Through Async Git Runner

## Goal
Ensure `ce` (`CommitAmendNoEdit`), `cRe` (`CommitResetAuthorNoEdit`), `cf` (`CommitFixup`), and `cs` (`CommitSquash`) never fail silently under `hide_cmdline = true` and surface git/hook output identically to `cc`/`ca`.

## Root Causes Found
1. `F::CommitAmendNoEdit` (`ce`), `F::CommitResetAuthorNoEdit` (`cRe`), `F::CommitFixup` (`cf`), and `F::CommitSquash` (`cs`) called synchronous `vee_git` helpers (`git_commit_amend_no_edit`, `git_commit_fixup`, `git_commit_squash_no_edit`) instead of `open_git_commit_buffer_with_opts` / `spawn_git_command`, even though `CommitOptions` and `open_git_commit_buffer_with_opts` already supported `--no-edit`, `--reset-author`, `--fixup`, and `--squash`.
2. On any failure (such as a failing `.githooks/pre-commit` hook like missing `taplo` on `PATH`), the error was written only to `self.status_message`, which is hidden when `hide_cmdline = true` (the default) and truncated at newlines otherwise, making `ce` appear to do nothing.
3. Running commit hooks synchronously also blocked the editor event loop and skipped full post-job state refresh (`git_branch`, completion caches, all `GitStatus` buffers, and `git_signs`).

## Steps
1. Update `open_git_commit_buffer_with_opts` in `crates/vee-editor/src/features/git/fugitive.rs`:
   - Build descriptive titles (`git commit --amend --no-edit`, `git commit --amend`, `git commit --fixup`, `git commit --squash`, `git commit`).
   - Only enable the `GIT_EDITOR` shim when interactive (`!opts.no_edit && opts.fixup.is_none()`).
2. Route `F::CommitAmendNoEdit`, `F::CommitResetAuthorNoEdit`, `F::CommitFixup`, and `F::CommitSquash` through `open_git_commit_buffer_with_opts` and drop the unused `git_commit_amend_no_edit` import.
3. Add E2E tests in `tests/fugitive_git_editor.rs` covering:
   - `ce` (`CommitAmendNoEdit`) succeeding and auto-closing `GitOutput` while refreshing `GitStatus`.
   - `ce` failing due to a `pre-commit` hook with `hide_cmdline = true`, keeping `GitOutput` open with the full hook error message.
   - `ca` (`CommitAmend`) completing end-to-end via the editor shim (`:x`).
   - `cRe` (`CommitResetAuthorNoEdit`) succeeding via the async git runner.
4. Run tests, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo install --path .`, update `HISTORY.md`, commit cleanly (preserving unrelated staged files), and notify.
