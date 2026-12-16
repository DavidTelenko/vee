# Fast Local Dev Install (`fast-dev` profile)

## Problem
Iterating locally via `cargo install --path .` uses `[profile.release]`, which takes significantly longer on incremental edits than a dev-inherited profile.

## Plan
1. Add `[profile.fast-dev]` to `Cargo.toml` (`inherits = "dev"`, `opt-level = 1`) and preserve the `fff-search` LLVM bottleneck override (`[profile.fast-dev.package.fff-search]` with `opt-level = 0`, `debug = 0`).
2. Add `scripts/dev-install.sh` that runs `cargo install --locked --offline --path "$REPO_DIR" --profile fast-dev --force "$@"` so local changes can be installed into `~/.cargo/bin/vee` in a few seconds over any existing `--git` or `--path` install.
3. Verify `scripts/dev-install.sh` works cleanly and measure incremental rebuild time, then run `cargo install --path .` per `AGENTS.md`.
