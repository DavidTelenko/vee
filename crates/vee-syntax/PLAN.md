# Plan: Pull `nvim-treesitter` Queries & Support `; inherits:` Resolution

1. Pull official `nvim-treesitter` queries (`highlights.scm`, `indents.scm`, `locals.scm`) for all bundled languages (`rust`, `python`, `javascript`, `typescript`, `tsx`, `json`, `toml`, `c`, `bash`) plus shared base queries (`ecma`, `jsx`) into `runtime/queries/<lang>/`.
2. Update `scripts/fetch-queries.sh` to include `tsx`, `ecma`, and `jsx` so queries can be refreshed cleanly from `nvim-treesitter/nvim-treesitter`.
3. In `crates/vee-syntax/src/lib.rs`:
   - Embed the `nvim-treesitter` `highlights.scm` files via `include_str!`.
   - Implement `; inherits: ...` directive resolution (for `javascript` -> `ecma,jsx`, `typescript` -> `ecma`, `tsx` -> `typescript,jsx`, etc.).
   - Prefer user override (`~/.config/vee/queries/<lang>/highlights.scm`), then `nvim-treesitter` bundled queries, with safe fallback to crate defaults.
4. Add unit tests verifying all 9 bundled languages compile and highlight cleanly.
