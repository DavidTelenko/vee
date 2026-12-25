# Plan: Implement `gx` Action (Open URL / File / Directory)

## Goal
Implement Neovim-style `gx` in Normal and Visual modes to open:
- URLs under cursor (`http://`, `https://`, `ftp://`, `mailto:`, `file://`, `www.*`, and Markdown `[text](url)` links) in the system default browser.
- Existing files under cursor with the OS default application (like `start` / `xdg-open` / `open`).
- Existing directory paths under cursor in the OS default file explorer.

## Changes
- `crates/vee-editor/src/editor.rs`:
  - Wire `KeyCode::Char('x')` (without Control, preserving `g<C-x>`) in `Pending::G` for Normal and Visual modes to `open_target_externally()`.
  - Add `extract_url_at(line: &str, col: usize) -> Option<String>` supporting plain URLs, `www.*` (prefixed with `https://`), balanced parens, and Markdown `[label](url)` links.
  - Add `resolve_gx_target(&self, selection: Option<&str>) -> Option<String>` checking URLs first, then reusing `extract_gf_candidates` + `expand_path_vars` + `resolve_existing_gf_path` for files and directories.
  - Add `os_open_command(target: &str) -> (&'static str, Vec<String>)` (`cmd /C start "" <target>` on Windows, `open <target>` on macOS, `xdg-open <target>` on Linux) and spawn detached with null stdio.
  - Add unit tests pinning URL extraction, Markdown link extraction, file/directory resolution, and OS opener command construction.
- `crates/vee-editor/src/which_key.rs`: Add `item("x", "Open URL/file/dir")` under `Pending::G`.
