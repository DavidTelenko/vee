# Plan: Soften Finder Selected Background & Fix Icon Background Rendering

1. In `runtime/themes/gruvbox.toml` and `runtime/themes/default.toml`:
   - Soften `ui.finder.selected` background from `dark1` (`#3c3836`) to `dark0_hard` (`#1d2021`) so selected finder entries have a subtle, less intense highlight on pure black.
2. In `crates/vee-ui/src/viewport.rs`:
   - Render both the Nerd Font devicon cell and its immediately following padding space with the same `icon_style` (matching `st.bg`, `bold: false`) in Finder results (and matching `theme.normal.bg` in Oil) so `Surface::flush` never emits `Attribute::Reset` between an icon glyph and its space, fixing icon background seams in terminals like Kitty.
3. Update unit tests in `vee-ui` to assert the icon and its adjacent space share the exact same style and selected row background.
