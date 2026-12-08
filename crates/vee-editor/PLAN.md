# Plan: Delay for `:` Command Completions

1. Add `cmdline_completion_delay_ms: u64` (default `200`, matching `which_key.delay_ms`) to `EditorConfig` and `EditorOverrides` in `crates/vee-editor/src/config.rs` so it can be configured under `[editor]` in `config.toml` (including `0` for instant popup).
2. Add `cmd_suggestions_ready_at: Option<Instant>` to `Editor` and a helper `Editor::cmdline_suggestions_visible(&self) -> bool` in `crates/vee-editor/src/editor.rs`.
3. Update `clear_cmdline_suggestions`, `update_cmdline_suggestions_inner`, `update_git_cmdline_suggestions`, `apply_cmdline_suggestion`, and `<C-y>` in `crates/vee-editor/src/fugitive.rs` and `crates/vee-editor/src/editor.rs`:
   - While the popup is hidden, typing/deleting in `:` mode debounces the popup by `cmdline_completion_delay_ms` so fast commands like `:wq<CR>` don't flash completions.
   - Once the popup is already visible, subsequent keystrokes update it live without flickering away.
   - Explicit triggers (`<Tab>`, `<S-Tab>`, `<C-n>`, `<C-p>`, `<C-y>`) reveal suggestions immediately.
   - Clearing/exiting cmdline resets `cmd_suggestions_ready_at = None`.
4. Gate `render_cmdline_suggestions` in `Editor::render` on `self.cmdline_suggestions_visible()`.
5. Add an E2E test verifying debounce delay, visibility after delay, live filtering once visible, and immediate reveal on `<Tab>` / `delay_ms = 0`.
6. Run workspace tests, clippy, and Helix benchmark, then commit with co-author.
