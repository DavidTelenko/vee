# Plan: Zoxide Fuzzy Finder Integration (`<leader>sz`)

## Goal
Automatically detect if `zoxide` is installed on the user's `PATH`; when present, automatically register `<leader>sz` in Normal mode (discoverable via `which-key`) to open a fuzzy finder listing all zoxide directories with live directory previews and change the current working directory to the selected directory.

## Design

### 1. Zoxide Module & Directory Preview (`crates/vee-finder`)
- Add `crates/vee-finder/src/zoxide.rs` (re-exported from `vee-finder`):
  - `find_zoxide_binary()` / `find_zoxide_binary_in_path(...)` / `is_zoxide_installed()`: fast, cross-platform `PATH` lookup (checking executable bits on Unix and `.exe` on Windows, zero startup subprocesses).
  - `ZoxideEntry { path: PathBuf, score: f64 }` and `parse_zoxide_list(&str) -> Vec<ZoxideEntry>` parsing `zoxide query --list --score` output (handling spaces in paths, CRLF, and malformed lines).
  - `query_zoxide_entries(zoxide_bin: &Path) -> Result<Vec<ZoxideEntry>>` and non-blocking `record_zoxide_visit(zoxide_bin: &Path, dir: &Path)`.
  - `zoxide_entries_to_picker_items(&[ZoxideEntry]) -> Vec<PickerItem>` abbreviating `$HOME` to `~` for concise display while preserving the real `PathBuf` and attaching zoxide frecency badges (`🔥`/`⭐`/`✨`/`•` + rounded score).
  - `filter_zoxide_items(&[PickerItem], query: &str) -> Vec<PickerItem>`: multi-token fuzzy matching (e.g. `"pers vee"` matches `~/Projects/personal/vee`) matching both display and full path, with basename and zoxide-score tie-breaking.
- Add `PickerKind::Zoxide` (`title() -> "Zoxide"`).
- Enhance `load_preview_data` to preview directories (`meta.is_dir()`) by listing sorted entries (directories first with trailing `/`, then files, bounded so large dirs never stall).

### 2. UI Polish (`crates/vee-ui`)
- In `viewport.rs` Finder item rendering: treat both `/` and `\` trailing separators as directory paths for directory devicon resolution, and avoid splitting root `"/"` into an empty filename.

### 3. Editor Keymap Auto-Detection, Picker & CWD Switching (`crates/vee-editor`)
- Add `KeyAction::FindZoxide` (`"find_zoxide"` / `"zoxide"`, description `"Zoxide"`).
- Store `zoxide_bin: Option<PathBuf>` on `Editor` (detected in `Editor::new`, overridable via `set_zoxide_binary` for deterministic testing).
- Add `Editor::apply_dynamic_default_keymaps()` (invoked in `Editor::new`, `reload_config`, and `set_zoxide_binary`): inserts `<leader>sz -> KeyAction::FindZoxide` into `default_keymaps.normal` **only** when `zoxide_bin.is_some()`. User keymaps in `keymaps.toml` layer above defaults so overrides / `"no_op"` always win, and `which-key` automatically shows `z: Zoxide` under `<leader>s` only when zoxide is installed.
- Add `:finder zoxide` ex-command and ex-command completion entry.
- Wire `PickerKind::Zoxide` in `features/finder.rs`:
  - Populate items from `query_zoxide_entries`, filter via `filter_zoxide_items`, pass directory-suffixed path to `FinderResultItem` for directory devicons.
  - On `<CR>`, validate directory exists and call `Editor::change_working_directory(dir)`: updates `workspace_root`, refreshes git root/branch/index stamp and `fff` engine, updates OS process cwd (`std::env::set_current_dir` outside tests), records the visit in zoxide asynchronously, and displays a concise status/toast notification.
- Document `<leader>sz` auto-registration in `defaults/config/keymaps.toml`.

## Verification
- Unit tests in `vee-finder` for PATH detection, `zoxide query --list --score` parsing (including spaces & CRLF), multi-token fuzzy filtering with score tie-breaking, and directory previewing.
- Unit/E2E tests in `vee-editor` covering:
  - Auto-registration of `<leader>sz` (and `which-key` discovery) when zoxide is detected vs absence when not detected.
  - User `"no_op"` override precedence when zoxide is installed.
  - Full E2E flow with a mock `zoxide` executable: pressing `<leader>sz`, filtering directories, verifying live directory preview, pressing `<CR>`, and verifying `workspace_root` / `fff` / status update and stale-directory handling.
- Full `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace --lib --bins --tests`, `scripts/bench-vs-helix.sh`, and `cargo install --path .`.
