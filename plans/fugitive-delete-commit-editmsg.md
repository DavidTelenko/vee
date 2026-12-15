# Plan: Delete COMMIT_EDITMSG Buffer After Successful Commit

1. **Internal buffer cleanup helper (`crates/vee-editor/src/editor.rs`)**:
   - Add `pub(crate) fn purge_buffer_metadata(&mut self, id: BufferId)` to cleanly remove a buffer from `buffers`, `buffer_order`, `buffer_history`, `previous_buffer`, `jumplist`, `buffer_jumplists`, `buffer_mtimes`, `last_edit_at`, `buffer_w12_mtimes`, `saved_multicursors`, `yank_highlight`, `search_origin`, `oil_views`, `archive_views`, `pending_oil_ops`, `quickfix_buffer`, `git_status_views`, `git_hunks`, `git_base_cache`, `undotree_maps`, `syntax_states`, `highlight_cache`, `format_in_flight`, and `cmp_lsp_pending`.
   - Also notify LSP `did_close` (if applicable) when removing a file buffer that was opened in an LSP client.
2. **Track closed `COMMIT_EDITMSG` buffers for active `GIT_EDITOR` jobs (`crates/vee-editor/src/editor.rs`)**:
   - Add `use_editor_shim: bool` to `GitJobState` and `git_closed_commit_buffers: Vec<BufferId>` to `Editor`.
   - In `notify_git_editor_session(buf_id, exit_code)`: when `exit_code == 0` and `buf_id` is a `BufferKind::File` whose filename is `"COMMIT_EDITMSG"`, record `buf_id` in `git_closed_commit_buffers`.
   - In `handle_git_job_event(GitJobEvent::Finished { .. })`: if the finished job used the editor shim:
     - On `exit_code == 0`, drain `git_closed_commit_buffers` and purge each buffer that is not currently visible in any window and not in an active `git_editor_sessions`.
     - On `exit_code != 0`, clear `git_closed_commit_buffers` so the buffer is preserved for inspection/recovery.
3. **Tests (`tests/fugitive_git_editor.rs`)**:
   - Assert in `interactive_commit_opens_regular_file_buffer_and_commits_on_x` that `COMMIT_EDITMSG` is deleted from `ed.buffers` and `ed.buffer_order` after the commit succeeds.
   - Assert in `interactive_commit_q_aborts_empty_and_cq_aborts_amend` that `COMMIT_EDITMSG` is NOT deleted when commit fails/aborts.
4. **Update `TODO.md`** to check off the fugitive item and commit.
