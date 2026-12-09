# Plan: Block Entering Uncreated Files/Dirs in Oil

1. Extract a shared `Editor::oil_select_at_cursor(&mut self, split: Option<SplitDirection>)` helper in `crates/vee-editor/src/editor.rs` used by `KeyAction::OilSelect`, `KeyAction::OilSelectVsplit`, `KeyAction::OilSelectSplit`, `handle_oil_normal_key` (`<CR>`, `l`, `<C-s>`, `<C-h>`).
2. Before opening a split or buffer in `oil_select_at_cursor`, verify `path.exists()`. If the entry has not been created on disk yet (e.g. a newly typed line in the Oil buffer before `:w`, or a renamed entry not yet saved), refuse to enter it and display `"oil: '<name>' does not exist yet (save with :w first)"` in `status_message`.
3. Add E2E test `e2e_oil_blocks_entering_uncreated_file_or_dir` in `crates/vee-editor/src/editor.rs` verifying `<CR>`, `l`, and `<C-s>` refuse to open uncreated files/directories while still opening existing ones.
4. Run workspace tests and Helix benchmark, mark item done in `TODO.md`, and commit with co-author.
