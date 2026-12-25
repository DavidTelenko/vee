# Plan: Unify `vee-editor` Crate Structure

## Problem
`crates/vee-editor/src/` currently mixes standalone top-level files (`fugitive.rs`, `which_key.rs`, `quickfix.rs`, `grapple.rs`, `git_runner.rs`, `config.rs`, `keymap.rs`, `window.rs`, `clipboard.rs`, `special_buffer.rs`, `autopairs.rs`, `cmp.rs`) with `src/editor/` submodules (`editor/quickfix.rs`, `editor/hop_grapple.rs`, `editor/git.rs`, etc.), leading to duplicate filenames (`quickfix.rs`) and inconsistent placement of `impl Editor` methods.

## Target Layout (`crates/vee-editor/src/`)
Only `lib.rs` and three domain directories at the crate root:
- `config/` — `mod.rs` (settings & loaders), `defaults.rs` (bundled TOML defaults), `keymap.rs`, `keyboard.rs`.
- `editor/` — Core `Editor` struct, modal editing loop, and foundational primitives:
  - `mod.rs`, `buffers.rs`, `window.rs`, `clipboard.rs`, `special_buffer.rs`, `input.rs`, `normal.rs`, `visual.rs`, `insert.rs`, `navigation.rs`, `operators.rs`, `surround.rs`, `multicursor.rs`, `command.rs`, `prompt.rs`, `render.rs`, `tests/`.
- `features/` — Self-contained editor features (each owning both its data model and its `impl Editor` methods, zero duplicate filenames):
  - `mod.rs`, `autopairs.rs`, `cmp.rs`, `finder.rs`, `git/` (`mod.rs`, `runner.rs`, `fugitive.rs`), `grapple.rs`, `hop.rs`, `lsp.rs`, `oil.rs`, `popups.rs`, `quickfix.rs`, `syntax_spell.rs`, `undotree.rs`, `which_key.rs`.

## Verification
- `cargo clippy --workspace --all-targets -- -D warnings`
- `RUSTFLAGS="-D warnings" cargo test --workspace`
- `cargo install --path .`
