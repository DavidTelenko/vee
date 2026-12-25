# Plan: Remove Backwards-Compatibility Legacy Aliases & Shims

## Goal
Strip alpha-era backwards-compatibility config aliases and unused forwarding shims so every config key and API has a single canonical name.

## Changes
1. **`crates/vee-editor/src/config.rs`**:
   - Remove `#[serde(alias = "languages")]` from `TreeSitterConfig.ensure_installed`, `SpellConfig.ensure_installed`, and `LspServerConfig.filetypes`.
   - Remove `"nvim_lsp"` alias mention from `CmpSourceConfig.name` doc comment.
   - Update unit test to verify `ensure_installed` parses cleanly and legacy `languages` is no longer accepted.
2. **`crates/vee-editor/src/keymap.rs`**:
   - Remove `#[serde(alias = "select")]` from `KeysConfig.visual`.
3. **`crates/vee-editor/src/cmp.rs` & `crates/vee-editor/src/editor.rs`**:
   - Remove `"nvim_lsp"` alias in favor of `"lsp"`.
   - Remove unused `Editor::ensure_starter_spell_dictionaries` forwarding shim.
4. **`HISTORY.md`**:
   - Record removal of legacy aliases and shims.

## Verification
- `cargo test --workspace`
- `RUSTFLAGS="-D warnings" cargo check --workspace --all-targets`
- `cargo install --path .`
- `scripts/bench-vs-helix.sh`
