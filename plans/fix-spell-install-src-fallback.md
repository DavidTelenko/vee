# Fix `:spell install` 404 on dictionaries built from `src/` (e.g. `filetypes`, `sql`)

## Root Cause
In `streetsidesoftware/cspell-dicts`, `.gz` artifacts are gitignored and generated during npm packaging. Dictionaries configured with `compress: true` and `keepUncompressed: true` (e.g. `en_US`, `software-terms`, `rust`) commit uncompressed `.trie`/`.txt` files, so the existing `.gz` -> uncompressed fallback succeeds.

However, dictionaries configured with `compress: true` without `keepUncompressed: true` (such as `filetypes` and `sql`) do not commit either `<file>.txt.gz` or `<file>.txt` to GitHub. Only their source word lists under `src/` (declared in `cspell-tools.config.yaml`) exist in the repository.

When `vee` auto-installs the starter bundle (`["en_US", "software-terms", "companies", "filetypes"]`) or installs `sql`, both `filetypes.txt.gz` and `filetypes.txt` return HTTP 404.

## Plan
1. Update `crates/vee-spell/src/manager.rs`:
   - Add a lightweight, zero-dependency parser for `cspell-tools.config.yaml` `targets` (supporting `name`, `targetDirectory`, `format`, and both plain string and `filename:` mapping entries in `sources`).
   - When downloading a `.txt.gz` or `.txt` dictionary file returns HTTP 404 (including after the `.gz` -> `.txt` fallback), lazily fetch `cspell-tools.config.yaml`, locate the matching plaintext target, download its `.txt` source files, and concatenate them into the uncompressed `.txt` destination path.
   - If `cspell-tools.config.yaml` is unavailable or has no matching target, fall back to `src/<uncompressed_rel>` (and `src/<file_name>` if nested) before failing.
   - Keep atomic all-or-nothing downloads (no partial directory created on failure).
2. Add unit tests in `crates/vee-spell/src/manager.rs` covering:
   - Single-source `cspell-tools.config.yaml` fallback (`filetypes` layout).
   - Multi-source `cspell-tools.config.yaml` concatenation (`sql` layout).
   - Mapping-style `sources: [{ filename: ... }]` with quoted keys/values.
   - Direct `src/` fallback when `cspell-tools.config.yaml` is 404.
3. Verify with `cargo test`, `cargo clippy --workspace --all-targets -- -D warnings`, a live smoke check against `filetypes` and `sql`, and `cargo install --path .`.
