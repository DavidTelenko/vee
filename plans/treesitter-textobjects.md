# Plan: Treesitter Text Objects & `dsf`

## Goal
Implement full Treesitter text objects matching `~/.configs/configs/nvim/lua/plugins/core/treesitter.lua` plus `dsf` (delete surrounding function call):
- Select (`o`, `x`): `af`/`if` (function), `ac`/`ic` (class), `aa`/`ia` (parameter), `ab`/`ib` (block, with paren fallback when no TS block) with `lookahead = true`.
- Move (`n`, `v`, `x`, `o`): `]f`/`[f`/`]F`/`[F`, `]c`/`[c`/`]C`/`[C`, `]a`/`[a`/`]A`/`[A`, `]b`/`[b`/`]B`/`[B` (recording jumplist entries).
- Swap (`n`): `<leader>Sa`/`<leader>SA`, `<leader>Sf`/`<leader>SF`, `<leader>Sc`/`<leader>SC`, `<leader>Sb`/`<leader>SB`.
- Surround delete: `dsf` deletes surrounding function call (`foo(arg)` -> `arg`).

## Changes
- `crates/vee-core/src/surround.rs`: Add `'f'` function-call surround finder (`find_function_call_pair`) so `dsf` / `csf` work cleanly.
- `crates/vee-syntax/src/manager.rs`: Try `nvim-treesitter-textobjects` `main/runtime/queries/{lang}/textobjects.scm` before `master/queries/{lang}/textobjects.scm`.
- `crates/vee-syntax/src/lib.rs`:
  - Add `collect_text_object_ranges(rope, registry, capture_name)` combining `textobjects.scm` queries with built-in AST node fallback (`function`, `class`, `parameter`, `block`).
  - Update `text_object_at` to support `lookahead = true` and `expand_from`.
  - Add `text_object_jump_target` and `text_object_swap_pair`.
- `crates/vee-editor/src/editor.rs` & `crates/vee-editor/src/keymap.rs`:
  - Wire `ab`/`ib` in `resolve_text_object_range` (TS block with paren fallback).
  - Wire `]` / `[` textobject moves (`f`/`F`, `c`/`C`, `a`/`A`, `b`/`B`) in Normal and Visual modes.
  - Add `SwapTextObjectNext`/`SwapTextObjectPrev` actions and default `<leader>S{a,A,f,F,c,C,b,B}` bindings.
  - Add unit tests pinning `dsf`, `daf`/`dif`/`dab`/`dib`/`daa`/`dia`, `]f`/`[f`/`]F`/`[F`, and swap.
