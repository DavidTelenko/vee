# TODO

## High

- [ ] fix: tsc lsp does not work properly, ensure LSP works for all supported languages. The errors are not reported for tsc, and instead when I hit save with autoformat and blatant issue it reformats the whole file incorrectly.
- [ ] fix: in lualine trim long filenames to ensure that all the widgets are visible at all times.

- [ ] fix: pasting into fuzzy finder buffer is not instant.
- [ ] perf: when entering into the search in fuzzy finder files in directory with a lot of files input field is laggy, make sure the input field is not tied to results, and you can enter quickly, make sure the search is debounced.

- [ ] feat: add special file handling, files with special names should receive highlighting of specified languages. For example `.env` file should receive same highlighting as `sh` files.

- [ ] refactor: editor.rs file is extremely large, refactor it with modular architecture in mind.
- [ ] refactor: ensure _none of the keybindings_ are hardcoded in editor source code, it only reads config and maps them from there. Config should be the only source of truth. Defaults should be provided in bundled "default" config, so instead of `examples/config` we get a clean defaults.

- [ ] feat: implement treesitter text objects: `daf` (delete around function), `dif` (delete inside function), `dsf` (delete surround function), and others from my config (please see treesitter setup for neovim)

- [ ] feat: implement `gx` motion which opens url under cursor. If run on a file this motion should open it as `start` command does. If run on path of a directory it should open default file explorer (just as `start`).

## Medium

- [ ] feat: implement `:new` command which creates new empty buffer.
- [ ] feat: implement folds (z=), fold based on indentation.

- [ ] perf: on really large one liner files performance is poor. We should treat one line as buffer with virtual wrapping for rendering and highlighting.
- [ ] chore: implement proper justfile for the project instead of maintaining several `scripts/`.
- [ ] feat: ensure that we can list treesitter parsers to install in config, change the semantics of `languages` in treesitter.toml config file from "allowlist" to this rules: if the language is present in the list and not present in directory it will be installed automatically upon `vee` load, if the language is not listed in `languages` and is present in the directory it should be used. Document this in the config and modify my `~/.configs/configs/vee/config/treesitter.toml` to include all languages from my `nvim` treesitter config.
- [ ] feat: configure lsp server for cspell, it should be runnable in all buffers.
- [ ] feat: emmet language server does not seem to work as expected, it should expand the tag, instead it just prints it.
- [ ] fix: `half_page_up/down` does not center on each scroll, emulate behavior of my neovim config, the idea is for it to scroll half a page and then center right away.
- [ ] feat: add option to center the screen on each `]` / `[` motion and on `}` / `{`.
- [ ] feat: add `half_page_up/down` keybindings for buffers that are one giant wrapped line.
- [ ] feat: add ability to pass filename to the parameters and pipe stdio (mimic nvim). By default piped input does not require the buffer to be saved, but with flag it'll notify user about it (the fact that input is not saved).

## Low

- [ ] feat(oil): Add image rendering support. This should be a separate nifty module. This feature should be implemented only for terminals that support image rendering.
- [ ] feat: Add CLI arguments, version (with semver + latest commit hash on alpha) grill-me.
- [ ] feat: implement meta schema for configurations, each configuration should be self documented via the schema and user should get lsp errors in case they type wrong key or value.
- [ ] feat: ensure that treesitter buffer highlighting works on all buffers where applicable. grill-me
- [ ] fix: ensure no virtual text bleeds into real buffer values, I got some weird bug once when the text of an error ended up in the file itself. grill-me
