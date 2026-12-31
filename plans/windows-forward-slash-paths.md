# Plan: Unified Forward-Slash Path Normalization at Entry/Output Boundaries

## Goal
Fix Windows oil CWD display (`oil://\\?\C:\<abs>` -> `oil://.`) and eliminate scattered Windows backslash / `\\?\` verbatim-prefix workarounds across the workspace by introducing a single path boundary module (`vee_core::path`). All OS paths are normalized to forward-slash Linux-style paths at entry points (`current_dir`, CLI args, `canonicalize`, env vars, `file://` URIs, `git`, `zoxide`, `fff`, `read_link`), maintained with `/` internally, and converted back to native OS separators only at OS/shell output boundaries (`cmd.exe`, `os_open_command`, `shell_quote_path`, `set_current_dir`, subprocess `current_dir`, `zoxide add`, Windows symlinks).

## Steps
1. **`crates/vee-core/src/path.rs` (Single Source of Truth)**
   - Implement pure `normalize_windows_path_str` and `normalize_unix_path_str` (strips `\\?\` / `\\?\UNC\`, converts `\` -> `/`, uppercases Windows ASCII drive prefix, cleans `.` / `..` / duplicate `/`, preserves roots `/` / `C:/` / UNC `//server/share`).
   - Expose `normalize_path`, `canonicalize_path`, `try_canonicalize_path`, `canonicalize_existing_or_parent`, `current_dir`, `join_path`, `display_path`, `strip_prefix_normalized`, `relative_display_path`, `paths_equal`, `to_os_path`, `to_os_path_string`, `home_dir`, and `env_path`.
   - Update `vee-core` (`buffer.rs`, `undotree.rs`, `logging.rs`) to use `vee_core::path`.
2. **Library crates (`vee-oil`, `vee-git`, `vee-finder`, `vee-lsp`, `vee-spell`, `vee-syntax`, `vee-format`, `vee-ui`)**
   - Normalize at every OS/tool/URI entry boundary and remove duplicated `#[cfg(windows)]` `strip_verbatim_prefix` / `strip_prefix_windows` / `.replace('\\', "/")` logic.
   - Convert with `to_os_path` at external process/OS output boundaries (`Command::current_dir`, `zoxide add`, Windows symlink targets).
3. **`vee-editor` & `src/main.rs`**
   - Normalize `cwd`, CLI paths, `workspace_root` (in `main.rs`, `Editor::new`, `set_workspace_root`), buffer paths, Oil paths, Grapple, Quickfix, Finder, Linked, and Fugitive paths via `vee_core::path`.
   - Remove `strip_windows_verbatim_prefix` and `normalize_lexical_path` from `navigation.rs` and scattered `.replace('\\', "/")` calls; convert local paths via `to_os_path` at `os_open_command`, `shell_quote_path`, `:!` `current_dir`, `set_current_dir`, and restart `Command::current_dir`.
4. **Tests**
   - Unit tests in `vee-core::path` covering Windows `\\?\`, `\\?\UNC\`, drive casing, UNC roots, relative `..`, `join_path`, `strip_prefix_normalized`, `to_os_path`, and Unix backslash-in-filename preservation.
   - E2E tests in `vee-editor` verifying Oil displays `oil://.` for CWD, `oil://sub/dir` for nested dirs (with `/` on Windows), and `oil://C:/...` (no `\\?\` or `\`) outside workspace root, plus clean `/` display in lualine, yank relative path, grapple, quickfix, and buffers picker.
5. **Verification & Delivery**
   - Pass `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`.
   - Run benchmarks / compare against Helix, update `HISTORY.md`, run `cargo install --path .`, commit with coauthor trailer, and send notification.
