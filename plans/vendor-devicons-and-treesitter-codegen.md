# Plan: Vendor `nvim-web-devicons` & `nvim-treesitter` with `build.rs` Codegen

## Goal
Eliminate all hard dependencies on local Neovim plugin checkouts (`~/.local/share/nvim/lazy/nvim-web-devicons`, `~/.local/share/nvim/lazy/nvim-treesitter`) and local `nvim` CLI invocations by vendoring both upstream repositories as git submodules under `vendor/` and generating the Rust lookup tables at build time via zero-dependency `build.rs` scripts.

## Design
1. **Git submodules (`.gitmodules`)**:
   - `vendor/nvim-web-devicons` -> `https://github.com/nvim-tree/nvim-web-devicons.git`
   - `vendor/nvim-treesitter` -> `https://github.com/nvim-treesitter/nvim-treesitter.git`
2. **Devicons codegen (`crates/vee-ui/build.rs`)**:
   - Parses `vendor/nvim-web-devicons/lua/nvim-web-devicons/{default/*.lua, filetypes.lua}` using pure stdlib Rust into `$OUT_DIR/icons_data.rs`.
   - Included via `include!(concat!(env!("OUT_DIR"), "/icons_data.rs"))` in `crates/vee-ui/src/icons.rs`.
   - Deletes static `crates/vee-ui/src/icons_data.rs` and `scripts/sync-devicons.py`.
3. **Tree-sitter languages codegen (`crates/vee-core/build.rs`)**:
   - Parses `vendor/nvim-treesitter/lua/nvim-treesitter/parsers.lua` and `vendor/nvim-treesitter/plugin/filetypes.lua` using pure stdlib Rust, overlays baseline Neovim filetype mappings and curated extensions/filenames/aliases (filtered dynamically against vendored parsers), and emits `$OUT_DIR/language_data.rs`.
   - Included via `include!(concat!(env!("OUT_DIR"), "/language_data.rs"))` in `crates/vee-core/src/language.rs`.
   - Deletes static `crates/vee-core/src/language_data.rs` and `scripts/sync-languages.py`.
4. **Tests & benchmarks**:
   - Replace `~/.local/share/nvim/lazy/nvim-treesitter/runtime/queries` lookups in `crates/vee-syntax/src/lib.rs` and `crates/vee-editor/benches/editor_bench.rs` with `vendor/nvim-treesitter/runtime/queries`.

## Verification
- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`
- `cargo test --workspace --lib --bins --tests --all-features --locked`
- `cargo test --workspace --doc --all-features --locked`
- `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features --locked`
- `cargo install --path .` and `./scripts/bench-vs-helix.sh`
