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
- Do not over inflate the codebase, try to be smart and reuse code, introduce relevant abstractions.

## Tasks

- [ ] Ensure backspace in insert mode removes the whole block of spaces if they're treated as "tab".
- [ ] In git `s` means stage, however I have hop binding which starts from `s` prefix, this is a collision and it behaves weird. Same can be said about surround keybindings `c` means change surround, but in fugitive it means commit prefix. In order to fix this we need to have contextual keybindings, if the buffer sets some keybinding for specific context it should take precedence, implement it as a general feature and try to refactor places where this is repeated.
- [ ] Add `]o` and `[o` motions, to add empty line below the current line from normal mode.
- [ ] Add action and keybinding for showing detailed error in floating popup (`<leader>e` in nvim).
- [ ] Add extended command mode, when you press `q:` it opens new split buffer below where you can enter your command using the full force of motions, then run it by saving the buffer.
- [ ] Add simple navigation in regular command buffer similar to insert mode navigation.
