# Plan: Align Icons and Numbers in Buffer Search (`:Buffers`)

1. **Structured buffer number column in `crates/vee-ui/src/viewport.rs`**:
   - Add `pub buffer_number: Option<usize>` to `FinderResultItem`.
   - In `Overlay::Finder` non-grep rendering:
     - Precompute `buf_num_w` (maximum digit width across `results`, minimum 2) when any result carries `buffer_number`.
     - Render right-aligned buffer numbers (`{:>width$} `) in muted `theme.line_nr.fg` BEFORE the devicon column so every row's number column has identical width.
     - Render a consistent 2-cell Nerd Font devicon column across ALL buffer rows (file buffers, `oil://` directory buffers, and scratch/special buffers) so icons and filenames line up vertically on every row.
2. **Clean buffer display paths in `crates/vee-editor/src/editor.rs`**:
   - In `open_finder_with_query(PickerKind::Buffers)`: format `display` as the workspace-relative path (or `b.kind.display_name()`) without embedding `[id] ` in the path string (which previously broke `rsplit_once('/')` path splitting).
   - In `sync_finder_overlay`: populate `FinderResultItem::buffer_number` when `session.kind == PickerKind::Buffers`.
3. **Tests**:
   - Unit test in `crates/vee-ui/src/viewport.rs` verifying right-aligned single/multi-digit buffer numbers, aligned devicon columns across file/dir/scratch buffers, and aligned filename start columns.
   - E2E test in `crates/vee-editor/src/editor.rs` opening `:Buffers` with file, subdirectory file, oil, and scratch buffers and verifying exact column alignment on the rendered `Surface`.
4. **Update `TODO.md`** to check off the item and commit.
