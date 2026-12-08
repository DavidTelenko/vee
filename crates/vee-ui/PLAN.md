# Plan: Hide Command Line & Replace Lualine on `:` (`hide_cmdline`)

1. In `crates/vee-ui/src/viewport.rs` and `crates/vee-ui/src/lualine.rs`:
   - Add `pub hide_cmdline: bool` (default `false`) to `ViewportOptions`.
   - When `opts.hide_cmdline` is `true`:
     - Reclaim the bottom row for the buffer (`text_height = h - 1`).
     - Render lualine/statusline on row `h - 1` when `opts.cmdline.is_none()`.
     - When `opts.cmdline` is `Some(cmd)` (e.g. `:`, `/`, `?`), replace lualine on row `h - 1` with the command line.
2. In `crates/vee-editor/src/config.rs`, `crates/vee-editor/src/editor.rs`, and `runtime/config.toml`:
   - Add `pub hide_cmdline: bool` to `EditorConfig` & `[editor]` (enabled in `runtime/config.toml`).
   - Support `:set cmdheight=0` / `:set cmdheight=1` and `:set hide_cmdline` / `:set nohide_cmdline`.
   - Adjust `text_h` in `Editor::render` to match `hide_cmdline`.
3. Add unit & E2E tests verifying lualine sits on row `h - 1` and is replaced by `:...` when `:` is pressed.
