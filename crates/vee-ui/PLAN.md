# Plan: Display Hidden Files and Directories in Grey (oil.nvim parity)

1. In `runtime/themes/gruvbox.toml` and `runtime/themes/default.toml`:
   - Add `"ui.hidden" = { fg = "gray" }` (`#928374`) in `gruvbox.toml` (matching `oil.nvim`'s `OilHidden -> Comment` -> Gruvbox gray; `gruvbox-transparent` inherits it automatically).
   - Add `"ui.hidden" = { fg = "comment" }` (`#565f89`) in `default.toml`.
2. In `crates/vee-ui/src/theme.rs`:
   - Add `pub hidden: Style` to `Theme`, resolved from `"ui.hidden"` (falling back to `"comment"`, then `#928374`).
3. In `crates/vee-ui/src/viewport.rs`:
   - Track `is_hidden: bool` (`name.starts_with('.')`) in `OilLineInfo` / `parse_oil_display_line`.
   - Render hidden Oil files and directories (including `../`, `.git/`, `.gitignore`, etc.) using `theme.hidden`, while keeping directory/file devicons colored identically to `oil.nvim` (`OilDirIcon` -> `theme.directory.fg`, file devicons -> `dev_icon.color`).
4. Add unit tests in `crates/vee-ui/src/viewport.rs` and `crates/vee-ui/src/theme.rs` verifying hidden files, hidden directories, `../`, and theme overrides.
