# Plan: Visual Hunk & Partial-Hunk Staging in Fugitive Diffs

## Goal
When perusing unstaged git diffs in Fugitive — both in expanded inline diffs inside `GitStatus` (`=`) and in standalone `GitDiff` buffers (`:Git diff`, `<leader>gd`, `dd`/`dv`/`ds`) — allow visually selecting lines or whole hunks (`v` / `V`) and staging them (`s` / `-`, plus `u` for unstaging staged diffs and `X` for discarding) without staging unselected lines or the entire file.

## Design

### 1. Shared Unified Diff Slicing (`crates/vee-git/src/ops.rs` & `crates/vee-git/src/status.rs`)
- Update `apply_patch(repo_root, patch, cached, reverse)` to pass `--recount` alongside `--unidiff-zero` so partial-hunk patches apply cleanly across git versions.
- Implement pure, well-tested unified diff patch extraction helpers in `crates/vee-git/src/ops.rs` (re-exported from `vee-git`):
  - `slice_hunk_patch(hunk_patch: &str, selected_body_lines: &BTreeSet<usize>, reverse: bool) -> Option<String>`
  - `extract_diff_patch_for_range(diff_text: &str, start_line: usize, end_line: usize, reverse: bool) -> Option<String>`
  - `extract_diff_hunk_at_line(diff_text: &str, line: usize) -> Option<String>`
- Exact `vim-fugitive` (`s:StageApply`) line transformation rules:
  - **Forward (`reverse = false`, staging)**: selected `+`/`-` stay; unselected `-` becomes context `' '`; unselected `+` is omitted; `' '` context stays; `\ No newline at end of file` follows whether its preceding line was kept.
  - **Reverse (`reverse = true`, unstaging/discarding)**: selected `+`/`-` stay; unselected `+` becomes context `' '`; unselected `-` is omitted; `' '` context stays.
  - Recomputes exact `@@ -old_start,old_count +new_start,new_count @@` headers and strips `new file mode` / rewrites `--- /dev/null` for intent-to-add files when needed.
  - Selecting only a `@@ ... @@` hunk header line (with no body lines) selects the full hunk; selecting only unchanged context lines returns `None` (no-op).
  - Multi-hunk selections in the same file are emitted as a single atomic unified diff patch so earlier hunks never drift later hunk line offsets.
- Add `line_index: usize` to `StatusLineInfo::DiffLine` in `crates/vee-git/src/status.rs` so inline diffs in `GitStatus` map exact buffer lines to 0-based hunk body line indices.

### 2. Fugitive Visual & Normal Diff Staging (`crates/vee-editor/src/special_buffer.rs`, `crates/vee-editor/src/fugitive.rs`, `crates/vee-editor/src/editor.rs`)
- **`FugitiveDiffSpecialBuffer` (`special_buffer.rs`)**:
  - Visual bindings: `s` (`VisualStage`), `u` (`VisualUnstage`), `-` (`VisualToggleStage`), `X` (`VisualDiscard`).
  - Normal bindings: `s` (`Stage`), `u` (`Unstage`), `-` (`ToggleStage`), `X` (`Discard`), `R` (`Refresh`), `[c` (`PrevHunk`), `]c` (`NextHunk`).
- **`GitStatus` visual actions (`fugitive.rs`)**:
  - Update `execute_fugitive_visual_action` so selecting lines inside inline diff hunks (without selecting the `StatusLineInfo::File` header line) builds sliced per-file patches for ONLY the selected hunks/lines instead of staging the entire file.
  - Selecting `StatusLineInfo::File` lines continues to stage/unstage/discard whole files.
- **`GitDiff` visual & normal actions (`fugitive.rs`)**:
  - Support `VisualStage`/`VisualUnstage`/`VisualToggleStage`/`VisualDiscard` and Normal `Stage`/`Unstage`/`ToggleStage`/`Discard` + `[c`/`]c` hunk navigation on `BufferKind::GitDiff`.
  - Detect staged vs unstaged `GitDiff` buffers (`--cached` / `--staged` in title), store repo-relative path for `:Git diff` on a nested file, and refresh the `GitDiff` buffer + open `GitStatus` buffers + open file buffers' git signs after staging/unstaging/discarding.
- **`KeyAction::GitStageHunk` (`editor.rs`)**:
  - Also route to fugitive visual/normal staging when active buffer is `GitDiff` or `GitStatus`.

## Verification
- Unit tests in `vee-git` for partial-hunk forward/reverse slicing, multi-hunk atomic patching, multi-file diff slicing, context-only selection returning `None`, and hunk-header-only selection.
- Integration tests in `tests/fugitive_status.rs` covering:
  - Visually selecting a subset of lines inside an expanded inline diff hunk in `GitStatus` and pressing `s` stages ONLY those lines while leaving other lines in the same hunk unstaged.
  - Visually selecting a hunk or partial hunk in a standalone `GitDiff` buffer (`:Git diff` / `dd`) and pressing `s` stages ONLY the selected lines/hunk and refreshes the diff buffer cleanly.
  - Visually selecting only context lines does not stage the file.
  - Normal-mode `s` in `GitDiff` stages the hunk under cursor; visual `u` unstages selected staged lines.
- Run `RUSTFLAGS="-D warnings" cargo test --workspace`, `cargo build --release`, `./scripts/bench-vs-helix.sh`, and `cargo install --path .`.
