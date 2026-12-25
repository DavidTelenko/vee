# Plan: Clean Repository Code, Eliminate Duplication, Dead Code, and Tech Debt

## Goal
Clean the workspace codebase so `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` pass 100% cleanly with zero warnings, zero dead code, zero skipped tests, and simplified idioms.

## Steps
1. **Eliminate duplication & dead code**:
   - Deduplicate `merge_toml_tables` between `crates/vee-editor/src/config.rs` and `crates/vee-editor/src/defaults.rs`.
   - Inspect and remove dead code behind `#[allow(dead_code)]` in `crates/vee-editor/src/editor/mod.rs`.
   - Remove stale `crates/vee-oil/PLAN.md` (already tracked in `plans/oil.md`).
2. **Fix pre-existing `quickfix` Windows drive path resolution bug on POSIX**:
   - Fix `quickfix.rs` so Windows drive paths (`C:\...`) are recognized as absolute even when running on Linux/macOS, making `quickfix::tests::import_handles_windows_drive_paths` pass so `cargo test --workspace` runs 100% green without skips.
3. **Resolve all Clippy warnings across all workspace crates (`-D warnings`)**:
   - Apply automatic safe idiomatic fixes (`cargo clippy --fix --workspace --all-targets --allow-dirty`).
   - Manually resolve remaining warnings (complex types, identical `if` branches, redundant code, clamp/slice/iterator idioms, too-many-arguments where cleanly refactorable).
4. **Verify**:
   - `cargo clippy --workspace --all-targets -- -D warnings`
   - `RUSTFLAGS="-D warnings" cargo test --workspace`
