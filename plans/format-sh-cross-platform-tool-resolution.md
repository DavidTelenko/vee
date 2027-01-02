# Plan: Cross-Platform Tool Resolution in `scripts/format.sh`

## Goal
Allow `scripts/format.sh` (and `.githooks/pre-commit`) to resolve Windows `.cmd` / `.bat` / `.exe` shims on `PATH` (such as Mason's `taplo.cmd` or npm/pnpm/scoop shims) under Git for Windows / MSYS2 / Cygwin / BusyBox-w32 `sh`, while preserving strict POSIX `sh` compatibility and unchanged behavior on Linux and macOS.

## Root Cause
`resolve_tool()` in `scripts/format.sh` relied solely on `command -v "$tool"`. On Windows under MSYS2/Git Bash `sh`, `command -v` does not consult `PATHEXT` and does not match `.cmd`/`.bat` shims (and under `usr/bin/sh.exe`, even `command -v "${tool}.cmd"` fails because `.cmd` files lack POSIX execute bits).

## Steps
1. Update `scripts/format.sh`:
   - Add a POSIX `is_windows()` helper checking `${OS:-}` and `uname -s`.
   - Keep `command -v "$tool"` as the primary fast path on all platforms.
   - On Windows only, fall back to scanning `PATH` (auto-detecting `;` vs `:` separator, handling spaces and root `/` cleanly) for `.exe`, `.cmd`, and `.bat` shims in `PATH` order.
2. Pin behavior in `tests/git_format_hook.rs`:
   - Update `has_tool_on_path` so Windows `.cmd` shims are detected when checking whether `taplo` is available.
   - Add isolated tests pinning `.cmd` shim resolution (including spaced `PATH` directories, `--check` exit-code propagation, and `git commit` pre-commit formatting) on Windows, and pinning that Unix resolves standard executables while ignoring `.cmd` files.
3. Verify with `sh scripts/format.sh`, `cargo test --test git_format_hook`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo install --path .`.
4. Update `HISTORY.md`, commit only the task's files (leaving unrelated staged changes intact), and send notification.
