# Plan: Preserve Visual Selection Highlighting with `'<,'>` in Command Mode

## Goal
Keep visual selection highlighting visible on the buffer while in Ex command mode (`:`) whenever the command line references visual marks (`'<,'>`, `'<+1,'>-1`, `'<`, etc.), instead of stripping the highlight as soon as `:` is pressed.

## Changes

### 1. `vee-ui` (`crates/vee-ui/src/viewport.rs`)
- Add `pub visual_selections: Option<Vec<(usize, usize)>>` to `ViewportOptions` (default `None`).
- In `render_buffer_in_rect`, when `is_focused && (opts.is_visual || opts.is_visual_line)`, use `opts.visual_selections` when provided and fall back to `buf.cursors.cursors().iter().map(|c| c.range()).collect()`.

### 2. `vee-editor` (`editor/mod.rs`, `editor/buffers.rs`, `editor/visual.rs`, `editor/input.rs`, `editor/command.rs`, `editor/render.rs`)
- Replace `last_visual_line_range: HashMap<BufferId, (usize, usize)>` with `last_visual_selection: HashMap<BufferId, LastVisualSelection>`, storing:
  - `kind: VisualKind`
  - `line_range: (usize, usize)` (inclusive 0-based lines for `resolve_ex_range`)
  - `char_ranges: Vec<(usize, usize)>` (inclusive char ranges from `Cursor::range()`)
  - `buf_version: u64` (buffer version when marks were recorded)
- Record `LastVisualSelection` in `record_visual_marks()` (called on `:`, `q:`, `<Esc>` from visual mode, and toggling visual mode off).
- Add `ExRangeSpec::uses_visual_marks` and `ExRangeSpec::is_exact_visual_span` plus `Editor::ex_cmdline_visual_highlight(&self) -> Option<(bool, Vec<(usize, usize)>)>`:
  - Active only in `Mode::Command(CmdKind::Ex)` when `split_ex_range(&self.cmd_input)` parses a visual-mark range and `after_range` does not start with `,` or `;` (so half-deleted `'<,'` does not mis-highlight).
  - For unmodified `'<,'>` on the same `buf.version`, preserves exact `kind` (`Visual` / `VisualLine` / `VisualBlock`) and `char_ranges` (including multicursor selections).
  - For modified buffers (e.g. recalling `'<,'>` from history after edits) or offset/partial ranges (`'<+1,'>-1`, `'<`), falls back to highlighting the resolved inclusive line range linewise.
- Wire `ex_cmdline_visual_highlight()` into `ViewportOptions` in `editor/render.rs` while keeping cursors cleanly collapsed in `Mode::Command(CmdKind::Ex)`.

### 3. Tests & Bookkeeping
- Unit test in `vee-ui` for `ViewportOptions::visual_selections` (charwise & linewise).
- E2E rendering tests in `vee-editor` verifying `Surface` cell backgrounds across `v`, `V`, `<C-v>`, typing `'<,'>s/...` with live preview matches, removing/restoring `'<,'>`, offset ranges, history recall after edit, exiting via `<Esc>` / `<Enter>`, and unfocused split isolation.
- Move completed item from `TODO.md` to `HISTORY.md`.
- Run `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `scripts/bench-vs-helix.sh`, and `cargo install --path .`.
