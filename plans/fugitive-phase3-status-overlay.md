# Phase 3: Core Fugitive Status & Aux Buffers on `SpecialBuffer`

## Goal
Move all Fugitive status and auxiliary buffers (`GitStatus`, `GitBlame`, `GitLog`, `GitObject`, `GitDiff`, `GitGrep`) onto the unified `SpecialBuffer` + layered `KeyTrie` overlay system, removing `FugitivePrefix`, `Pending::FugitivePrefix`, `handle_fugitive_normal_key`, `handle_fugitive_visual_key`, `handle_fugitive_aux_normal_key`, and hardcoded `which-key` fugitive prefix tables.

## Steps
1. **`vee-editor/src/keymap.rs`**:
   - Add `FugitiveAction` enum and `KeyAction::Fugitive(FugitiveAction)` with concise descriptions for `which-key`.
2. **`vee-editor/src/special_buffer.rs`**:
   - Implement and register:
     - `FugitiveStatusSpecialBuffer` (Normal + Visual keymap overlays matching `ftplugin/fugitive.vim`).
     - `FugitiveBlameSpecialBuffer` (Normal keymap overlay matching `ftplugin/fugitiveblame.vim`).
     - `FugitiveLogSpecialBuffer` (Normal keymap overlay for `GitLog` & `GitObject`).
     - `FugitiveDiffSpecialBuffer` (Normal keymap overlay for `GitDiff`).
     - `FugitiveGrepSpecialBuffer` (Normal keymap overlay for `GitGrep`).
3. **`vee-editor/src/fugitive.rs`, `editor.rs`, `which_key.rs`**:
   - Implement `Editor::execute_fugitive_action(&mut self, action: FugitiveAction)` handling all status, visual, blame, log/object, diff, and grep actions cleanly.
   - Add `:G` / `:G!` alias for `:Git` / `:Git!` in `execute_fugitive_ex_command`.
   - Remove `FugitivePrefix`, `Pending::FugitivePrefix`, `handle_fugitive_normal_key`, `handle_fugitive_visual_key`, `handle_fugitive_prefix`, `handle_fugitive_aux_normal_key`, and the hardcoded `Pending::FugitivePrefix` block in `which_key.rs`.
   - Add Fugitive group names (`c`, `p`, `r`, `d`, `cz`, `cv`, `cr`) to `which_key.rs::group_name_for_prefix` so `which-key` dynamically renders groups from the layered overlay tries.
   - Ensure unmatched keys (`gg`, `j`, `k`, `/`, `<C-w>`, etc.) fall through naturally to default Neovim motions without custom re-implementation.
4. **Tests & Verification**:
   - Add real-repo integration tests in `tests/fugitive_status.rs` covering `:G`/`:Git` status sections, staging/unstaging/toggling/discarding (Normal & Visual), inline diffs (`=`, `>`, `<`), section/item navigation (`gu`, `gU`, `gs`, `gp`, `gP`, `(`, `)`, `[[`, `]]`), `gg` fallthrough, `which-key` dynamic `+Fugitive Push`/`+Fugitive Commit` groups, and user `[keys.fugitive]` overrides.
   - Run `cargo test --test fugitive_git_editor --test fugitive_status` and `cargo test -p vee-editor --lib`.
