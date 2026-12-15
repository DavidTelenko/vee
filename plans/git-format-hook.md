# Git Pre-Commit Formatting Hook (Rust & TOML)

## Goal
Add a version-controlled, cross-platform git `pre-commit` hook that formats staged `.rs` (via `rustfmt --edition 2024`, matching `rust-analyzer` and `runtime/config/format.toml`) and `.toml` (via `taplo fmt`) files and re-stages them, plus format all existing tracked `.rs` and `.toml` files.

## Tasks
- [x] Create shared formatting script `scripts/format.sh` supporting `--all`, `--check`, explicit file paths, `--install-hook`, and PATH + Mason binary lookup (Linux & Windows).
- [x] Create `.githooks/pre-commit` to format fully-staged `.rs`/`.toml` files, re-stage them, and warn/skip partially staged files.
- [x] Configure `core.hooksPath = .githooks` and verify hook behavior in an isolated test repo (auto-format, partial-stage skip, missing tool failure + `--no-verify`, non-matching files).
- [x] Commit hook and script with executable permissions (`+x`).
- [x] Run `scripts/format.sh --all`, verify `scripts/format.sh --check --all` and `cargo test --workspace`, and commit formatted files.
