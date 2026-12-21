# Ensure Git Pre-Commit Formatting Hook Is Used

## Goal
Ensure the repository's `.githooks/pre-commit` formatting hook is actively configured (`core.hooksPath = .githooks`), stays configured automatically across fresh clones/builds, and run it across the repository so all tracked `.rs` and `.toml` files are formatted.

## Tasks
- [x] Activate `core.hooksPath = .githooks` via `scripts/format.sh --install-hook`.
- [x] Add root `build.rs` to automatically configure local `core.hooksPath = .githooks` when unset in a git checkout with `.githooks/pre-commit`, without overwriting explicit custom hook paths or failing outside git.
- [x] Run `scripts/format.sh --all` and verify `scripts/format.sh --check --all` passes cleanly.
- [x] Add integration test `tests/git_format_hook.rs` pinning hook installation, staged `.rs`/`.toml` auto-formatting, and partial-stage skip behavior, plus verify `build.rs` auto-activation and `cargo test --workspace` with warnings as errors.
- [x] Move the completed TODO item to `HISTORY.md`, run `cargo install --path .`, benchmark against Helix, and commit (exercising the live pre-commit hook).
