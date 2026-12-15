# Plan: Highlight Oil Copy, Move, and Rename Targets as New Entries

1. **Compute unsaved entry lines in `crates/vee-oil/src/lib.rs`**:
   - Add `OilView::unsaved_line_indices(&self, buffer_text: &str) -> HashSet<usize>` returning 0-based line indices for:
     - Brand-new entries (no `/NNN ` ID prefix, excluding empty lines and special entries `..`, `../`, `.`, `./`, `/`).
     - Cross-directory pasted entries (ID not present in `self.entries`: move/copy targets from another oil buffer).
     - Same-directory duplicate IDs (copy targets, including immediately after `yy` + `p` before renaming: the first unmodified occurrence keeps original styling, extra occurrences and any renamed occurrences are marked unsaved).
     - In-place renames (ID present in `self.entries` with a modified name, dir slash, or symlink target).
2. **Wire into `ViewportOptions` and `render_buffer_in_rect` (`crates/vee-ui/src/viewport.rs`)**:
   - Add `pub oil_new_lines: Option<HashSet<usize>>` to `ViewportOptions` (default `None`).
   - In `render_buffer_in_rect`, merge `opts.oil_new_lines` into `oil_info.is_new`.
   - Style all `info.is_new` entries uniformly to match the new directory style:
     - Signcolumn: `'+'` in `theme.git_add.bold()`.
     - Devicon: green + bold (`fg: theme.git_add.fg, bold: true`).
     - Entry text: `theme.git_add.bold().italic()` for files, directories, and symlinks alike.
3. **Populate in `Editor::render` (`crates/vee-editor/src/editor.rs`)**:
   - When rendering a dirty `BufferKind::Oil(_)` window with a tracked `OilView`, compute `view.unsaved_line_indices(&buf.text())` and assign `opts.oil_new_lines`.
4. **Tests**:
   - Unit tests in `crates/vee-oil/src/lib.rs` covering brand-new entries, cross-dir move/copy targets, same-dir duplicates (before and after rename), and in-place renames.
   - Unit tests in `crates/vee-ui/src/viewport.rs` verifying `oil_new_lines` renders `'+'` signcolumn, bold green devicon, and `git_add.bold().italic()` text for files and dirs.
   - E2E test in `crates/vee-editor/src/editor.rs` verifying `yy`+`p` copy, cross-dir move/copy paste, and in-place rename highlight before `:w` and clear after `:w` + `y`.
5. **Update `TODO.md`** to check off the oil item and commit.
