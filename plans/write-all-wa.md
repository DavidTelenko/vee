# Plan: Implement `:wa` (`:wall`, `:wa!`, `:wqa`) Write-All Command

1. **Extract reusable per-buffer save helpers (`crates/vee-editor/src/editor.rs`)**:
   - Generalize `trim_trailing_whitespace_in_active_buffer` to `trim_trailing_whitespace_in_buffer(&mut self, id: BufferId) -> usize` using `apply_tx_to_buffer`.
   - Extract `save_file_buffer(&mut self, id: BufferId, existing_path: &Path, path_override: Option<&str>, force: bool) -> SaveFileOutcome` shared by `:w` (`save_active_buffer_with`) and `:wa` (`save_all_buffers`), preserving undofile persistence, mtime tracking, git sign reload, LSP `did_save`/`did_change_watched_files`, and `format_on_save`.
2. **Add `Editor::save_all_buffers(&mut self, force: bool) -> Vec<BufferId>`**:
   - Iterates `self.buffer_order` and writes every dirty `BufferKind::File` buffer.
   - Without `force`, skips externally modified files (reporting conflict count and suggesting `:wa!`); with `force`, overwrites them.
   - Reports a clear summary in `status_message` (buffers written, skipped conflicts, write errors, or unnamed dirty buffers).
3. **Wire Ex commands & autocomplete**:
   - Handle `"wa" | "wall" | "wa!" | "wall!"` and `"wqa" | "wqall" | "wqa!" | "wqall!" | "xa" | "xall" | "xa!" | "xall!"` in `execute_ex_command`.
   - Register `wa`, `wall`, `wa!`, `wall!`, `wqa`, `wqall`, `xa`, `xall` in `EX_COMMANDS` (`crates/vee-editor/src/fugitive.rs`).
4. **Tests (`crates/vee-editor/src/editor.rs`)**:
   - Add `e2e_wa_writes_all_dirty_buffers_and_guards_disk_conflicts` verifying multi-file `:wa`, no-op when clean, conflict guard + `:wa!`, and `:wqa`.
5. **Update `TODO.md`** and commit.
