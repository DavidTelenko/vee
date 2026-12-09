# Plan: Oil Duplicate / Existing Filename Error in Confirmation Window

1. In `crates/vee-editor/src/editor.rs` (`save_active_buffer` for `BufferKind::Oil`):
   - When `view.try_plan_operations(&text)` returns `Err(err)`, keep `self.pending_oil_ops = None`, set `self.status_message`, and open `Overlay::Confirm` (the same floating window where Oil file operations are displayed) with the error message and an abort notice.
   - Do the same if `execute_operations(&ops)` returns `Err(e)` during execution.
2. In `handle_key_resolved`:
   - When `Overlay::Confirm` is open with `pending_oil_ops == None`, any key (including `y`/`Enter`/`Esc`) simply dismisses the overlay without executing any filesystem operation, returning the user to the Oil buffer to resolve the conflict.
3. Update `e2e_oil_reports_duplicate_and_existing_entries_immediately_on_save` in `crates/vee-editor/src/editor.rs` to verify:
   - Duplicate/existing filename alongside other pending creations displays the error in `Overlay::Confirm`, sets `pending_oil_ops = None`, and aborts the entire batch even if `y` is pressed.
   - Resolving the conflict and re-running `:w` proceeds normally and applies the valid operations.
4. Run `cargo test --workspace`, benchmark against Helix (`./scripts/bench-vs-helix.sh`), mark task done in `TODO.md`, and commit with co-author.
