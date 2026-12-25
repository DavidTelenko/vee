# Fix `:spell install` 404 on `.gz` dictionary files

## Root Cause
In `streetsidesoftware/cspell-dicts`, `cspell-ext.json` files reference the gzipped filenames published to npm (e.g., `./en_US.trie.gz`, `./de_DE.trie.gz`, `./dict/rust.txt.gz`, `./dict/softwareTerms.txt.gz`), while the GitHub repository stores the uncompressed files (`en_US.trie`, `de_DE.trie`, `dict/rust.txt`, `dict/softwareTerms.txt`) and only compresses them during npm packaging.

When `:spell install en_US` fetches `en_US.trie.gz` from `raw.githubusercontent.com`, GitHub returns HTTP 404.

Additionally:
- `parse_installed_dir()` only checked the exact path listed in `cspell-ext.json`, which would miss uncompressed files alongside mixed `.txt`/`.txt.gz` definitions.
- `install_dictionary()` wrote `cspell-ext.json` to disk before downloading dictionary files, leaving partial directories on failure.
- `builtin_fallback_catalog()` contained mismatched names (`en-gb` instead of `en_GB`, `bash` which only imports `shell`, and nonexistent `misc`).

## Plan
1. Update `crates/vee-spell/src/manager.rs`:
   - Distinguish HTTP 404 (`ureq::Error::StatusCode(404)`) in the HTTP fetcher.
   - When a `cspell-ext.json` dictionary path ends with `.gz` and returns 404, automatically fall back to fetching and saving the uncompressed path (stripping `.gz`).
   - Download all dictionary files before creating the target directory / writing `cspell-ext.json` so failed installs do not leave broken partial directories.
   - Update `parse_installed_dir()` to resolve both `<path>` and `<path without .gz>` (or `<path>.gz`) so uncompressed downloads are always discovered alongside `cspell-ext.json`.
   - Fix `builtin_fallback_catalog()` entries (`en_GB`, `shell`, remove `misc`).
2. Add deterministic unit tests in `crates/vee-spell/tests/spell_tests.rs` covering `.trie.gz` -> `.trie` fallback, mixed `.txt.gz`/`.txt` discovery, and non-404 error handling without partial writes.
3. Run `cargo test`, `cargo clippy --workspace --all-targets -- -D warnings`, a real `install_dictionary("en_US", ...)` smoke check, and `cargo install --path .`.
