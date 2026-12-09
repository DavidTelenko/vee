# TODO

## Requirements

- Add yourself as coauthor to all commits
- For each of these tasks implement small local PLAN.md, after you've finished commit the change.
- Go methodically from one to another, don't try to mix and match tasks.
- Benchmark changes and measure performance against helix.
- My configs for neovim are in `~/.configs/configs/nvim/` all plugins that I reference have configs there.
- Source code for plugins is in `/home/david/.local/share/nvim/lazy/` don't modify but feel free to peruse anything there as reference.
- Prioritize bug resolution over feature implementation.
- Ensure that no new bugs are introduced, test and pin behavior.
- Do not over inflate the codebase, try to be smart and reuse code, introduce relevant abstractions to reuse code.

## Tasks

- [x] oil: ensure that if the file that is being created has the same name you report the error on `:w` in the same window where file opartions are displayed and abort the whole operation until the issue is resolved.
- [ ] fugitive: discard file on `X` does not work. I think it collides with reset mapping in config.toml.
- [ ] hop: it offsets all symbols in the browser.
- [ ] implement autopairs plugin like in neovim, add additional feature, when you press enter in brackets or in treesitter block context automatically insert relevant spacer (spaces or tabs depending on the current file formatting)
- [ ] when in non-english keyboard layout, echo english keys by keycode in the command line
