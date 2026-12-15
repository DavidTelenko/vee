# Plan: Buffer Deletion (`:bd` / `:bdelete` / `:bd!` / `:bdelete!`)

1. **Implement `Editor::delete_buffer(&mut self, arg: &str, force: bool)` in `crates/vee-editor/src/editor.rs`**:
   - Resolve target `BufferId`:
     - Empty `arg` -> `self.active_buffer`.
     - Numeric `arg` -> `BufferId(n)` if present in `self.buffers`.
     - Non-numeric `arg` -> match by exact/suffix path or buffer title in `self.buffer_order`.
     - If not found -> set `E94: No matching buffer for {arg}` and return.
   - If `!force && buf.dirty` -> refuse with `E89: No write since last change for buffer {id} (add ! to override)`.
   - Notify `git_editor_sessions` if `target_id` has an active shim session.
   - Choose a replacement buffer (`previous_buffer` -> recent `buffer_history` -> neighbor in `buffer_order` -> fresh empty scratch buffer if deleting the last buffer).
   - Close any split windows showing `target_id` while `window_count() > 1`; if the last remaining window shows `target_id`, point it at the replacement buffer.
   - Sync `self.active_buffer` from the active window and call `self.purge_buffer_metadata(target_id)`.
2. **Wire Ex commands & autocomplete**:
   - Dispatch `"bd" | "bdelete"` (`force = false`) and `"bd!" | "bdelete!"` (`force = true`) in `execute_ex_command`.
   - Register `bd`, `bd!`, `bdelete`, `bdelete!` in `EX_COMMANDS` in `crates/vee-editor/src/fugitive.rs`.
3. **Tests (`crates/vee-editor/src/editor.rs`)**:
   - E2E test covering:
     - `:bd` deletes active clean buffer and switches to previous/adjacent buffer.
     - `:bd` refuses on dirty buffer with `E89`; `:bd!` force-deletes it.
     - `:bd <id>` deletes a background buffer without disturbing the active buffer.
     - `:bd` on the last remaining buffer replaces it with a fresh empty `[No Name]` buffer without panicking or quitting.
     - `:bd` in a split closes the split showing that buffer cleanly.
4. **Update `TODO.md`** to check off the `:bd` item and commit.
