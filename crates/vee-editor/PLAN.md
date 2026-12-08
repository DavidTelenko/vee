# Plan: Configurable Trailing Whitespace Trimming

1. In `crates/vee-editor/src/config.rs` and `runtime/config.toml`:
   - Add `pub trim_trailing_whitespace: bool` (default `false` in `EditorConfig`, `true` in `runtime/config.toml`, also supported under `[editor]`).
2. In `crates/vee-editor/src/editor.rs`:
   - Add `Editor::trim_trailing_whitespace_in_active_buffer(&mut self)` which removes trailing spaces and tabs from every line in a single undoable `Transaction`.
   - Run it automatically before writing in `save_active_buffer` when `self.config.trim_trailing_whitespace` is enabled.
   - Expose `:trim` Ex command and `:set trim` / `:set notrim` options.
3. Add an E2E test verifying trailing spaces/tabs are stripped on `:w` when enabled and preserved when disabled.
