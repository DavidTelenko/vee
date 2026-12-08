# Plan: Add `nvim-treesitter` Queries as a Git Submodule

1. Add `https://github.com/nvim-treesitter/nvim-treesitter.git` (branch `main`) as a git submodule at `runtime/nvim-treesitter`.
2. Update `crates/vee-syntax/src/lib.rs` to include `highlights.scm` directly from `runtime/nvim-treesitter/runtime/queries/<lang>/highlights.scm` (retaining custom `textobjects.scm` in `runtime/queries/`).
3. Remove the previously copied `highlights.scm`, `indents.scm`, and `locals.scm` files from `runtime/queries/` so the submodule is the single source of truth.
4. Run `cargo test --workspace` to verify all bundled Tree-sitter grammars compile against the submodule queries.
