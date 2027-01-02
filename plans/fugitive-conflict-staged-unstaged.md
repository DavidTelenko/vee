# Plan: Fugitive Git Conflict Staged / Unstaged Parity

## Goal
Ensure git merge/rebase conflicts appear and behave properly across `Unstaged` and `Staged` sections in Fugitive, matching `vim-fugitive`.

## Root Causes Found
1. `GitStatusView::load` put all conflicts (`UU`, `AA`, `DD`, `AU`, `UA`, `DU`, `UD`) exclusively into `Unstaged` with hardcoded `code: 'U'`, omitting them from `Staged` and dropping their true `X`/`Y` codes (`A`/`D`/`U`).
2. `GitStatusView::unstage_entry` ran `git restore --staged` (which fails on unmerged paths) and fell back to `git rm --cached`, deleting conflicted files from the index instead of running `git reset -q -- <paths...>`.
3. `GitStatusView::stage_entry` / `stage_section` ran `git add --` instead of `git add -A --` for `Unstaged` entries (failing to stage deletions cleanly) and did not guard section applicability (`s` on `Staged` / `u` on non-`A` `Unstaged`).
4. `FugitiveAction::count_policy` mapped `Discard` and `VisualDiscard` (plus other count-consuming Fugitive actions) to `CountPolicy::Discard`, wiping `self.count` before `2X` (`--ours`) and `3X` (`--theirs`) ran.
5. `discard_entry_with_count` did not handle deleted-side conflicts (`DU` on `2X`, `UD` on `3X`), bare `X` conflict guidance (`"Use 2X for --ours or 3X for --theirs"`), or combined conflict hunk guards (`diff --cc` / `@@@`).
6. `F::DiffOpen` on `Staged` conflict entries showed `* Unmerged path ...` instead of the combined diff, and `F::Commit` rejected empty-diff merge commits when `MERGE_HEAD` was present.

## Steps
1. Update `crates/vee-git/src/status.rs`:
   - Parse all conflict `XY` pairs into both `Staged` (`code: x`) and `Unstaged` (`code: y`) with `is_conflict: true`.
   - Use `git add -A --` for `Unstaged` staging (and no-op on `Staged`), `git reset -q -- <paths...>` for unstaging (with `Staged` + `Unstaged 'A'` guard and `orig_path` support).
   - Match `vim-fugitive` conflict discard semantics (`2X`/`3X` with delete-side check, bare `X` guidance/delete, and conflict hunk rejection).
   - Preserve `diff --cc`/`diff --combined` headers in `parse_file_diff_hunks`.
2. Update `crates/vee-editor/src/config/keymap.rs`:
   - Set `CountPolicy::Native` for `FugitiveAction` variants that consume `self.count` (`Discard`, `VisualDiscard`, `Goto*`, `OpenGitignore`, `AddToExclude`, `Stash*`, `BlameParent*`).
3. Update `crates/vee-editor/src/features/git/fugitive.rs`:
   - Enforce section guards & buffer sign syncing in normal/visual stage, unstage, toggle, and discard handlers.
   - Surface conflict errors via `set_status_error`, show combined diff on `dd` for conflict entries, and allow `cc` when `MERGE_HEAD`/`CHERRY_PICK_HEAD`/`REVERT_HEAD` is present.
4. Add unit tests in `crates/vee-git` and E2E tests in `crates/vee-editor` covering `UU`, `AA`, `DU`, `UD`, `s`, `u`, `-`, `X`, `2X`, `3X`, `=`, `dd`, and visual mode.
5. Run tests & `cargo clippy --workspace --all-targets -- -D warnings`, move item from `TODO.md` to `HISTORY.md`, and commit.
