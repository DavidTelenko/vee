# Plan: Oil Symlink (`->`) Support

1. Extend `OilEntry` in `crates/vee-oil/src/lib.rs` with `link_target: Option<String>` and `link_is_dir: bool` populated in `OilView::open` via `fs::read_link` and `fs::metadata` (following the link to detect directory targets and orphan links), sorting directory symlinks alongside directories just like `oil.nvim`.
2. Render symlinks in `OilView::render_buffer_text` using `oil.nvim` format: `/{:03} name -> target` for file/orphan symlinks and `/{:03} name/ -> target/` for directory symlinks.
3. Update `parse_oil_line`, `OilView::path_at_line`, `OilView::plan_operations`, and `FsOp` (`CreateSymlink { path, target }`) to support:
   - Navigating `<CR>` on symlinks (opening directory targets in oil and file targets as files).
   - Creating new symlinks (`name -> target`), renaming symlinks, editing symlink targets (delete + recreate symlink), copying symlinks (preserving symlink rather than copying target), and deleting symlinks (including broken/orphan symlinks and directory symlinks via `unlink`/`remove_file` rather than `remove_dir_all`).
4. Update `parse_oil_display_line` and Oil rendering in `crates/vee-ui/src/viewport.rs` to parse `name -> target`, resolve devicons from the link target, and style symlink names and `-> target` distinctly.
5. Add unit tests in `crates/vee-oil/src/lib.rs` and `crates/vee-ui/src/viewport.rs`, run workspace tests + clippy + Helix benchmark, and commit with co-author.
