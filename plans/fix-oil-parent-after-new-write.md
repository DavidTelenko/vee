# Plan: Fix Oil Parent Navigation After `:new` + `:w <filename>`

## Root Cause
1. In `save_active_buffer_with` for `BufferKind::Scratch(_)`, `:w <filename>` constructed `PathBuf::from(p)` directly without resolving relative paths against `self.workspace_root` (or expanding `~`/env vars).
2. The buffer became `BufferKind::File(PathBuf::from("foo.txt"))` (a relative single-component path).
3. In `open_oil_parent_of_active`, `Path::new("foo.txt").parent()` returns `Some(Path::new(""))`, which caused `open_oil_selecting("")` to fail on `read_dir("")` (and the error was ignored with `let _ = ...`).

## Changes
- `crates/vee-editor/src/editor.rs`:
  - Add `resolve_user_path(&self, raw: &Path) -> PathBuf` helper (expanding `~`/env vars, joining relative paths with `workspace_root`, and normalizing lexically) and reuse it in `open_path`, `save_active_buffer_with` (`Scratch`), and `save_file_buffer`.
  - Report write errors when saving a `Scratch` buffer fails instead of silently ignoring them.
  - Harden `open_oil_parent_of_active` for `BufferKind::File(p)` to resolve relative paths against `workspace_root` and ignore empty parent `""`.
  - Add unit test pinning `:new` -> `:w <relative_filename>` -> `-` (oil parent) opening the parent oil directory with the newly saved file selected.
