# Plan: Buffer Filetype Override (`:set ft=`, `:set filetype=`, `:setf`)

1. **Filetype normalization & setter (`crates/vee-editor/src/editor.rs`)**:
   - Add `normalize_filetype(raw: &str) -> String` mapping common shorthand aliases (`rs` -> `rust`, `py` -> `python`, `js` -> `javascript`, `ts` -> `typescript`, `sh`/`zsh` -> `bash`, `md` -> `markdown`, `yml` -> `yaml`, etc.) while preserving arbitrary language names.
   - Add `Editor::set_active_filetype(&mut self, raw: &str)`:
     - Clears previous `syntax_states`, `highlight_cache`, and `buf.highlights` for the active buffer.
     - Sets `buf.language = None` on empty value (`:set ft=`), or `Some(normalized)` otherwise.
     - Calls `init_syntax_for_buffer(id)` and `ensure_lsp_for_buffer(id)` so Tree-sitter highlighting and LSP attach immediately.
     - Updates `status_message` with `filetype=<lang>`.
2. **Wire Ex commands & autocomplete**:
   - Support `:set ft=<lang>`, `:set filetype=<lang>`, `:set ft?`, `:set filetype?`, `:setlocal`/`setl` for filetype, and `:setf`/`setfiletype <lang>` in `execute_ex_command`.
   - Register `ft=` / `filetype=` in `SET_OPTIONS`, `setlocal` / `setf` / `setfiletype` in `EX_COMMANDS`, and provide language autocomplete for `:set ft=<partial>` and `:setf <partial>` in `crates/vee-editor/src/fugitive.rs`.
3. **Tests (`crates/vee-editor/src/editor.rs`)**:
   - E2E test verifying:
     - Opening an extensionless file has `language == None`.
     - `:set ft=rust` (and alias `:set ft=rs`) sets `language == Some("rust")`, initializes Tree-sitter highlights (when parser is installed), and updates statusline/status message.
     - `:set ft?` reports `filetype=rust`.
     - `:set ft=` clears `language` and removes syntax highlights.
     - `:setf python` sets `language == Some("python")`.
4. **Update `TODO.md`** to check off the item and commit.
