# Plan: Optimize Fugitive Push UX, Reload, Push Indicator & File Open

1. `crates/vee-git/src/status.rs`:
   - Optimize `GitStatusView::load`:
     - Parse branch, upstream, and ahead/behind counts directly from `git status --porcelain=v1 -b` in a single invocation.
     - Run independent git metadata queries (`status --porcelain=v1 -b`, `rev-parse --git-dir`, `config --get-regexp`, `rev-parse @{push}`) concurrently with `std::thread::scope`.
     - Skip `git stash list` when `.git/refs/stash` and `.git/logs/refs/stash` do not exist.
     - Skip `git log {up}..HEAD` when `ahead == 0` and `git log HEAD..{up}` when `behind == 0`; run both concurrently when both > 0.
2. `crates/vee-editor/src/editor.rs` & `crates/vee-editor/src/fugitive.rs`:
   - Make `fugitive_push` and `:Git push` / `:Gpush` asynchronous on a background thread using an `mpsc::Receiver<GitPushResult>` polled in `poll_lsp_events()` (plus `wait_for_git_push()` for tests).
   - Track `git_push_in_flight: Option<GitPushState>` and render an animated push indicator in the statusline (e.g. `main ↑⠋`) and status message while pushing.
   - On push completion, refresh `self.git_branch` and reload **all** open `BufferKind::GitStatus` buffers for that repository (even when unfocused), and never replace a Fugitive buffer with a `GitObject` buffer on `:Git push`.
   - When opening a file (or commit/stash) from Fugitive (`<CR>` / `o` / `O`), focus the window below Fugitive (if one exists) and replace its buffer instead of replacing Fugitive or adding a new split.
3. Add/update tests (`e2e_fugitive_push_and_which_key`, `e2e_fugitive_open_file_replaces_buffer_below`) and benchmark `GitStatusView::load`.
