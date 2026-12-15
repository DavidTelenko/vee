# Plan: `:wa` Saved-Files Notification

1. **`Editor::save_all_buffers` (`crates/vee-editor/src/editor.rs`)**:
   - When `written_ids` is non-empty, emit a deduped `NotificationLevel::Success` toast (`key = "ex:write-all"`, title `"Write All"`, 3s TTL) showing `"Saved N file(s)"` (or full summary if conflicts/errors also occurred).
   - When `written_ids` is empty (no files saved), do not emit any notification.
2. **Tests (`crates/vee-editor/src/editor.rs`)**:
   - Extend `e2e_wa_writes_all_dirty_buffers_and_guards_disk_conflicts` to assert:
     - `:wa` with no dirty files emits 0 notifications.
     - `:wa` saving 2 files emits a `Success` toast with `"Saved 2 files"`.
3. **Commit** with co-author and send `notify-send`.
