# TODO

## Spell

- [ ] feat(spell): implement full parity with cspell native config `https://raw.githubusercontent.com/streetsidesoftware/cspell/main/cspell.schema.json`. The idea is to be able to use vee-spell as a drop in replacement with same behavior. Ensure comments like `cspell:ignore` are also fully supported.

## Platform

- [ ] feat: All `info` popups from commands should be able to receive vim motions, and should follow wrap settings.

## LSP

- [ ] fix(lsp): emmet language server does not seem to work as expected, it should expand the tag, instead it just prints it.

## Fuzzy finder

## Treesitter

- [ ] fix(treesitter): ensure colors from treesitter match neovim's colors. Sometimes colors are different sometimes they are completely missing (e.g python module import). This probably happens due to incorrect interpretation of treesitter query or color palette mapping.

- [ ] feat(treesitter): ensure that treesitter buffer highlighting works on all buffers where applicable. grill-me

## Git integration

## Oil

## Platform health

- [ ] chore: implement proper justfile for the project instead of maintaining several `scripts/`.

## Term

- [ ] feat: implement thin terminal emulation layer similar to neovim. Use libghostty for everything, don't invent the wheel. `:term` command opens new special buffer (similar to oil/quickfix/linked). In settings we can setup which cli to use (by default use loginshell). In this special buffer implement a different approach to neovim's, instead of having an immutable buffer editable in insert mode only up to prompt, implement "prompt range", the prompt range is essentially a normal vee buffer where you can enter whatever you want, use the full power of motions, cmp and lsp. Upon entering a normal mode (ensure no autosave options apply to this buffer) and issuing `:w` it will simply "paste" the whole buffer as command into the cli interpreter. Then the result will be displayed normally and new prompt range is opened. When exiting into normal mode, make sure we can navigate the whole scrollback not only the "prompt range", but when in insert mode we can edit only prompt range contents, every newline in the end of prompt range expands it further (by default prompt range is one line). Also ensure that <esc> works in prompt range, however if the cli launched an interactive tui application <esc> should behave normally within it. The big and complicated idea here is not to limit ourselves to specific command line interpreters, applications like opencode, agy, ttyper, node, python, lua, bash, nushell, all have the concept of input ("give me characters"), "prompt range" is the concept applicable to all such input concepts.

## Editor

- [ ] feat(editor): markdown code blocks should be treated properly on the system level each code block is it's own context with folds, motions, lsp, formatter. This feature should be implemented with caution and not focus only on markdown there's a lot of situations where we can write language in language, so the recursion limit should be set to reasonable amount (for now 2 levels of nesting is definitely enough). Ensure something like `=` action or `vaf` works correctly within code blocks. Ensure folding `za` works in codeblocks as well.
- [ ] fix(editor): ensure `x` action behaves similarly to `d` in terms of coping deleted character into the buffer.
- [ ] fix(editor): `half_page_up/down` does not center on each scroll, emulate behavior of my neovim config, the idea is for it to scroll half a page and then center right away.
- [ ] feat(editor): add option to center the screen on each `]` / `[` motion and on `}` / `{`.
- [ ] feat(editor): add `half_page_up/down` keybindings for buffers that are one giant wrapped line.

- [ ] fix(editor): ensure no virtual text bleeds into real buffer values, I got some weird bug once when the text of an error ended up in the file itself. grill-me
- [ ] fix(editor): ensure the history of the buffer never gets mangled.

## Core

- [ ] feat(core): Add CLI arguments, version (with semver + latest commit hash on alpha) grill-me.
- [ ] feat(core): implement meta schema for configurations, each configuration should be self documented via the schema and user should get lsp errors in case they type wrong key or value.
