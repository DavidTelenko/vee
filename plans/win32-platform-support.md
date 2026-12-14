# Plan: Win32 Platform Support (Preserving Linux)

## Goal
Make `vee` compile, pass the workspace test suite, and run cleanly on native Windows (Win32) while keeping Linux support 100% intact.

## Steps

1. **`vee-syntax`: Win32 dynamic Tree-sitter parser loading & paths**
   - Implement `load_compiled_language` on `#[cfg(windows)]` via `kernel32` FFI (`LoadLibraryW`, `GetProcAddress`, `FreeLibrary`) loading `<lang>.dll`.
   - Keep `#[cfg(unix)]` `dlopen`/`dlsym`/`dlclose` unchanged; add `#[cfg(not(any(unix, windows)))]` stub.
   - Add Windows fallback search directories (`LOCALAPPDATA`, `APPDATA`, `USERPROFILE`) to `default_parser_dirs` and `default_query_dirs` while keeping `HOME`/`XDG_*` intact.

2. **Full workspace compile & test baseline on Windows**
   - Build and run `cargo test --workspace` on `x86_64-pc-windows-gnu` to surface every Windows-specific compile error or test failure.

3. **Win32 runtime integration (`src/main.rs`, `vee-editor`)**
   - **Terminal input (`src/main.rs`)**: Filter out `KeyEventKind::Release` events (Windows ConPTY emits both Press and Release), and ensure `TerminalGuard` / `probe_kitty_keyboard_support` work cleanly without hanging on Windows terminals.
   - **Config & paths (`config.rs`, `fugitive.rs`)**: Support `USERPROFILE` / `APPDATA` / `LOCALAPPDATA` fallbacks alongside `HOME` / `XDG_*`, handle `~\` in `expand_tilde`, resolve `.exe`/`.cmd`/`.bat` in `bin_dirs`, and handle `\` + drive letters in Ex path completion.
   - **Clipboard (`clipboard.rs`)**: Implement native Win32 UTF-16 clipboard backend (`user32`/`kernel32` FFI) on `#[cfg(windows)]` while keeping Wayland/X11/macOS/WSL intact.
   - **Shell & browser (`editor.rs`, `fugitive.rs`)**: Use `cmd /C` (via `COMSPEC` fallback) + Windows quoting for `:!` commands, and `cmd /C start "" <url>` for `:GBrowse` on Windows.

4. **Filesystem, Git & LSP Windows edge cases (`vee-oil`, `vee-core`, `vee-lsp`, `vee-git`)**
   - `vee-oil`: Delete directory symlinks with `remove_dir` on Windows and resolve relative symlink targets against the parent directory in `create_symlink`.
   - Fix any remaining Windows path-separator, verbatim `\\?\`, or test issues found by `cargo test --workspace`.

5. **Verification & Linux cross-check**
   - Add targeted unit tests pinning Windows & Linux platform behavior.
   - Pass `cargo test --workspace`, `cargo clippy --workspace --all-targets`, and `cargo check --target x86_64-unknown-linux-gnu`.
   - Commit with coauthor trailer.
