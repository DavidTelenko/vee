# Plan: Visual Mode Ranges (`'<,'>`) and Explicit Line Ranges for `:sort` and `:s`

## Goal
Support pressing `:` from any Visual mode (`v`, `V`, `<C-v>`) to pre-fill `'<,'>` in the Ex command line, and parse Vim-style line ranges (`'<,'>`, `%`, `3,10`, `.,$`, `.,+2`, `2,$-1`, etc.) for both `:sort` and `:s` (operating on whole touched lines like Vim/Neovim), including live regex preview highlighting scoped to the target range.

## Changes
1. **`crates/vee-editor/src/editor.rs`**:
   - Add `last_visual_line_range: HashMap<BufferId, (usize, usize)>` on `Editor` (cleaned up in `purge_buffer_metadata`) and `Editor::record_visual_marks()`.
   - Record visual marks on Visual `:` (pre-filling `'<,'>` and entering `Mode::Command(CmdKind::Ex)`), Visual `q:` (pre-filling `'<,'>` in command window), and Visual `Esc` so `'<,'>` also works from Normal mode.
   - Add `ExRangeSpec` / `ExLineAddrSpec` / `split_ex_range` (handling `%`, single addresses, comma/semicolon spans, `'<`, `'>`, `.`, `$`, line numbers, and `+N`/`-N` offsets) and `Editor::resolve_ex_range`.
   - Upgrade `SubstituteSpec` + `parse_substitute_cmd`, `update_substitute_preview`, and `execute_substitute` to resolve any `ExRangeSpec` (defaulting to current line when omitted) and highlight/replace only within the resolved whole-line range.
   - Update `execute_ex_command` to pass parsed ranges into `:sort`/`:sort!` (defaulting to whole buffer when omitted), keep `:%bd` working, and allow bare range/address jumps.
   - Add unit & E2E tests pinning visual `v`/`V`/`<C-v>` `:` prefill, live preview scoping, `:'<,'>sort` / `:'<,'>sort! iu`, `:'<,'>s/pat/rep/g`, explicit ranges (`:2,4sort`, `:2,4s/...`, `:%sort`, `:.,$sort`, `:.,+1s/...`), reusing `'<,'>` after `Esc`, `E20` when unset, and range-prefixed Tab completion (`:'<,'>so<Tab>`).
2. **`crates/vee-editor/src/fugitive.rs`**:
   - Strip leading Ex range prefix (`'<,'>`, `%`, `3,10`, etc.) in `update_cmdline_suggestions_inner` and preserve it in `cycle_cmdline_suggestion` so range-prefixed commands auto-complete seamlessly.
