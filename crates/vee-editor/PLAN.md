# Plan: Fix Fugitive `X` File Discard Collision with `[keys.fugitive]`

1. Make `Editor::expand_fugitive_template` take `&self` in `crates/vee-editor/src/fugitive.rs` (it does not mutate `self`).
2. In `crates/vee-editor/src/editor.rs` (`lookup_custom_keymap`):
   - When a `[keys.fugitive]` binding matches an `ExCommand` or `CmdlinePrefill` containing template placeholders (`<...>` / `{...}`) whose placeholder does not resolve on the current line (e.g. `X = "prompt:Git reset <commit>^"` while the cursor is on a file or diff hunk line), return `LookupResult::NoMatch` so built-in fugitive handling runs (`fugitive_discard_at_line` discards the file/hunk).
3. Comment out `X = "prompt:Git reset <commit>^"` in `runtime/config/keymaps.toml` with a note that built-in `X` already handles both file/hunk discard and commit reset.
4. Add E2E test coverage in `crates/vee-editor/src/editor.rs` asserting that with `X = "prompt:Git reset <commit>^"` configured in `[keys.fugitive]`, `X` still discards modified files on file lines and pre-fills `:Git reset <hash>^` on commit lines.
5. Run workspace tests, mark task done in `TODO.md`, and commit with co-author.
