# Plan: Configurable Highlight on Yank

1. In `crates/vee-ui/src/viewport.rs`:
   - Add `pub highlight_ranges: Vec<(usize, usize)>` (exclusive char ranges) to `ViewportOptions` (default empty).
   - In `render_buffer`, highlight cells falling within `opts.highlight_ranges` using `theme.statusline_mode_visual` (Neovim `IncSearch`-style highlight).
2. In `crates/vee-editor/src/config.rs` and `runtime/config.toml`:
   - Add `highlight_yank: bool` (default `true`) and `highlight_yank_timeout_ms: u64` (default `200`) to `[editor]`.
3. In `crates/vee-editor/src/editor.rs`:
   - Track `yank_highlight: Option<(BufferId, Vec<(usize, usize)>, Instant)>` on `Editor`.
   - Populate `yank_highlight` on charwise, linewise, and visual yanks when `config.highlight_yank` is enabled.
   - Pass active (non-expired) ranges into `ViewportOptions::highlight_ranges` during `Editor::render` and clear once expired.
4. Add an E2E test verifying highlight-on-yank triggers and renders when enabled and is suppressed when disabled.
