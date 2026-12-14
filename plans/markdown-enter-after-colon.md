# Plan: don't auto-indent after `:` in Markdown

## Problem
`autopairs::line_prefix_opens_block` unconditionally treated a trailing `:` as a block opener
(like Python/YAML), so pressing `<CR>` in Insert mode or `o` in Normal mode after `:` in a
Markdown buffer inserted an extra indentation level.

## Fix
- Pass `language: Option<&str>` to `autopairs::plan_enter` and `line_prefix_opens_block`.
- Do not treat trailing `:` as a block opener when `language == Some("markdown")`.

## Tests
- Unit test in `autopairs::tests`: `:` does not indent in `"markdown"`, still indents in `"python"`.
- E2E test in `editor::tests`: opening a `.md` file and pressing `<CR>` / `o` after `:` preserves
  current indentation without adding a tab/indent unit.
