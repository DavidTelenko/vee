# Plan: Rename `languages` to `ensure_installed` & Clean Config Comments

## Goal
1. Rename the `languages` config key in `[treesitter]` and `[spell]` to `ensure_installed` (keeping `#[serde(alias = "languages")]` for backwards compatibility with any existing user configs), and align the corresponding Rust fields (`TreeSitterConfig.ensure_installed`, `SpellConfig.ensure_installed`, `SyntaxConfig.ensure_installed`, `SpellOptions.ensure_installed`).
2. Update `examples/config/` and the local `~/.config/vee/` (`/home/david/.configs/configs/vee/`) configs to use `ensure_installed` and remove obvious/redundant comments while keeping genuinely non-obvious hints (e.g., enum value lists, template variables, multi-server syntax).
3. Pin both `ensure_installed` and backwards-compatible `languages` alias parsing in unit tests.

## Changes
1. **`crates/vee-syntax/src/lib.rs` & `crates/vee-syntax/src/manager.rs`**:
   - Rename `SyntaxConfig.languages` -> `SyntaxConfig.ensure_installed` and update tests/docs.
2. **`crates/vee-spell/src/engine.rs`, `crates/vee-spell/src/lib.rs`, `crates/vee-spell/tests/spell_tests.rs`**:
   - Rename `SpellOptions.languages` -> `SpellOptions.ensure_installed` and update CLI/tests.
3. **`crates/vee-editor/src/config.rs` & `crates/vee-editor/src/editor.rs`**:
   - Rename `TreeSitterConfig.languages` -> `TreeSitterConfig.ensure_installed` with `#[serde(alias = "languages")]`.
   - Rename `SpellConfig.languages` -> `SpellConfig.ensure_installed` with `#[serde(alias = "languages")]`.
   - Update all usages, doc comments, and unit tests, plus add a test verifying `ensure_installed` (and `languages` alias) parsing for both `[treesitter]` and `[spell]`.
4. **`examples/config/`**:
   - Switch `languages = []` to `ensure_installed = []` in `config/treesitter.toml` and `config/spell.toml`.
   - Strip obvious/redundant comments across `config.toml` and `config/*.toml`, retaining only concise non-obvious reference comments (valid enum values, keymap syntax, multi-server syntax, commented optional keys).
5. **`/home/david/.configs/configs/vee/`**:
   - Switch `languages = [...]` to `ensure_installed = [...]` in `config/treesitter.toml` and `config/spell.toml`.
   - Strip obvious/redundant comments and Neovim migration notes across `config.toml` and `config/*.toml`.
6. **History**:
   - Record completion in `HISTORY.md`.

## Verification
- `cargo test --workspace`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `scripts/bench-vs-helix.sh`
- `cargo install --path .`
