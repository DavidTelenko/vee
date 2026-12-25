# Plan: Persistent File Logging for `vee-spell`

## Goal
Log `vee-spell` dictionary manager, dictionary loader, and LSP server events/errors to a persistent log file in the OS data/share directory so users can inspect full error messages:
- Linux: `$XDG_DATA_HOME/vee/spell/spell.log` (default `~/.local/share/vee/spell/spell.log`)
- Windows: `%LOCALAPPDATA%\vee\spell\spell.log`

## Changes
1. **`crates/vee-spell/src/log.rs`**:
   - `default_log_path()` using `vee_data_dir().join("spell").join("spell.log")`.
   - `append_log_to(path, level, message)` with UTC ISO-8601 timestamp, automatic directory creation, and 2 MiB rotation (`spell.log.old`).
   - Convenience helpers `log_info`, `log_warn`, `log_error`.
2. **Instrumentation**:
   - `vee-spell`: `lib.rs` (CLI startup & fatal errors), `manager.rs` (catalog fetch, install/uninstall & HTTP/parse errors), `engine.rs` (dictionary load errors, cspell.json parse errors), `lsp.rs` (initialize summary, executeCommand errors).
   - `vee-editor`: `editor.rs` (`vee-spell` LSP `SpawnFailed`, `:spell` catalog/install/uninstall failures).
3. **Tests**:
   - Unit test in `crates/vee-spell/tests/spell_tests.rs` verifying log file creation, timestamped formatting, and rotation.
