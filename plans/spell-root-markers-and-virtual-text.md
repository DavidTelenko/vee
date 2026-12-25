# Plan: `vee-spell` Root-Marker Gating & Neovim-Compatible `virtual_text`

## Goals

1. **`vee-spell` activation options (`[spell]`):**
   - `require_root_markers: bool` (default `false`): when `true`, only attach `vee-spell` to buffers that either match `always_enabled_filetypes` or have one of `root_markers` in an ancestor directory of the buffer or workspace root.
   - `root_markers: Vec<String>`: defaults to the full set of standard CSpell config filenames (`.cSpell.json`, `.cspell.json`, `.cspell.yaml`, `.cspell.yml`, `cSpell.json`, `cspell.config.{cjs,js,json,mjs,toml,yaml,yml}`, `cspell.{json,yaml,yml}`), matching Neovim's `helpers/root_markers.lua`.
   - `always_enabled_filetypes: Vec<String>` (default `[]`): filetypes (e.g. `["markdown"]`) that always attach `vee-spell` even when `require_root_markers = true` and no root marker is present.
   - Gate `vee-spell` attachment in `Editor::resolved_servers_for_buffer` using `SpellConfig::should_attach_to_buffer`.

2. **Diagnostic `virtual_text` options (`[editor]` / `[editor.virtual_text]` / `[virtual_text]`):**
   - Map Neovim's `vim.diagnostic.config({ virtual_text = ... })` options:
     - Boolean shorthand (`virtual_text = true | false`) or table:
       - `enabled: bool` (default `true`)
       - `current_line: bool` (default `false`): only render inline virtual diagnostic text on the cursor's current line
       - `prefix: String` (default `"■"`): prefix drawn before the diagnostic message
       - `spacing: usize` (default `2`): spaces between end of line and virtual text
       - `severity: Option<String>` (default `None`): optional minimum severity (`"error"` | `"warn"` | `"warning"` | `"info"` | `"hint"`)
       - `source: VirtualTextSource` (default `Never`): `"never"` / `false`, `"always"` / `true`, or `"if_many"`
   - Add `VirtualTextOptions` / `VirtualTextSource` to `vee-ui` (`ViewportOptions`) and respect them in `render_buffer_in_rect` (picking highest-severity matching diagnostic per line).

3. **Config sync & verification:**
   - Document the new options in `examples/config/config.toml` and `examples/config/config/spell.toml`.
   - Update `~/.configs/configs/vee/config.toml` and `~/.configs/configs/vee/config/spell.toml` to match `~/.configs/configs/nvim/` (`require_root_markers = true`, `always_enabled_filetypes = ["markdown"]`, `severity = "info"`, `[editor.virtual_text] current_line = true`).
   - Add unit tests in `vee-editor` and `vee-ui`, run `cargo test`, `cargo clippy` (warnings as errors), and `cargo install --path .`.
