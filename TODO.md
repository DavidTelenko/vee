# TODO

## High

### Spell

- [ ] feat(spell): respect all cspell config flavours (yaml, json, dot variants, please see their docs for all supported files). Adjust "add to dictionary" code action so it respects
- [ ] feat(spell): implement full parity with cspell native config `https://raw.githubusercontent.com/streetsidesoftware/cspell/main/cspell.schema.json`. The idea is to be able to use vee-spell as a drop in replacement with same behavior. Ensure comments like `cspell:ignore` are also fully supported.
- [!] feat(spell): Install "starter-pack" default dictionaries when launching editor without it.

### Platform

- [ ] feat: implement log collection for all plugins and core editor. Store logs `~/.local/share/vee` and standard location equivalent for win32. Add config option for log verbosity and in my personal config set log level to `WARNING`. Every message that prints to popup definitely needs to be logged, any error or unexpected thing covered in code branches should be logged in appropriate place.

### Editor

### LSP

- [ ] feat(lsp): add automcompletable parameter for `:lsp restart <lsp>`. Since we can have multiple lsps for a buffer we should be able to select which to restart.
- [ ] fix(lsp): emmet language server does not seem to work as expected, it should expand the tag, instead it just prints it.

### Fuzzy finder

- [ ] fix(fuzzy finder): pasting into fuzzy finder buffer is not instant, it inserts as if character by character.
- [ ] perf(fuzzy finder): when entering into the search in fuzzy finder files in directory with a lot of files input field is laggy, make sure the input field is not tied to results, and you can enter quickly, make sure the search is debounced.

### Treesitter

- [ ] feat(editor/treesitter): add special file handling, files with special names should receive highlighting of specified languages. For example `.env` file should receive same highlighting as `sh` files.

- [ ] fix(treesitter): ensure colors from treesitter match neovim's colors. Sometimes colors are different sometimes they are completely missing (e.g python module import)
- [ ] feat(treesitter): ensure that we can list parsers to install in config, change the semantics of `languages` in treesitter.toml config file from "allowlist" to this rules: if the language is present in the list and not present in directory it will be installed automatically upon `vee` load, if the language is not listed in `languages` and is present in the directory it should be used. Document this in the config and modify my `~/.configs/configs/vee/config/treesitter.toml` to include all languages from my `nvim` treesitter config.

### Git integration

- [ ] feat(fugitive): when I peruse git diff (unstaged changes), I want to be able to visually select and stage the hunk.

### Spell checker

### Oil

## Medium

### Platform health

- [ ] refactor(editor): editor.rs file is extremely large, refactor it with modular architecture in mind.
- [ ] refactor(core): ensure _none of the keybindings_ are hardcoded in editor source code, it only reads config and maps them from there. Config should be the only source of truth. Defaults should be provided in bundled "default" config, so instead of `examples/config` we get a clean defaults. This task also includes proper handling of the whichkey feature, each key must be discoverable automatically by the feature and display actual keys in the popup.
- [ ] chore: implement proper justfile for the project instead of maintaining several `scripts/`.

### Editor

- [ ] perf(editor): on really large one liner files performance is poor. We should treat one line as buffer with virtual wrapping for rendering and highlighting.
- [ ] fix(editor): `half_page_up/down` does not center on each scroll, emulate behavior of my neovim config, the idea is for it to scroll half a page and then center right away.
- [ ] feat(editor): add option to center the screen on each `]` / `[` motion and on `}` / `{`.
- [ ] feat(editor): add `half_page_up/down` keybindings for buffers that are one giant wrapped line.

## Low / Needs triage

### Oil

- [ ] feat(oil): Add image rendering support. This should be a separate nifty module. This feature should be implemented only for terminals that support image rendering.

### Core

- [ ] feat(core): Add CLI arguments, version (with semver + latest commit hash on alpha) grill-me.
- [ ] feat(core): Add ability to pass filename to the parameters and pipe stdio (mimic nvim). By default piped input does not require the buffer to be saved, but with flag it'll notify user about it (the fact that input is not saved).
- [ ] feat(core): implement meta schema for configurations, each configuration should be self documented via the schema and user should get lsp errors in case they type wrong key or value.

### Treesitter

- [ ] feat(treesitter): ensure that treesitter buffer highlighting works on all buffers where applicable. grill-me

### Editor

- [ ] fix(editor): ensure no virtual text bleeds into real buffer values, I got some weird bug once when the text of an error ended up in the file itself. grill-me
