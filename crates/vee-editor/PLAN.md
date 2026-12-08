# Plan: System Clipboard Support (`clipboard = "unnamedplus"`)

1. `crates/vee-editor/src/clipboard.rs` & `crates/vee-editor/src/lib.rs`:
   - Add `ClipboardMode` (`None`, `UnnamedPlus`, `Unnamed`), `ClipboardBackend` trait, `SystemClipboard` (auto-detecting Wayland `wl-copy`/`wl-paste`, X11 `xclip`/`xsel`, macOS `pbcopy`/`pbpaste`, and Windows/WSL `clip.exe`/`powershell.exe`), and `MemoryClipboard` for deterministic testing.
2. `crates/vee-editor/src/config.rs` & `runtime/config.toml`:
   - Add `clipboard: String` to `EditorConfig` and `EditorOverrides` (`[editor]`), defaulting to `"unnamedplus"` (matching `~/.configs/configs/nvim/lua/configs/options.lua`).
   - Add `EditorConfig::uses_system_clipboard(&self) -> bool`.
3. `crates/vee-editor/src/editor.rs`:
   - Hold `clipboard: Arc<dyn ClipboardBackend>` on `Editor` (`SystemClipboard` in production, `MemoryClipboard` in tests, with `Editor::with_clipboard` setter for testing).
   - Route all yank/delete/paste/visual-paste/yank-path register operations through `register_write_yank`, `register_write_delete`, and `register_read` so `y`/`d`/`c`/`p`/`P` seamlessly sync with the OS clipboard when `clipboard = "unnamedplus"`, and `"+y`/`"+p`/`"*y`/`"*p` always use the OS clipboard.
   - Support `:set clipboard=unnamedplus` / `:set clipboard=` in Ex commands.
4. Add unit and E2E tests verifying `y` writes to system clipboard, `p`/`P` reads external OS clipboard text immediately, linewise preservation on `yy` + `p`, and `clipboard = "none"` isolating unnamed register while `"+y`/`"+p` still uses system clipboard.
