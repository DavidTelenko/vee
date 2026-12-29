# Plan: `:cd` Command with `cmp` Path Autocomplete

## Goal
Add the `:cd` (and `:chdir`) Ex command to change the editor's current working directory (`workspace_root`, git context, `fff` finder engine, and OS process cwd), and power its path autocomplete through the editor's shared `cmp` `"path"` completion source so command-line and in-editor path completion share one implementation, ranking algorithm, and configuration.

## Design

### 1. Shared `cmp` `"path"` Source (`crates/vee-editor/src/features/cmp.rs`)
- Add `PathCompletionOptions { dirs_only: bool, include_dir_prefix: bool }`.
- Add `pub fn collect_path_completions(cfg: &CmpConfig, base_dir: &Path, partial: &str, opts: PathCompletionOptions) -> Vec<CompletionItem>`:
  - Honors `cfg.enabled` and the `"path"` entry in `cfg.sources` (`enabled`, `group_index`, `priority`, `max_item_count` / `cfg.max_items`).
  - Splits `partial` at the last `/` or `\` into `(dir_part, file_prefix)`.
  - Resolves `dir_part` via `expand_path_vars` (`~`, `~/`, `~\`, `$VAR`, `${VAR}`, `%VAR%`, absolute, or relative to `base_dir`).
  - Supports `~` -> `~/` and `..` -> `../` navigation completions.
  - Detects symlinks pointing to directories via `t.is_dir() || (t.is_symlink() && entry.path().is_dir())`.
  - Shows hidden entries when `file_prefix.starts_with('.')`, filters to directories when `opts.dirs_only` is set, and ranks using `cmp::match_score` + directory bonus.
- Refactor Insert-mode `collect_path_source` to delegate to the same shared path collector (zero duplicate filesystem scanning).
- In `collect_completions` for `BufferKind::CommandWindow` (`q:`), also activate the `"path"` source with `dirs_only: true` for `cd <partial>` / `chdir <partial>` even before `/` is typed.

### 2. `:cd` Command & Workspace Root State (`crates/vee-editor/src/editor/{mod,buffers,command}.rs`, `features/finder.rs`)
- Track `previous_workspace_root: Option<PathBuf>` on `Editor`, updated in `set_workspace_root` whenever the canonical root changes; also call `invalidate_git_completion_caches()`.
- Generalize `Editor::change_working_directory` via `change_working_directory_with_source(dir, notif_key, notif_title)`:
  - Distinguishes `"Directory not found: ..."` vs `"Not a directory: ..."`.
  - Logs OS `set_current_dir` errors with `tracing::warn!`.
  - Keeps zoxide's `"Zoxide"` notification title in `features/finder.rs`, and uses `"Directory"` for `:cd`.
  - Bumps the directory's frecency score via asynchronous `zoxide add -- <canonical_dir>` (`record_zoxide_visit` in `vee-finder/src/zoxide.rs`, with `tracing::warn!` on failure) whenever `zoxide` is installed.
- Add `"cd" | "chdir"` in `execute_ex_command` calling `execute_cd_command(arg)`:
  - Empty arg -> `$HOME` (`crate::config::home_dir()`).
  - `"-"` -> swap to `previous_workspace_root` (error if none).
  - `"%:h" | "%:p:h"` -> active buffer's parent directory (or Oil dir).
  - Otherwise -> strip matching outer quotes / unescape `\ `, expand `~` and env vars via `expand_path_vars`, resolve relative paths against `workspace_root`, and call `change_working_directory`.

### 3. Ex Cmdline Completion Integration (`crates/vee-editor/src/features/git/fugitive.rs`)
- Add `("cd", "Change current working directory")` to `EX_COMMANDS`.
- Remove the duplicate `complete_fs_paths` helper and route `"cd" | "chdir"` (`dirs_only: true`), `"oil"` (`dirs_only: true`), and file-taking Ex commands (`:e`, `:w`, `:sp`, `:vs`, `:new`, `:restart`, etc., `dirs_only: false`) through `cmp::collect_path_completions`, preserving `cmp` score ordering.
- Support spaces in directory paths for `:cd` completion and replacement in `apply_cmdline_suggestion`.
- When a single directory completion is already inserted in `cmd_input` (ending with `/` or `\`), pressing `<Tab>` again descends into that directory instead of staying stuck on the single entry.

## Verification
- Unit tests in `crates/vee-editor/src/features/cmp.rs` for `collect_path_completions` (`dirs_only`, symlinks to dirs, `~` / `..`, fuzzy matching, `CmpConfig` `enabled` / `max_item_count`, and `CommandWindow` `cd ` completion).
- E2E tests in `crates/vee-editor/src/editor/tests/` for `:cd` execution (relative, absolute, `..`, `~`, empty/`$HOME`, `-` toggle, `%:h`, missing path, file target, git root refresh) and `:cd` cmdline autocomplete (directories only, `cmp` source toggles/limits, `<Tab>` descent, nested dirs, spaces).
- Run `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace --lib --bins --tests`, `scripts/bench-vs-helix.sh`, and `cargo install --path .`.
