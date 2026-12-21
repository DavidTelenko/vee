# Plan: Remove `~` and `/` Hard Limitation for Fuzzy Finder

## Goal
Allow the fuzzy finder (`FindFiles` and `LiveGrep`) to initialize and work smoothly in both the user's home directory (`~`) and the filesystem root (`/`), optimizing indexing, memory, watcher usage, and virtual-filesystem pruning so both stay fast and responsive.

## Changes
1. **`crates/vee-finder/Cargo.toml` & `crates/vee-finder/src/lib.rs`**:
   - Add `regex.workspace = true` to `vee-finder` for regex live grep in the broad-root index.
   - Refactor `FffEngine` to wrap `EngineBackend::{Fff, BroadRoot}`:
     - **Normal project directories**: full `fff-search` with `watch: true` and auto cache budget.
     - **Home directory (`~`)**: native `fff-search` with `enable_home_dir_scanning: true`, `watch: false` (prevents inotify watch exhaustion), `cache_budget: Some(ContentCacheBudget::with_max_files(0))` (prevents RAM mmap bloat), `enable_mmap_cache: false`, `enable_content_indexing: false`, `follow_symlinks: false`.
     - **Filesystem root (`/`)**: dedicated `BroadRootIndex` background BFS scanner with immediate cancellation on `Drop`, pruning kernel/virtual mounts (`/proc`, `/sys`, `/dev`, `/run`, `/lost+found`, `/mnt`, `/media`, `/snap`) and heavy build/cache dirs (`node_modules`, `.git`, `target`, `__pycache__`, `.venv`, `venv`, `.cache`, `var/cache`, `var/lib/docker`, etc.), batch-flushing every 512 entries so shallow files appear within milliseconds, capped at 250k files, with fast fuzzy file scoring and 80ms time-budgeted binary-safe live grep (`Plain`/`Regex`/`Fuzzy`).
   - Add unit tests pinning `BroadRootIndex` (pruning, BFS ordering, fuzzy ranking, live grep plain/regex/fuzzy, binary skipping, cancellation) and `FffEngine::new` succeeding on both `~` and `/`.
2. **`crates/vee-editor/src/editor.rs`**:
   - Remove the `~`/`/` refusal message in `Editor::init_fff_engine`.
   - Update `e2e_finder_skips_binary_previews_and_supports_home_and_root` to verify that both `~` and `/` initialize `FffEngine` cleanly with no refusal error, open the finder overlay, and recover/switch cleanly via `set_workspace_root`.
