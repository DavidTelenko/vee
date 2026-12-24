# Plan: Implement `=` Auto-Indent Motion

## Goal
Implement Neovim's `=` auto-indent operator in Normal (`==`, `=G`, `gg=G`, `=ip`, `=af`, `=5j`, etc.) and Visual (`=`) modes.

## Changes
- `crates/vee-editor/src/editor.rs`:
  - Add `Operator::AutoIndent`.
  - Bind `=` in Normal mode to start `Pending::Operator { op: Operator::AutoIndent, op_count }`, `==` in operator-pending mode to auto-indent `count` lines, and `=` in Visual mode to auto-indent selected lines.
  - Implement `apply_auto_indent_line_ranges(&mut self, line_ranges: Vec<(usize, usize)>)` reusing `crate::autopairs::detect_indent_unit`, computing target indent depth from preceding context and unquoted/uncommented bracket & block balance (`{`/`}`/`(`/`)`/`[`/`]`, `else`/`elif`/`end`/`catch`, Python/YAML `:`, Lua/Bash `do`/`then`), clearing whitespace-only blank lines, applying in a single undoable transaction, and placing cursors on first non-blank char of the first indented line.
  - Pin `==`, `gg=G`, `=ip`, and Visual `=` in unit tests.
