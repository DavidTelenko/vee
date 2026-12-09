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

- [ ] cmp: Implement support for inline code completions replicate https://github.com/hrsh7th/nvim-cmp plugin. Implement similar completion source based config. There should be built-in sources - lsp, paths (real path completions), local buffer words. Sources should be ranked based on buffer the completion is currently showed in and where it is relevant.
- [x] oil: Ensure that oil does not create any files, directories and symlinks that already exist and not tries to create duplicate files and reports it right away.
- [x] oil: Ensure that you cannot enter buffer of a file which is not yet created.
- [x] oil: When in multicursor or visual mode disable h and l as open close and fallback to default motions.
- [ ] oil: Add built-in support for archive perusal and actions. We need to be able to open archive to look inside, unpack and archive.
- [x] fugitive: `X` does not reset commit under cursor in fugitive view.
- [ ] editor: Last line in file displays ~ even though there's text.
- [ ] multicursor: Implement multicursor motion - g^A. When on line with number each next line gets incremented by one.
- [ ] Add ability to run terminal commands with `!<command>` command.
- [ ] Add support for direct keycode inputs instead of char based. The idea is to be able to use editor on any language layout and never have to map keys from one language to antother. For commands just interpret the keycode and use whatever english letter would've been.
