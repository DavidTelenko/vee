# Phase 5: Comprehensive Verification, Edge-Case Suite & Benchmarks

## Goal
Pin remaining `vim-fugitive` edge cases with real-repo integration tests, verify all workspace tests & release build pass cleanly, and benchmark startup / hot paths against Helix.

## Steps
1. **Expand `tests/fugitive_git_editor.rs`** with additional real-repo edge cases:
   - Interactive rebase (`:Git rebase -i HEAD~2`) opening `git-rebase-todo` as a regular file buffer with rebase highlights, editing `pick` -> `reword` or keeping `pick` and closing with `:x`, completing cleanly and auto-closing the output split.
   - Subdirectory file status/staging/commit (`src/nested/mod.rs`).
   - Detached HEAD status rendering + non-zero git command error output split closed with `q`.
2. **Run full verification**:
   - `cargo test --tests --manifest-path Cargo.toml` (all root integration tests)
   - `cargo test --workspace --lib` (all library unit & e2e tests across all 9 crates)
   - `cargo build --release`
   - Benchmark `target/release/vee.exe` vs `hx` (if installed) or report Criterion / startup timings.
3. **Commit Phase 5** and send `notify-send` summary.
