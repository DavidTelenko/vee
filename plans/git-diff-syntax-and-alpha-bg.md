# Plan: GitHub-Style Git Diff Rendering (Syntax Highlighting + Alpha Backgrounds)

## Goal
Render git diffs with full target-language Tree-sitter syntax highlighting, `+` / `-` sign identification, full-width "alpha"-tinted addition/deletion/hunk backgrounds, and intraline word-diff emphasis — matching GitHub's dark diff style across all git diff views (`:git diff`, `:git status` inline hunks, `:git show` / commit objects, `:git log -p`, `COMMIT_EDITMSG -v`, floating Git Hunk Preview popup, and `.diff`/`.patch` files).

## Design
1. **Core diff metadata (`crates/vee-core`)**:
   - Add `DiffLineKind` (`Added`, `Deleted`, `HunkHeader`) and `DiffEmphasisSpan` (`start_byte`, `end_byte`, `kind`) and export them from `vee-core`.
   - Add `diff_lines: HashMap<usize, DiffLineKind>` and `diff_emphasis: Vec<DiffEmphasisSpan>` to `Buffer`, initialized empty and cleared in `set_virtual_content`.
   - Zero overhead for non-diff buffers (`diff_lines.is_empty()` fast path).

2. **Syntax-injected & intraline diff highlighter (`crates/vee-git/src/highlight.rs`)**:
   - Introduce `DiffHighlightResult { spans, diff_lines, diff_emphasis }` and shared `DiffHunkCollector` helper to avoid duplication across diff formats.
   - Extract file paths from `diff --git`, `diff --cc` / `diff --combined`, `+++`, `---` (ignoring `/dev/null`, stripping `a/`/`b/`/`i/`/`w/`/`c/`/`o/` prefixes and git quotes), and fugitive status file rows (`M path`, `R old -> new`, `? path`), mapping to canonical language IDs via `vee_core::detect_language_from_path`.
   - For each hunk, reconstruct syntactically valid old-side (`Context` + `Deleted`) and new-side (`Context` + `Added`) source blocks, invoke the caller-supplied Tree-sitter `highlight_lang(lang, src)` callback, and project resulting spans back onto the exact diff buffer byte ranges while keeping `"diff.plus"` / `"diff.minus"` on the leading `+` / `-` prefix bytes.
   - Compute GitHub-style intraline word-diff emphasis (`similar::TextDiff::from_words`, similarity threshold >= 0.25) on paired deleted/added line runs, with size guards for giant/minified lines.
   - Expose `highlight_git_diff_with_syntax`, `highlight_fugitive_status_with_syntax`, `highlight_git_commit_with_syntax`, and `highlight_git_log_with_syntax` while preserving existing convenience functions.

3. **Theme alpha-blended diff backgrounds & viewport/popup rendering (`crates/vee-ui`)**:
   - Add `diff_add_bg`, `diff_add_emphasis_bg`, `diff_delete_bg`, `diff_delete_emphasis_bg`, and `diff_hunk_bg` to `Theme`, configurable via `"ui.diff.add"`, `"ui.diff.add.emphasis"`, `"ui.diff.delete"`, `"ui.diff.delete.emphasis"`, and `"ui.diff.hunk"` with automatic alpha-blending fallback over `normal.bg` for arbitrary themes.
   - Tune GitHub-style dark alpha tints in `crates/vee-ui/themes/gruvbox.toml`, `crates/vee-ui/themes/default.toml`, and local `~/.config/vee/themes/` copies (`gruvbox-transparent` inherits distinct diff tints automatically).
   - Update `render_buffer_in_rect` and `render_cursor_popup` to paint full-width diff row backgrounds (including wrapped continuation rows and trailing empty space), overlay intraline emphasis backgrounds while preserving Tree-sitter syntax foregrounds, and keep visual selection / search highlights / cursors strictly higher priority.

4. **Editor integration (`crates/vee-editor`)**:
   - Add `apply_diff_highlights` and `SyntaxRegistry`-backed helpers (`highlight_git_diff_syntax`, `highlight_fugitive_status_syntax`, `highlight_git_commit_syntax`, `highlight_git_log_syntax`).
   - Wire all git diff entry points: `open_git_status`, `try_refresh_fugitive_status_buffer`, `rerender_fugitive_status_buffer`, `open_git_diff_buffer`, `open_git_object_buffer`, `open_fugitive_object_with_split`, `open_git_log_buffer`, `reload_fugitive_buffer`, `refresh_git_buffer_highlights` (`COMMIT_EDITMSG`, `.diff`/`.patch`, `:set ft=diff`), and `git_preview_current_hunk` (passing the active buffer's language).

5. **Tests & Benchmarks**:
   - Unit tests in `vee-git` for multi-file diffs, language detection (new/deleted/renamed/quoted/combined), old/new syntax projection, intraline emphasis, and non-overlapping sorted span invariants.
   - Unit tests in `vee-ui` verifying full-width alpha backgrounds, syntax fg preservation on diff bg, intraline emphasis bg, visual selection precedence, wrapped diff rows, transparent theme inheritance, and `render_cursor_popup` diff rendering.
   - E2E tests in `vee-editor` verifying `:git diff`, `:git status` inline `=`, `:git show`, `:git log -p`, `.diff` files, and `git_preview_current_hunk` produce syntax spans + `diff_lines` + `diff_emphasis` + rendered RGB backgrounds.
   - Criterion benchmark in `crates/vee-ui/benches/ui_bench.rs` for GitHub-style diff rendering + `./scripts/bench-vs-helix.sh`.

## Verification
- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`
- `cargo test --workspace --all-features --locked`
- `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features --locked`
- `cargo bench -p vee-ui --bench ui_bench`
- `cargo install --path .`
- `./scripts/bench-vs-helix.sh`
