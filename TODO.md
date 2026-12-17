# TODO

- [ ] fix: ^o and ^i does not properly jump to previous jump location (for example when I got to definition of some variable when I press ^o I don't land to the place from where I jumped). Implement proper jump stack for this, so we have a buffer stack iterable with alt+o/i and jump stack iterable with ^o/i.
- [ ] refactor: ensure _none of the keybindings_ are hardcoded in editor source code, it only reads config and maps them from there. Config should be the only source of truth. Defaults should be provided in bundeled "default" config, so instead of `examples/config` we get a clean defaults.
- [ ] refactor: editor.rs file is extremely large, refactor it with modular architecture in mind.
- [ ] chore: ensure git pre-commit hook is used.
- [ ] fix: tsc lsp does not work properly, ensure LSP works for all supported languages. `:LspInfo` does not display anything.
- [ ] refactor: remove capitalized and multiword commands (e.g LspInfo), every command should follow (<command> or <category> <command> or if applicable <category> <command> <subcommand...>)
- [ ] feat: add `.env` special handling it should receive same highlighting as `sh` files.
- [ ] perf: on really large one liner files performance is kind of poor. We should treat one line as buffer with virtual wrapping for rendering and highlighting.
- [ ] feat: add half_page_up and half_page_down keybindings for buffers that are one giant wrapped line.
- [ ] chore: implement proper Makefile instead of maintaining several `scripts/`.
- [ ] feat: ensure that we can list treesitter parsers to install in config, change the semantics of `languages` in treesitter.toml config file from "allowlist" to this rules: if the language is present in the list and not present in directory it will be installed automatically upon `vee` load, if the language is not listed in `languages` and is present in the directory it should be used. Document this in the config and modify my `~/.configs/configs/vee/config/treesitter.toml` to include all langugages from my `nvim` treesitter config.

- [ ] feat(oil): Add image renedring support. This should be a separate nifty module. This feature should be impelmented only for terminals that support image rendering.
- [ ] feat: Add CLI arguments, version (with semver + latest commit hash on alpha) grill-me.
- [ ] feat: implement meta schema for configurations, each configuration should be self documented via the schema and user should get lsp errors in case they type wrong key or value.
- [ ] feat: ensure that treesitter buffer highlighting works on all buffers where applicable. grill-me
- [ ] fix: ensure no virtual text bleeds into real buffer values, I got some weird bug once when the text of an error ended up in the file itself. grill-me
