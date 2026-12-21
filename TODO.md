# TODO

- [ ] fix: fuzzy finder in large (e.g `~`) directories freak out (that does not happen in nvim). It shows mojibake (don't try to preview binaries) and loads really slow.
- [ ] fix: ensure that buffers of removed oil entries are removed as well, I should not be able to `alt+o` into the buffer of a dead directory or file.
- [ ] feat: let multiple lsp servers be configured and run at the same time.

- [ ] refactor: ensure _none of the keybindings_ are hardcoded in editor source code, it only reads config and maps them from there. Config should be the only source of truth. Defaults should be provided in bundled "default" config, so instead of `examples/config` we get a clean defaults.
- [ ] refactor: editor.rs file is extremely large, refactor it with modular architecture in mind.
- [ ] chore: ensure git pre-commit hook is used.
- [ ] fix: tsc lsp does not work properly, ensure LSP works for all supported languages. `:LspInfo` does not display anything.
- [ ] refactor: remove capitalized and multiword commands (e.g LspInfo), every command should follow (<command> or <category> <command> or if applicable <category> <command> <subcommand...>)
- [ ] feat: add `.env` special handling it should receive same highlighting as `sh` files.
- [ ] perf: on really large one liner files performance is kind of poor. We should treat one line as buffer with virtual wrapping for rendering and highlighting.
- [ ] chore: implement proper justfile for the project instead of maintaining several `scripts/`.
- [ ] feat: ensure that we can list treesitter parsers to install in config, change the semantics of `languages` in treesitter.toml config file from "allowlist" to this rules: if the language is present in the list and not present in directory it will be installed automatically upon `vee` load, if the language is not listed in `languages` and is present in the directory it should be used. Document this in the config and modify my `~/.configs/configs/vee/config/treesitter.toml` to include all languages from my `nvim` treesitter config.
- [ ] feat: implement `:<number>` command which goes to the line number `<number>`.
- [ ] feat: implement `:sort` command.
- [ ] feat: ensure `:sort` and `:s` work in visual mode. grill-me.
- [ ] fix: `vat` and `vit` (tag motions) does not seem to work. grill-me
- [ ] feat: configure lsp server for cspell, it should be runnable in all buffers.
- [ ] feat: emmet language server does not seem to work as expected, it should expand the tag, instead it just prints it.
- [ ] feat: implement autotag feature toggleable in settings, when it's active it'll automatically close tags for me in languages with tags (html, xml, svg, tsx, jsx).
- [ ] fix: `half_page_up/down` does not center on each scroll, emulate behavior of my neovim config, the idea is for it to scroll half a page and then center right away.
- [ ] feat: add option to center the screen on each `]` / `[` motion and on `}` / `{`.
- [ ] feat: add `half_page_up/down` keybindings for buffers that are one giant wrapped line.
- [ ] fix: prevent oil going to the top from `/` (root). When I press `h` I don't want to land on the `.` after `/` is reached, I just want to stop at `/`.
- [ ] feat: add ability to pass filename to the parameters and pipe stdio (mimic nvim). By default piped input does not require the buffer to be saved, but with flag it'll notify user about it (the fact that input is not saved).

- [ ] feat(oil): Add image rendering support. This should be a separate nifty module. This feature should be implemented only for terminals that support image rendering.
- [ ] feat: Add CLI arguments, version (with semver + latest commit hash on alpha) grill-me.
- [ ] feat: implement meta schema for configurations, each configuration should be self documented via the schema and user should get lsp errors in case they type wrong key or value.
- [ ] feat: ensure that treesitter buffer highlighting works on all buffers where applicable. grill-me
- [ ] fix: ensure no virtual text bleeds into real buffer values, I got some weird bug once when the text of an error ended up in the file itself. grill-me
