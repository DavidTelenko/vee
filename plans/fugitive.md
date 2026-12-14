# Refactor Fugitive Plugin

Closely follow the reference implementation in `vim-fugitive` (`/home/david/.local/share/nvim/lazy/vim-fugitive/` or `%USERPROFILE%\AppData\Local\nvim-data\lazy\vim-fugitive\`), specifically `doc/fugitive.txt`, `autoload/fugitive.vim`, and `ftplugin/fugitive*.vim`.

## Architectural Decisions

1. **Unified Special Buffer Trait & Contextual Keymap Overlay**
   - Define a `SpecialBuffer` abstraction/trait describing buffer capabilities (read-only/modifiable, reloadable, syntax/highlighting, contextual keymap overlay, close/save hooks).
   - Special buffers apply a contextual keymap overlay on top of global keybindings (Normal & Visual modes), overriding only what is bound for that buffer type while preserving default motions/operators/window commands.
   - Support user-configurable keymap overrides on top of built-in defaults (consistent with existing `keymaps.oil`).
   - Migrate **Oil** and **UndoTree** to this same abstraction alongside **Fugitive**, eliminating ad-hoc `handle_fugitive_*` / `BufferKind::Oil` key-interception branches in `editor.rs`.

2. **Interactive Git Prompts via Real `GIT_EDITOR` IPC Shim**
   - Reuse the `vee` binary itself as `GIT_EDITOR` (e.g. `vee --editor-shim <addr>`) talking over a localhost TCP/IPC listener hosted by `Editor`.
   - Any interactive git command (`git commit`, `git commit --amend`, `git rebase -i`, `git tag -a`, `git add -e`, etc.) opens the target file (`.git/COMMIT_EDITMSG`, `git-rebase-todo`, etc.) as a **regular `BufferKind::File` buffer** (removing the special `BufferKind::GitCommit` hack).
   - Standard Vim/git exit semantics:
     - `:x` / `:wq` saves and closes the buffer -> shim exits `0` (git proceeds).
     - `:q` on an unmodified buffer closes it -> shim exits `0` (git aborts on empty commit message, etc.).
     - `:cq` closes the buffer -> shim exits `1` (explicitly aborts interactive operations like `rebase -i` or `amend`).
   - Set `GIT_TERMINAL_PROMPT=0` so git fails cleanly in the output split instead of hanging on stdin prompts (rely on `ssh-agent` / git credential helpers).

3. **Async Command Output Split**
   - Stream live stdout/stderr of git commands into a bottom output split (`BufferKind::GitOutput` / special buffer).
   - Keep window focus in the current window while output streams.
   - Auto-close the output split on exit code `0` for mutating/interactive commands (`commit`, `push`, `pull`, `fetch`, `rebase`, `merge`, `revert`, `cherry-pick`, `stash`, `checkout`, `switch`, `reset`, etc.) and refresh open fugitive status buffers.
   - Keep the output split open (unfocused, inspectable with `<C-w>j` etc.) on any non-zero exit code, and for read-only output commands (`:Git log`, `:Git show`, `:Git diff`, `:Git branch`, `:Git -p ...`, etc.).

4. **Non-Obsolete `vim-fugitive` Command Surface**
   - Prioritize `:Git` / `:G` for all git subcommands (`:Git`, `:Git <args>`, `:Git! <args>`, `:Git -p/--paginate <args>`, `:Git blame`, `:Git difftool`, `:Git mergetool`, `:Git commit`, `:Git push`, `:Git pull`, `:Git fetch`, `:Git rebase`, `:Git revert`, `:Git merge`, etc.).
   - Keep only non-deprecated `:G*` commands from `doc/fugitive.txt`:
     - Object navigation: `:Gedit`, `:Gsplit`, `:Gvsplit`, `:Gtabedit`, `:Gpedit`, `:Gdrop`, `:Gread`, `:Gwrite`, `:Gwq`
     - Diffs: `:Gdiffsplit`, `:Gvdiffsplit`, `:Ghdiffsplit`
     - File ops: `:GMove`, `:GRename`, `:GDelete`, `:GRemove`, `:GUnlink`
     - Quickfix/location/search: `:Gclog`, `:Gllog`, `:Ggrep`, `:Glgrep`, `:Gcd`, `:Glcd`, `:GBrowse`
   - Do **not** carry forward obsolete commands (`:Gstatus`, `:Gcommit`, `:Gblame`, `:Gpush`, `:Gpull`, `:Gfetch`, `:Glog`, `:Gdiff`, `:Gvdiff`, `:Gsdiff`, `:Gmerge`, `:Grebase`, `:Grevert`).

---

## Phased Execution Plan

Each phase gets its own local `PLAN.md`, thorough tests, and a clean commit.

### Phase 1: Special Buffer Abstraction & Keymap Overlay (+ Oil & UndoTree Migration)
- [x] Introduce a `SpecialBuffer` trait/descriptor and unified contextual keymap overlay resolution (buffer-local defaults -> user config overrides -> global keymaps) in `vee-core` / `vee-editor`.
- [x] Support both Normal and Visual mode overlays and multi-key prefix sequences (`cc`, `ca`, `dv`, `ri`, `g?`, `[c`, `]c`, etc.) without hardcoded `FugitivePrefix` / `handle_fugitive_*` hacks in `editor.rs`.
- [x] Migrate `Oil` and `UndoTree` buffers to the new special-buffer abstraction and remove legacy special-case dispatch in `editor.rs`.
- [x] Add unit & headless editor tests pinning keymap overlay precedence, fallback to default motions, and Oil/UndoTree behavior.

### Phase 2: Async Git Runner, Output Split & `GIT_EDITOR` IPC Shim
- [ ] Implement the localhost TCP/IPC editor-shim listener in `Editor` and `--editor-shim <addr>` CLI entrypoint in `src/main.rs`.
- [ ] Wire buffer close/save/`:cq` hooks so regular `BufferKind::File` buffers opened via the shim report exit `0` or `1` back to the waiting git process.
- [ ] Implement the async git command runner (`GIT_EDITOR`, `GIT_TERMINAL_PROMPT=0`) with live streaming into a bottom output split.
- [ ] Implement output split auto-close on exit `0` for mutating commands, keep-open (unfocused) on error or read-only output commands, and auto-refresh of open `GitStatus` buffers on completion.
- [ ] Remove `BufferKind::GitCommit` and replace commit/amend/rebase-i flows with real git invocations via the shim.
- [ ] Add integration tests using real temporary git repos for `:x`, `:wq`, `:q` (empty message abort), `:cq` (explicit abort), streaming output, and auto-close vs error retention.

### Phase 3: Core Fugitive Status Buffer (`:Git` / `:G`)
- [ ] Reimplement the `:Git` status buffer on top of `SpecialBuffer` and `vim-fugitive`'s section layout (Head, Merge/Rebase/Cherry-pick/Revert state, Untracked, Unstaged, Staged, Stashes, Unpushed, Unpulled).
- [ ] Wire contextual keymaps matching `ftplugin/fugitive.vim` with user-config overrides:
  - Staging/unstaging/discarding: `s`, `u`, `-`, `X` (normal & visual range / hunk-level)
  - Inline diffs & navigation: `=`, `>`, `<`, `[c`, `]c`, `[m`, `]m`, `[[`, `]]`, `gu`, `gU`, `gs`, `gp`, `gP`
  - Opening files/objects: `<CR>`, `o`, `gO`, `O`, `p` (preview)
  - Diffs: `dd`, `dv`, `ds`, `dh`, `dq`
  - Commits: `cc`, `ca`, `ce`, `cw`, `cva`, `cf`, `cF`, `cs`, `cS`, `crc`, `crn`
  - Rebasing: `ri`, `rf`, `rs`, `re`, `rw`, `rm`, `rd`, `rr`, `ra`, `r<Space>`
  - Remotes & stashes: `P` / `p` / `F` / `cz*` (matching `vim-fugitive` / user config), `g?` help, `gq` close, `R` reload
- [ ] Keep `:Git` / `:G` command-line completion (subcommands, aliases, flags, refs, paths) clean and modular.
- [ ] Add real-repo integration tests covering every status section and keymap workflow.

### Phase 4: Diffsplit, Blame, History & `fugitive://` Object Browsing
- [ ] Implement `fugitive://` object resolution (`:0:path`, `:2:path`, `:3:path`, `HEAD:path`, commit/tree/blob/tag objects) and `:Gedit`, `:Gsplit`, `:Gvsplit`, `:Gtabedit`, `:Gpedit`, `:Gdrop`, `:Gread`, `:Gwrite`, `:Gwq`.
- [ ] Implement `:Gdiffsplit`, `:Gvdiffsplit`, `:Ghdiffsplit` including 2-way diffs and 3-way merge conflict views with `dp`/`do` (`diffput`/`diffget`) and `:Gwrite` staging.
- [ ] Implement `:Git blame` special buffer with contextual mappings (`<CR>`, `o`, `gO`, `~`, `P`, `-`, `A`, `C`, `D`, `gq`, `g?`) and scrollbind sync with the target file buffer.
- [ ] Implement `:Gclog`, `:Gllog`, `:Ggrep`, `:Glgrep`, `:GMove`, `:GRename`, `:GDelete`, `:GRemove`, `:GUnlink`, `:Gcd`, `:Glcd`, `:GBrowse`.
- [ ] Remove obsolete `:G<command>` aliases and dead legacy code in `fugitive.rs`.

### Phase 5: Comprehensive Verification & Benchmarks
- [ ] Expand headless `Editor` + temp git repo integration test suite covering edge cases from `doc/fugitive.txt` & `autoload/fugitive.vim` (subdirectories, renames, merge conflicts, detached HEAD, amend, interactive rebase, blame re-blaming, object URLs, non-zero command errors).
- [ ] Run full `cargo test` and performance benchmarks against Helix to verify zero regressions.
