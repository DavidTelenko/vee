# Plan: Support JS/TS CSpell Configuration Files (`cspell.config.js`)

## Goal
Respect `cspell.config.js` and all official CSpell JS/TS configuration flavours (`.cspell.config.{js,cjs,mjs,ts,cts,mts}`, `cspell.config.{js,cjs,mjs,ts,cts,mts}`, `.config/{.,}cspell.config.{js,cjs,mjs,ts,cts,mts}`) in discovery, `"import"` chains, LSP checking, live hot-reload, and read-only code-action handling.

## Root Causes
1. `CSPELL_CONFIG_SEARCH_PLACES` omitted all `.js`/`.cjs`/`.mjs`/`.ts`/`.cts`/`.mts` filenames even though `CSPELL_ROOT_MARKERS` included them, so `vee-spell` attached to workspaces with `cspell.config.js` and then loaded an empty config.
2. `from_raw_with_imports` explicitly skipped JS/TS files via `is_script_config_path`.
3. `CspellConfigFormat::from_path` defaulted unknown extensions to `Json`, which would fail to parse JS configs and would risk overwriting a JS config file if `add_word_to_project_config` were invoked on it.

## Design
1. **Discovery & Format (`crates/vee-spell/src/config.rs`)**:
   - Add all official JS/TS CSpell config locations to `CSPELL_CONFIG_SEARCH_PLACES` in sync with `CSPELL_ROOT_MARKERS`.
   - Add `CspellConfigFormat::Script` for `.js`, `.cjs`, `.mjs`, `.ts`, `.cts`, `.mts`.
   - Allow CSpell `"import"` chains in both directions (JSON/YAML/TOML importing JS/TS and JS/TS importing any config format) with existing cycle detection.
   - Support `GlobDef` object items (`{ glob, root? }`) alongside string entries in `ignorePaths` (`RawIgnorePathEntry`).
   - Add `watched_paths: Vec<PathBuf>` to `CspellProjectConfig` to watch local `require()`d helper modules and failed-to-load config files without suppressing spell-checking on arbitrary source files.
   - Add `CspellProjectConfig::find_config_path(root)` (fast existence check without executing JS) and `CspellProjectConfig::is_readonly_config()`.
2. **JS/TS Evaluation (`crates/vee-spell/src/config.rs`)**:
   - Execute a small inline ESM loader via `node` (with `bun` / `deno` fallback if `node` is unavailable, plus `--experimental-strip-types` / `bun` / `tsx` / `deno` fallback for `.ts`/`.cts`/`.mts` on older Node).
   - Pass config path and a unique framing marker via environment variables (`VEE_CSPELL_CONFIG_PATH`, `VEE_CSPELL_MARKER`) to avoid argv/quoting/Windows path issues.
   - Redirect `process.stdout.write` to `process.stderr.write` during evaluation and write the framed JSON payload synchronously via `fs.writeSync(1, ...)` so user `console.log()` calls never corrupt output and large configs never truncate.
   - Support CommonJS (`module.exports`, `exports.*`, `require(...)`), ESM (`export default`, named exports, `"type": "module"`), transpiled `{ default: ... }`, Promise/async exports, and factory functions (`() => ({ ... })`).
   - Serialize JS `RegExp` values to `"/pattern/flags"` strings (consumed directly by `compile_js_or_rust_regex`), `Set` to arrays, and `URL` to strings; collect local non-`node_modules` `require.cache` dependencies into `watched_paths`.
   - Enforce a 5-second subprocess timeout with scoped stdout/stderr drain threads to prevent pipe deadlocks or hanging configs.
3. **Read-Only Safety & Hot-Reload (`crates/vee-spell/src/engine.rs`, `crates/vee-spell/src/lsp.rs`, `crates/vee-editor/src/features/popups.rs`)**:
   - Refuse to overwrite `CspellConfigFormat::Script` in `add_word_to_project_config` (returning a descriptive error).
   - Expose `SpellEngine::project_config_is_readonly()` and omit the `"Add <word> to project cspell.config.js"` code action in both `vee-spell` LSP and `vee-editor` local `z=` while preserving `"Add to dictionary <name>"` (for `addWords: true` dictionaries defined in `cspell.config.js`) and `"Add to user dictionary"`.
   - Track `watched_paths` in `snapshot_watched_mtimes`, avoid double discovery / repeated failed JS spawns in `reload_if_stale`, and call `reload_if_stale()` on `vee-editor`'s `local_spell_engine`.

## Verification
- Unit & LSP integration tests in `crates/vee-spell/tests/spell_tests.rs` covering CJS/ESM/TS flavours, `RegExp`/`Set`/`console.log`, `require()` local deps + hot-reload, bidirectional `import`, `GlobDef` `ignorePaths`, read-only code actions + `addWords: true` dicts, self-check exclusion, and syntax-error recovery.
- Editor E2E test in `crates/vee-editor/src/editor/tests/spell_and_syntax.rs` verifying `z=` with `cspell.config.js` and `addWords: true` dictionary.
- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`
- `cargo test --workspace --all-features --locked`
- `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features --locked`
- `cargo install --path .`
- `./scripts/bench-vs-helix.sh`
