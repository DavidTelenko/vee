# Plan: Fix Slow `fff-search` Build Time (`315/317`)

## Root Cause
- `fff-search` monomorphizes dozens of `#[inline(always)]` `neo_frizbee` SIMD Smith-Waterman variants into a single ~24 MiB codegen unit (`cgu.00.rcgu.o`).
- In `release` (`opt-level = 3`, and even `opt-level = 1`/`"s"`/`"z"`), single-threaded LLVM optimization on that CGU stalls builds for >120s at the end of the build graph (`315/317`).
- In `dev`, default full debuginfo (`debug = 2`) makes `fff-search` take ~23s and emit ~656 MiB of build artifacts.

## Changes
1. **`Cargo.toml`**:
   - Add `[profile.dev.package.fff-search]` with `debug = 0` (cuts dev compile from ~23s to ~14s and slashes artifact size).
   - Add `[profile.release.package.fff-search]` with `opt-level = 0` (cuts release compile from >120s to ~12s while keeping `fff-grep`, `regex`, `memchr`, `ignore`, `git2`, `blake3`, `rayon`, and all workspace crates at `opt-level = 3`).
2. **Verify**:
   - Measure `cargo build --release --timings` and `cargo test --release -p vee-finder`.
   - Confirm `FffEngine::find_files` and `FffEngine::live_grep` remain fast.
3. **Update `TODO.md`** and commit.
