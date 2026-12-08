# TODO

## Requirements

- Add yourself as coauthor to all commits
- For each of these tasks implement small local PLAN.md, after you've finished commit the change.
- Go methodically from one to another, don't try to mix and match tasks.
- Benchmark changes and measure performance against helix.
- My configs for neovim are in ~/.configs/configs/nvim/ all plugins that I reference have configs there.
- Source code for plugins is in /home/david/.local/share/nvim/lazy/ don't modify but feel free to peruse anything there as reference.

## Tasks

- [x] In finder results display filenames with devicons. Also modify "pointer symbol" to neat circle.
- [x] Display finder results bottom to top (configurable).
- [x] Show git status in finder results.
- [x] Hide line numbers in finder results (configurable).
- [x] Newline in the end of the file seems to be displayed incorrectly, it's absent, however is still displayed.
- [x] When lines are wrapped, let hjkl navigate in wrapped lines as if I go to the next wrapped line, not to the next real line.
- [x] Add treesitter queries as submodule from nvim-treesitter. https://github.com/nvim-treesitter/nvim-treesitter/tree/main/runtime/queries.
- [x] Treesitter highlights is not complete, in neovim it's way better (way more colors).
- [x] Add support to show invisible symbols replicate, my config, and add toml config for symbols.
- [x] Add option to clear empty symbols at the end of the line (configurable).
- [x] Add highlight on yank (configurable).
- [x] Display search results as you type not only on enter.
- [x] Add option to hide command line and when `:` is pressed just replace lualine.
- [x] All buffers should follow same logic if they open you can press alt+o to get to the previous one, so maintain a history for all of them and let switch between all of them like this - remember the first rule "Everything is a buffer"
- [x] After dap (delete around paragraph) the cursor is invisible sometimes.
- [x] In zen mode hide invisible symbol highlight. Show only when it's off.
- [x] Remove current treesitter hand maintained queries and use nvim-treesitter queries. Compile parsers and use them. I want support for all languages that are supported in my neovim config. Add config entry for treesitter languages.
- [x] Fix jk movement the cursor must stay in the same column instead of resetting to 0.
- [x] Count motion action is broken. It does not work properly for all actions for example I cannot `10p` to paste 10 times.
- [x] Implement nvim-surround functionality, add keybindings configuration and follow my neovim configs to setup for me.
- [x] Add highlight for cs binding for nvim-surround implementation.
- [x] `hop` stopped working after nvim-surround was implemented I guess it's keybinding conflict.
- [x] Display folders with green gruvbox theme color (use theme colors for it).
- [x] fix hide_cmdline, it does not seem to work.
- [x] Not all hightlights for markdown seem to work.
- [x] Display hidden directories and hidden files in grey. (Similar to oil)
- [x] Implement lsp configuration in config.toml. Let user provide the path to lsp binary. In my case piggy back off of mason plugin.
- [x] Implement window splits. Use same keybindings as in my config and default vim keys. Open undotree in vertical split on the left, open git fugitive window on top split.
- [x] Implement which key functionality, show guides for each key as they are typed https://github.com/folke/which-key.nvim/tree/main.
- [x] Implement system clipboard and add it as an option to config.toml. In my config set to use system clipboard so I can `p` from and `y` to it right away.
- [x] Ensure that fugitive buffer is reloaded after I push, also optimize the UX, benchmark the speed and add push indicator. When I open file from fugitive it should replace the buffer below, not add new one.
- [x] Improve undotree UI, right now it displays everything as new branch, it should display history linearly and only when there's a branch show it like this.
- [x] Add a small delay for which-key window to open.
- [x] Report errors over git status in sign column. Also make sure signs and code have at least one empty column between (currently I think it's enough to left align all signs).
- [x] Implement `J` action from base vim.
- [x] Ensure that wrapped content is always a full word when possible, don't split in the middle of the word.
- [x] Fix error reporting for lsp, when I save the file and the error is fixed it should not continue reporting it.
- [x] Preserve history (compress if possible).
- [x] Implement proper format on save and provide configuration for formatters per language similar to how lsp right now is configured.
- [x] Implement quick list (https://github.com/cbochs/grapple.nvim plugin). Save this list per branch, check out local plugin code before implementing.
- [x] Add custom keybinding support for fugitive screen to run custom commands. Add templating system there, for example if I press `X` it should paste `Git reset <commit>^` into the command. Also implement the fugitive git command passthrough with auto-suggestions. I have custom aliases which I want to invoke from :Git, for example `:Git auto-commit` or `:Git stack`.
- [x] Implement special type of popups "on cursor". For example preview hunk, and LSP hover should be displayed on cursor and if I move it the buffer should be gone. Also add syntax highlighting for lsp hover. If I press `K` binding twice it should get inside the lsp hover buffer so I can use regular vim motions to navigate.
- [x] Assign git icon to fugitive buffer
- [x] Measure performance of LSP hover, optimize to tens of millisecond / nanosecond response times.
- [x] Optimize formatting logic, let buffer be response while formatting is happening.
- [x] Implement case insensitive and regex search.
- [x] Add restart command.
- [x] Add command autocompletion.
- [x] Sometimes text from buffers lingers (one semicolor). It's rare.
