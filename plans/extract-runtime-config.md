# Remove `runtime/` Artifacts and Use Explicit Example Config

## Problem
`vee` stored user runtime config and built-in themes under top-level `runtime/`, and `~/.config/vee` symlinked directly into the source repo.

## Plan
1. Move built-in themes (`gruvbox.toml`, `gruvbox-transparent.toml`, `default.toml`) into `crates/vee-ui/themes/` and update `include_str!` paths in `crates/vee-ui/src/theme.rs`.
2. Move reference configuration into `examples/config/` (`config.toml` + `config/*.toml`) and remove `runtime/` completely from the repository.
3. Update config parse tests in `crates/vee-editor` to reference `examples/config/config.toml`.
4. Verify tests pass, commit with coauthor, and run `cargo install --path .`.
