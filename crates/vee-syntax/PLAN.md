# Plan: Complete Tree-sitter Highlighting & Neovim Color Fidelity

1. In `crates/vee-syntax/src/lib.rs`:
   - Preserve full hierarchical `nvim-treesitter` capture names (e.g. `variable.parameter`, `variable.member`, `variable.builtin`, `function.macro`, `function.builtin`, `keyword.import`, `keyword.directive`, `string.escape`, `type.builtin`, `constant.builtin`, `comment.todo`, `markup.*`, `diff.*`) in `intern_capture` instead of collapsing everything to the root segment.
   - Resolve overlapping Tree-sitter captures in `highlights_in_range` into strictly sorted, non-overlapping spans following `nvim-treesitter` precedence (later pattern wins on equal byte ranges; inner/nested captures override enclosing captures like `@string.escape` inside `@string`).
2. In `runtime/themes/gruvbox.toml` and `crates/vee-ui/src/theme.rs`:
   - Map all modern `nvim-treesitter` capture scopes (`variable.member`, `keyword.import`, `string.escape`, `function.macro`, `comment.todo/note/warning/error`, `markup.*`, etc.) to their Gruvbox colors and add Helix-compatible fallbacks in `Theme::style_for_capture`.
3. Add unit tests verifying that Rust/Python/JS code highlights functions, macros, parameters, struct fields, escape sequences, types, constants, and keywords with distinct colors instead of collapsing to `@variable`.
