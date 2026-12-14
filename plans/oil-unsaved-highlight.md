# Plan: Distinct Highlight & Signcolumn Icon for Unsaved Oil Entries

1. **`crates/vee-ui/src/viewport.rs`**:
   - Add `is_new: bool` to `OilLineInfo` in `parse_oil_display_line`: `true` for non-empty lines without an existing `/NNN ` ID prefix that are not `..`, `../`, `.`, `./`, or `/`.
   - Compute `oil_info` before signcolumn rendering in `render_buffer_in_rect`.
   - Render `'+'` in `theme.git_add.bold()` in the signcolumn (`col 0`) for any `info.is_new` line (when `opts.show_signcolumn && w >= 2`).
   - Highlight `info.is_new` entry text distinctly with `theme.git_add.italic()` (and `.bold()` for new directories), and tint the Nerd Font icon with `theme.git_add.fg`.
   - Once saved with `:w`, the buffer reloads with `/NNN ` IDs, automatically clearing `is_new` so the signcolumn icon and unsaved highlight disappear.
2. **Tests**:
   - Add unit tests in `crates/vee-ui/src/viewport.rs` verifying:
     - New file (`fresh.rs`), new dir (`newdir/`), and new symlink (`newlink -> target.rs`) render `'+'` in signcolumn with `theme.git_add` and italic green highlight on the entry name.
     - Existing entries (`/001 existing.rs`) and `../` do NOT get `is_new` signcolumn icon or unsaved highlight.
   - Add E2E test in `crates/vee-editor/src/editor.rs` verifying that typing a new entry shows the signcolumn `'+'` and highlight before `:w`, and clears them after `:w` + `y`.
