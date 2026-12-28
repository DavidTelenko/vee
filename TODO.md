# TODO

## High

### Spell

- [ ] feat(spell): implement full parity with cspell native config `https://raw.githubusercontent.com/streetsidesoftware/cspell/main/cspell.schema.json`. The idea is to be able to use vee-spell as a drop in replacement with same behavior. Ensure comments like `cspell:ignore` are also fully supported.

### Platform

- [ ] feat: All `info` popups from commands should be able to receive vim motions, and should follow wrap settings.

### Editor

- [!] fix(editor): after the file is moved or removed I cannot exit the buffer which opened it, with `alt+o` it does not open the parent directory, the proper way of handling this should be to open the new parent directory in which the file was moved and pwd if current file was deleted.
- [ ] feat(editor): for the sign column use prettier devicons for errors, warnings, infos and so on (please check out the nvim config).
- [!] fix(editor): when fold is present and I try to use `o` action to insert the line below the fold, it starts inserting within the fold. We need to ensure that actions produce effects as if the contents within the block is not in the buffer treating fold as a single line.
- [!] feat(editor): implement toggle all folds.
- [ ] feat(editor): The biggest problem right now is markdown code blocks they should be treated properly on the system level each code block is it's own context with folds, motions, lsp, formatter. This feature should be implemented with caution and not focus only on markdown there's a lot of situations where we can write language in language, so the recursion limit should be set to reasonable amount (for now 2 levels of nesting is definitely enough). Ensure something like `=` action or `vaf` works correctly within code blocks. Ensure folding `za` works in codeblocks as well.
- [ ] feat(editor): ensure the `<count><motion>` works for every motion (currently does not work with compound motions `^w+`/`alt+o`). This should not just be "go through every motion and fix it" it should be deliberate architectural review and platform level feature + test, this is how vim works in it's core. Add a visual indicator to pressed `<count>` in lualine.
- [ ] fix(editor): ensure `x` action behaves similarly to `d` in terms of coping deleted character into the buffer.

### LSP

- [!] feat(lsp): add autocomplete-able parameter for `:lsp restart <lsp>`. Since we can have multiple LSPs for a buffer we should be able to select which to restart. Also add `:lsp stop <lsp>` and `:lsp start <lsp>`.
- [ ] fix(lsp): emmet language server does not seem to work as expected, it should expand the tag, instead it just prints it.

### Fuzzy finder

- [!] fix(fuzzy finder): pasting into fuzzy finder buffer is not instant, it inserts as if character by character.
- [!] perf(fuzzy finder): when entering into the search in fuzzy finder files in directory with a lot of files input field is laggy, make sure the input field is not tied to results, and you can enter quickly, make sure the search is debounced.

### Treesitter

- [ ] feat(editor/treesitter): add special file handling, files with special names should receive highlighting of specified languages. For example `.env` file should receive same highlighting as `sh` files.

- [ ] fix(treesitter): ensure colors from treesitter match neovim's colors. Sometimes colors are different sometimes they are completely missing (e.g python module import). This probably happens due to incorrect interpretation of treesitter query or color palette mapping.

### Git integration

### Oil

## Medium

### Platform health

- [ ] chore: implement proper justfile for the project instead of maintaining several `scripts/`.

### Editor

- [ ] perf(editor): on really large one liner files performance is poor. We should treat one line as buffer with virtual wrapping for rendering and highlighting.
- [ ] fix(editor): `half_page_up/down` does not center on each scroll, emulate behavior of my neovim config, the idea is for it to scroll half a page and then center right away.
- [ ] feat(editor): add option to center the screen on each `]` / `[` motion and on `}` / `{`.
- [ ] feat(editor): add `half_page_up/down` keybindings for buffers that are one giant wrapped line.

## Low / Needs triage

### Oil

### Core

- [ ] feat(core): Add CLI arguments, version (with semver + latest commit hash on alpha) grill-me.
- [!] feat(core): Add ability to pass filename or directory name to the parameters, add ability to pipe stdio (mimic nvim). By default piped input does not require the buffer to be saved, but with flag it'll notify user about it (the fact that input is not saved).
- [ ] feat(core): implement meta schema for configurations, each configuration should be self documented via the schema and user should get lsp errors in case they type wrong key or value.

### Treesitter

- [ ] feat(treesitter): ensure that treesitter buffer highlighting works on all buffers where applicable. grill-me

### Editor

- [ ] fix(editor): ensure no virtual text bleeds into real buffer values, I got some weird bug once when the text of an error ended up in the file itself. grill-me
