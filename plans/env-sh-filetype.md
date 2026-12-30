# Plan: Handle `.env` Files as Shell (`sh` / `bash`)

## Goal
Treat `.env` files (and standard `.env` variants) identically to `.sh` files so they receive the exact same canonical language ID (`"bash"`), Tree-sitter `bash` syntax highlighting, `#` comment toggling (`gcc`), indentation, finder preview/grep highlighting, and LSP `shellscript` language ID.

## Design
1. **Build-time language tables (`crates/vee-core/build.rs`)**:
   - `CURATED_FILENAMES`: add `(".env", "bash")` and `(".envrc", "bash")`.
   - `CURATED_EXTENSIONS`: add `("env", "bash")` and `("envrc", "bash")`.
   - `CURATED_ALIASES`: add `("dotenv", "bash")` and `("env", "bash")` so `:set ft=env`, `:set ft=dotenv`, and Markdown ```` ```dotenv ```` / ```` ```env ```` blocks normalize to `"bash"` just like `"sh"`.
2. **Filename prefix fallback (`crates/vee-core/src/language.rs`)**:
   - After exact filename, pattern/compound-extension, path-context, and single-extension lookups in `detect_language_from_path`, check `detect_from_filename_fallback(name)` for case-insensitive prefixes `.env.`, `.env-`, `.env_`, and `.envrc.` -> `Some("bash")`.
   - Running this fallback after `EXTENSION_TO_LANGUAGE` ensures `.env.local`, `.env.example`, `.env.development`, `.env.production.local`, `.env-example`, `.env_local`, `.ENV.local`, and `.envrc.local` map to `"bash"` while preserving explicit non-shell extensions such as `.env.json`, `.env.yaml`, `.env.toml`, `.env.d.ts`, `.env.zsh`, and `.env.fish`, and avoiding false positives like `.environment`.
3. **Tests**:
   - Unit tests in `crates/vee-core/src/language.rs` covering `.env`, `.ENV`, `.env.*`, `.env-*`, `.env_*`, `*.env`, `.envrc`, `.envrc.*`, `*.envrc`, alias normalization (`env`, `dotenv`), and non-collision cases (`.env.json`, `.env.yaml`, `.env.toml`, `.env.d.ts`, `.environment`).
   - Syntax highlighting test in `crates/vee-syntax/src/lib.rs` verifying `.env` and `.sh` produce identical Tree-sitter highlight spans.
   - E2E test in `crates/vee-editor/src/editor/tests/spell_and_syntax.rs` verifying opening `.env` / `.env.local` / `prod.env` matches `.sh` language, `lsp_language_id`, `#` commenting (`gcc`), and `:set ft=env` / `:set ft=dotenv`.

## Verification
- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`
- `cargo test --workspace --all-features --locked`
- `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features --locked`
- `cargo install --path .`
- `./scripts/bench-vs-helix.sh`
