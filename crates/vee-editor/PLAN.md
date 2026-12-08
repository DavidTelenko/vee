# Plan: Unified Buffer History (`Alt+o` / `Alt+i`) Across All Buffer Types

1. In `crates/vee-editor/src/editor.rs`:
   - Initialize `buffer_history = vec![scratch_id]` in `Editor::new` and reset it in `close_all_buffers` so `buffer_history[buffer_history_idx] == active_buffer` always holds.
   - Handle `Alt+o` / `Alt+i` in `handle_normal_key` BEFORE buffer-local handlers (`Oil`, `GitStatus`, `GitDiff`, `GitBlame`, `GitLog`, `GitObject`, `GitGrep`, `UndoTree`) so no buffer-local `o`/`i` binding can swallow buffer history navigation.
   - Handle `Alt+o` in `handle_finder_key` and `Overlay::Popup` to dismiss the overlay and return to the previous buffer.
2. In `crates/vee-editor/src/fugitive.rs`:
   - Return `false` early in `handle_fugitive_normal_key` and `handle_fugitive_aux_normal_key` when `KeyModifiers::ALT` is held so Alt-modified global bindings pass through.
3. Add an E2E test navigating back (`Alt+o`) and forward (`Alt+i`) across File, Oil, UndoTree, GitStatus, and Finder buffers.
