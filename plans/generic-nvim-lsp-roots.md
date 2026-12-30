# Plan: Generic `nvim-lspconfig` Root Resolution (All 428 Servers)

## Goal
Decouple `crates/vee-editor/src/config/lsp_roots.rs` from personal Neovim config specifics (hardcoded 20-language alias table and server-specific `RootStrategy` variants) so that root resolution works generically across all 428 `nvim-lspconfig` servers using composable, data-driven primitives and a reproducible sync script.

## Design

### 1. Server-Agnostic Declarative Primitives (`crates/vee-editor/src/config/lsp_roots.rs`)
- Replace `RootStrategy` and bespoke per-server resolver functions with orthogonal, server-agnostic primitives:
  - `FileContentCheck`: `ContainsAny`, `ContainsAll`, `TomlSection`, `FirstCodeLinePrefix`.
  - `StaticMarker`: `S`, `G`, `FileContent`, `AnyOf`, `Outermost`, `PathSegment`.
  - `PathGate`: `ParentSuffix`, `ParentOrPathSuffix`, `FileSuffix`.
  - `RootExclusion`: `AnyAncestor`, `CloserThanRoot`, `RequireCloserThan`.
  - `InRootGate`: config presence verification within `start_dir..=resolved_root`.
  - `RootPostProcess`: `None`, `ExpandToMarker`, `PreferWorkspaceIfDescendant`.
  - `RootFallback`: `Workspace`, `FileDir`, `HomeDir`.
- Introduce zero-allocation `RootResolver::Builtin(&'static BuiltinLspRootSpec)` vs `RootResolver::Custom(Vec<RootMarkerEntry>)`.
- Support trailing-`/` directory-only markers (e.g. `.github/`), subpaths, and `*`/`?` globs in `marker_exists_in_dir`.
- Remove the hardcoded 20-language alias fallback from `lookup_builtin_lsp_root`. Match by:
  1. Explicit `server_name` (case-insensitive, then `-`/`_` normalized).
  2. Executable basename + `arg_hint` (for runtime launchers like `dart`, `dotnet`, `java`, `python`, `perl`, `swipl`, `r`, `racket`, `julia`, `node`).
  3. Executable basename (enriched from `nvim-lspconfig` + Mason's `registry.json`), using `lang` solely to disambiguate shared binaries via `filetypes`.

### 2. Vendored `nvim-lspconfig` & Build-Time Codegen (`vendor/nvim-lspconfig` + `crates/vee-editor/build.rs`)
- Vendor `https://github.com/neovim/nvim-lspconfig.git` as a git submodule at `vendor/nvim-lspconfig` (mirroring `vendor/tree-sitter`).
- Parse all vendored `vendor/nvim-lspconfig/lsp/*.lua` definitions at build time in a zero-dependency Rust `crates/vee-editor/build.rs` and include the generated `$OUT_DIR/nvim_lsp_registry.rs` directly in `crates/vee-editor/src/config/mod.rs`.
- Fix `util.root_pattern(a, b, c)` priority bug across 24 servers (`[S(a), S(b), S(c)]` sequential priority instead of equal-priority `G(...)`).
- Auto-detect standard Node-non-Deno `root_dir` handlers (including newly added upstream servers like `tsrs`) and express all remaining custom `root_dir` handlers declaratively with zero subprocess spawning.
- Fail the build loudly if `vendor/nvim-lspconfig/lsp` is missing, any `root_dir = function` server is unhandled, or any binary collides unexpectedly.

### 3. Config Integration (`crates/vee-editor/src/config/mod.rs`)
- Store `RootResolver` on `ResolvedLspServer` and pass `&spec.args` into `lookup_builtin_lsp_root`.

## Verification
- Run `python3 scripts/sync-lsp-roots.py` and verify all 428 servers pass completeness and collision audits.
- Unit tests covering all 428 registry invariants, wrapper binary + arg-hint lookup, filetype disambiguation, unknown-binary fallback, `util.root_pattern` precedence, and every declarative primitive.
- `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace --lib --bins --tests`, `./scripts/bench-vs-helix.sh`, and `cargo install --path .`.
