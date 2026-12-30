# Plan: Remove Hardcoded Personal & Neovim/Mason References

## Goals
- Ensure no source files, tests, benchmarks, rustdoc comments, or helper scripts contain hardcoded personal paths (`/home/david`, `C:\Users\david`, `~/.configs/configs/nvim`) or probe the compiling user's Neovim/Mason directories (`~/.local/share/nvim/site/parser`, `~/.local/share/nvim/mason`, `%LOCALAPPDATA%/nvim-data/mason`).
- Keep bundled `defaults/` static configs intact.

## Steps
1. Remove `~/.local/share/nvim/site/parser` probes from `vee-syntax` tests/benches and `vee-editor` tests/benches; switch `vee-spell` integration tests from `~/.local/share/nvim/mason/...` to `vee_spell::default_dict_install_dir()` plus deterministic JSONC coverage.
2. Replace `/home/david/.configs/configs/vee/config.toml` test with a temp-file test, replace `/home/david` and `C:\Users\david` string fixtures with generic `dev` fixtures, and scrub `~/.configs/configs/nvim/...` and personal references from doc comments.
3. Remove Neovim Mason fallback lookups from `scripts/format.sh` so it resolves `rustfmt` and `taplo` strictly from `PATH`.
4. Add a workspace guard unit test (`workspace_sources_have_no_hardcoded_user_or_neovim_paths`) pinning the invariant.
5. Verify with `cargo clippy -- -D warnings`, `cargo test`, `cargo doc -D warnings`, `scripts/format.sh --check --all`, `cargo install --path .`, and `./scripts/bench-vs-helix.sh`.
