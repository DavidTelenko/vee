# Plan: Notify User When `:<command>` Does Not Exist

1. **Emit error notification in `execute_ex_command` (`crates/vee-editor/src/editor.rs`)**:
   - In the `_ =>` fallback branch when `execute_fugitive_ex_command(cmd, arg)` returns `false`, keep `self.status_message = format!("Not an editor command: {cmd}")` and also call `self.upsert_notification(Some("ex:unknown-command".into()), "Command", msg, NotificationLevel::Error, Some(Duration::from_secs(4)))` so a visible error toast is always shown.
   - Using a fixed key `"ex:unknown-command"` ensures consecutive unknown commands update the toast cleanly in-place without stacking clutter.
2. **Tests (`crates/vee-editor/src/editor.rs`)**:
   - Add `e2e_unknown_ex_command_notifies_user` verifying that running `:doesnotexist` sets `status_message`, produces an `Error`-level toast in `active_notification_toasts()`, renders it onto the UI surface, and updates in-place on a subsequent unknown command.
3. **Update `TODO.md`** and commit.
