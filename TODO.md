# TODO

## Requirements

- Add yourself as coauthor to all commits
- For each of these tasks implement small local PLAN.md, after you've finished commit the change.
- Go methodically from one to another, don't try to mix and match tasks.
- Benchmark changes and measure performance against helix.
- My configs for neovim are in `~/.configs/configs/nvim/` all plugins that I reference have configs there.
- Source code for plugins is in `/home/david/.local/share/nvim/lazy/` don't modify but feel free to peruse anything there as reference.

## Tasks

- [x] Add custom keybinding support for fugitive screen to run custom commands. Add templating system there, for example if I press `X` it should paste `Git reset <commit>^` into the command. Also implement the fugitive git command passthrough with auto-suggestions. I have custom aliases which I want to invoke from :Git, for example `:Git auto-commit` or `:Git stack`.
- [ ] Implement special type of popups "on cursor". For example preview hunk, and LSP hover should be displayed on cursor and if I move it the buffer should be gone. Also add syntax highlighting for lsp hover. If I press `K` binding twice it should get inside the lsp hover buffer so I can use regular vim motions to navigate.
