# Plan: Fix `hide_cmdline` Default and Behavior

1. In `crates/vee-editor/src/config.rs`:
   - Change `EditorConfig::default().hide_cmdline` from `false` to `true` (matching `runtime/config.toml` and Neovim `zen.lua` `cmdheight = 0`), so `hide_cmdline` actually takes effect out of the box when running without a custom `~/.config/vee/config.toml`.
2. In `crates/vee-editor/src/editor.rs`:
   - Update `e2e_hide_cmdline_replaces_lualine_on_colon` to verify `EditorConfig::default().hide_cmdline == true` without manually overriding it, plus verify `:set nohide_cmdline` / `:set hide_cmdline` toggle the dedicated bottom command-line row.
