# Plan: Toggleable Autotag Feature

## Goal
Implement an `[autotag]` feature toggleable in config (`[autotag].enabled`) and at runtime (`:set [no]autotag` / `:set autotag!`) that automatically inserts matching closing tags when typing `>` in tag-based languages (`html`, `xml`, `svg`, `tsx`, `jsx`, and configurable `filetypes`).

## Changes
1. **`crates/vee-editor/src/config.rs`** & **`examples/config/config/plugins.toml`**:
   - Add `AutotagConfig { enabled: bool, filetypes: Vec<String> }` (`[autotag]`) to `EditorConfig` with `AutotagConfig::applies_to(lang, path)` matching both normalized language IDs and raw file extensions (so `.svg` matches `"svg"` and `.jsx` matches `"jsx"` without enabling plain `.js`).
   - Document `[autotag]` in `examples/config/config/plugins.toml`.
2. **`crates/vee-editor/src/autopairs.rs`**:
   - Add `plan_autotag_close(rope, cursors, is_html, allow_jsx_fragment, in_string_or_comment)` scanning backward safely across attributes/quotes/braces to extract the opening tag name (or JSX fragment `<>`), guarding against self-closing `/>`, HTML5 void tags, `=>`/`->`/`-->`/`?>`/`]]>`, comparisons, TypeScript generics (`useState<T>`), strings/comments, and duplicate immediate closing tags.
   - Extend `plan_enter` so pressing `<CR>` directly between `>| </` (`<div>|</div>`) expands cleanly to 3 indented lines.
   - Add unit tests covering HTML, XML/SVG, TSX/JSX, JSX fragments, void tags, self-closing, generics, arrows, attributes, and multi-cursor.
3. **`crates/vee-editor/src/editor.rs`** & **`crates/vee-editor/src/fugitive.rs`**:
   - Add `Editor::autotag_active()` and invoke `plan_autotag_close` on `'>'` in Insert mode (falling back to `autopairs` / plain insert when not closing a tag).
   - Add `:set autotag` / `:set noautotag` / `:set autotag!` and register them in `SET_OPTIONS`.
   - Add E2E test pinning HTML, XML, SVG, TSX, JSX, Rust (no-op), settings toggle (`enabled = false` and `:set noautotag` / `:set autotag!`), HTML void tags, TSX generics/arrows, and smart Enter between tags.
