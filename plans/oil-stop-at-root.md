# Plan: Stop Oil Parent Navigation at Filesystem Root (`/`)

## Goal
Prevent pressing `h` or `-` (`open_oil_parent_of_active`) while browsing `/` (or a filesystem root) in Oil from wrapping around to `workspace_root` (`.`).

## Root Cause
In `Editor::open_oil_parent_of_active`, when `BufferKind::Oil(d)` is at root, `d.parent()` returns `None`, and the shared `unwrap_or_else(|| self.workspace_root.clone())` fallback jumped back to the workspace cwd.

## Changes
1. **`crates/vee-editor/src/editor.rs`**:
   - In `open_oil_parent_of_active`, when active buffer is `BufferKind::Oil(d)` and `d.parent()` is `None` (or empty), return early without changing buffer or cursor.
   - Add E2E test pinning that pressing `h` and `-` at `/` stays in the `/` Oil buffer and preserves the cursor position.
