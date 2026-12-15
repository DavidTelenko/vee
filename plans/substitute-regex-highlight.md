# Plan: Live Highlight for Regex Find & Replace (`:%s/foo/bar`)

1. **Regex substitute helper in `crates/vee-core/src/motion.rs`**:
   - Add `pub fn substitute_regex(text: &str, pattern: &str, replacement: &str, opts: SearchOptions) -> Result<(String, usize), String>` reusing `preprocess_search_pattern` and `regex::RegexBuilder` (multi-line mode, `ignore_case`/`smart_case`, `\c`/`\C` overrides).
   - Support capture group backreferences (`$1`..`$9`, `${name}`, and Vim-style `\1`..`\9`).
2. **Substitute parser & live highlight in `crates/vee-editor/src/editor.rs`**:
   - Add `SubstituteSpec` and `parse_substitute_cmd(input: &str) -> Option<SubstituteSpec>` supporting `%s<delim>pat[<delim>rep[<delim>flags]]` and `s<delim>pat[<delim>rep[<delim>flags]]` (with arbitrary non-alphanumeric delimiters like `/`, `#`, `|` and escaped delimiters `\/`).
   - Add `Editor::update_substitute_preview(&mut self)` which parses `self.cmd_input` and populates `self.incsearch_matches` with all matched char ranges (whole buffer for `%s`, current line for `s`), respecting `i`/`I` flags and `search_options()`.
   - Call `update_substitute_preview()` from:
     - `notify_cmd_input_changed(CmdKind::Ex)`
     - Ex command history navigation (`<Up>`/`<Down>`/`<A-k>`/`<A-j>`)
     - `<leader>rr` (`KeyAction::ReplaceWord` / `KeyAction::ReplaceSelection` and direct bindings that prefill `%s/.../`)
   - Clear `self.incsearch_matches` when confirming (`Enter`), cancelling (`Esc`/empty `Backspace`), or opening command window (`<C-f>`) from Ex mode.
   - Update `execute_ex_command` and `execute_substitute` to use `parse_substitute_cmd` + `motion::substitute_regex`.
3. **Tests**:
   - Unit tests in `crates/vee-core/src/motion.rs` for `substitute_regex` (regex patterns, case flags, capture groups, invalid regex error).
   - E2E tests in `crates/vee-editor/src/editor.rs` verifying live highlighting while typing `:%s/foo\d+/bar`, `:s/foo/bar` (current line only), `<leader>rr` immediate highlight, clearing on `<Esc>`/`<CR>`, and regex replacement execution.
4. **Update `TODO.md`** to check off the item and commit.
