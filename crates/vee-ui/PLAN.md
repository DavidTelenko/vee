# Plan: Display Folders Using Theme Directory Color (Gruvbox Green)

1. In `runtime/themes/gruvbox.toml` and `runtime/themes/default.toml`:
   - Add `"ui.directory" = { fg = "bright_green", modifiers = ["bold"] }` (`#b8bb26`) in `gruvbox.toml` (matching `gruvbox.nvim`'s `Directory = { link = "GruvboxGreenBold" }`; `gruvbox-transparent` inherits it automatically).
   - Add `"ui.directory" = { fg = "blue", modifiers = ["bold"] }` in `default.toml`.
2. In `crates/vee-ui/src/theme.rs`:
   - Add `pub directory: Style` to `Theme`, resolved from `"ui.directory"` (fallback `"directory"`, then `git_add.bold()`).
3. In `crates/vee-ui/src/icons.rs`:
   - Update `DIR_COLOR` default constant to Gruvbox bright green (`#b8bb26`).
4. In `crates/vee-ui/src/viewport.rs`:
   - Render Oil directory names using `theme.directory` and Oil/Finder folder icons using `theme.directory.fg` instead of hardcoded `icons::DIR_COLOR`.
5. Update/add unit tests in `vee-ui` verifying Gruvbox folders use `#b8bb26` bold and respect theme overrides.
