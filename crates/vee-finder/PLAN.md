# Plan: Show Git Status in Finder Results

1. In `crates/vee-finder/src/lib.rs`:
   - Add `pub git_status: Option<String>` to `PickerItem`.
   - Extract git status from `fff-search`'s `FileItem::git_status` via `fff_search::git::format_git_status_opt` in both `FffEngine::find_files` and `FffEngine::live_grep_with_mode` (mapping `"clean"`/`"ignored"` to `None`).
   - Expose `FffEngine::wait_for_git_status(&self, timeout)` for deterministic testing.
2. In `crates/vee-ui/src/viewport.rs`:
   - Add `pub git_status: Option<String>` to `FinderResultItem`.
   - Render a color-coded git status badge (`M`, `A`, `?`, `D`, `R`) right-aligned in each finder result row using `theme.git_add`, `theme.git_change`, and `theme.git_delete`.
3. In `crates/vee-editor/src/editor.rs`:
   - Forward `PickerItem::git_status` into `FinderResultItem` when updating finder results.
4. Add unit tests in `vee-finder` and `vee-ui` verifying git status propagation and rendering.
