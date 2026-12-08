# Plan: Show Invisible Symbols (`list` / `listchars`)

1. In `crates/vee-ui/src/viewport.rs`:
   - Add `ListCharsOptions { enabled, space, tab, trail, nbsp }` defaulting to Neovim config (`enabled = true`, `space = '·'`, `tab = '·'`, `trail = '·'`, `nbsp = '+'`) and re-export from `vee-ui`.
   - Add `pub list_chars: ListCharsOptions` to `ViewportOptions`.
   - In `render_buffer`, render spaces, tabs, trailing whitespace, and NBSP using `list_chars` glyphs with muted foreground (`theme.line_nr.fg`) when enabled (skipped in Oil buffers).
2. In `crates/vee-editor/src/config.rs`, `crates/vee-editor/src/editor.rs`, and `runtime/config.toml`:
   - Add `[listchars]` TOML config section (`enabled`, `space`, `tab`, `trail`, `nbsp`).
   - Support `:set list` and `:set nolist` Ex commands.
3. Add unit tests in `vee-ui` verifying `·` and `+` rendering when enabled and standard spaces when disabled.
