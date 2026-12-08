# vee-core Plan: Persistent Compressed Undo History (`undofile`)

## Goal
Preserve each file buffer's full non-linear `UndoTree` across editor restarts with compression and content-hash validation (matching Neovim's `vim.o.undofile = true`).

## Changes
- [x] Workspace & `crates/vee-core`:
  - Add `flate2` (pure-Rust `miniz_oxide` backend) and `serde_json` to `vee-core`.
  - Derive `Serialize, Deserialize` on `UndoNodeId`, `UndoNode`, and `UndoTree`.
  - Add `UndoTree::save_compressed(&self, undo_path: &Path, file_text: &str) -> std::io::Result<()>` and `UndoTree::load_compressed(undo_path: &Path, file_text: &str) -> std::io::Result<Option<UndoTree>>`:
    - Magic header `VEEU\x01` + zlib-compressed JSON envelope containing `content_len`, `content_hash` (128-bit FNV-1a), and `tree`.
    - Validate `content_len` and `content_hash` on load; return `Ok(None)` if the file was modified externally or corrupt.
    - Atomic write via temporary sibling file + rename.
  - Add `undo_file_path_for(undo_dir: &Path, file_path: &Path) -> PathBuf` producing a collision-free flat filename `<hash>-<safe_basename>.veeundo.gz`.
- [x] `crates/vee-editor`:
  - Add `undofile: bool` (default `true`) and `undodir: Option<PathBuf>` to `EditorConfig`, `[editor]` TOML overrides, `runtime/config.toml`, and `:set undofile` / `:set noundofile`.
  - Default undo directory to `$XDG_STATE_HOME/vee/undo` (or `~/.local/state/vee/undo`).
  - Load persisted `UndoTree` in `Editor::open_path` when `undofile` is enabled.
  - Save compressed `UndoTree` in `Editor::save_active_buffer` when `undofile` is enabled and history has edits.
- [x] Tests & Benchmarks:
  - Unit tests in `vee-core` for round-trip persistence, compression ratio check (compressed < raw), external-modification hash mismatch rejection, and corrupt file resilience.
  - E2E test in `vee-editor` verifying edits + branching undo history persist across editor restart, and external modification safely resets history.
  - Benchmark against Helix with `./scripts/bench-vs-helix.sh`.
