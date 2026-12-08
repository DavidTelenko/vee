# Plan: Guard Fugitive `cc` When No Staged Files

1. In `crates/vee-editor/src/fugitive.rs`, when handling `cc` (`FugitivePrefix::C` + `c`/`Enter`), check whether there are staged files in the current `GitStatusView` (or freshly loaded `GitStatusView::load(&root)`).
2. If there are no staged files, do not open the commit creation buffer; show `"git: nothing staged to commit"` in `status_message`.
3. Add an E2E test verifying `cc` does not open a commit buffer when nothing is staged, and opens it once a file is staged.
