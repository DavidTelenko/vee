# Plan: Fix Fugitive `X` Commit Reset

1. In `crates/vee-editor/src/fugitive.rs`:
   - In `fugitive_discard_at_line`:
     - Handle `StatusLineInfo::Commit(c)` by populating the Ex command line with `Git reset <hash>^` (matching `vim-fugitive`'s `s:StageDelete`).
     - Handle `StatusLineInfo::SectionHeading { section: StatusSection::Unpushed | StatusSection::Unpulled, title }` by extracting the remote ref (ignoring `*`) and populating `Git reset <ref>`.
   - In `handle_fugitive_visual_key` (`KeyCode::Char('X')`):
     - When no file entries are selected in the visual range, check for commit lines in `start_line..=end_line` and populate `Git reset <hash>^` (using the last commit in the selection, matching `vim-fugitive`) instead of reporting `Discarded 0 file(s)`.
   - In `handle_fugitive_aux_normal_key`:
     - Handle `KeyCode::Char('X')` in `GitBlame`, `GitLog`, and `GitObject` buffers using `commit_hash_under_cursor` to populate `Git reset <hash>^`.
2. Add E2E tests in `crates/vee-editor/src/editor.rs` verifying:
   - Pressing `X` on a commit in Fugitive status (without custom `[keys.fugitive]` override) populates `:Git reset <hash>^`, and executing `<CR>` resets HEAD to that parent commit and refreshes the status buffer.
   - Pressing `X` on a file in Fugitive status still discards file changes as before.
   - Pressing `X` on a commit in `GitLog` populates `:Git reset <hash>^`.
3. Run workspace tests and Helix benchmark, mark item done in `TODO.md`, and commit with co-author.
