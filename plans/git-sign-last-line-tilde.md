# Plan: Render git signs with Neovim gitsigns symbols

## Goal
Match `~/.configs/configs/nvim/lua/plugins/core/git.lua` (`gitsigns.nvim`) by rendering symbolic git signs instead of vertical bars (`│`):
- `Added` -> `'+'` (`theme.git_add`)
- `Modified` -> `'~'` (`theme.git_change`)
- `Deleted` -> `'_'` (`theme.git_delete`)
- `TopDeleted` -> `'‾'` (`theme.git_delete`)
- `ChangeDelete` -> `'~'` (`theme.git_change`)

## Tests
- `vee-ui`: `signcolumn_renders_nvim_git_sign_symbols` pins all five `GitSignKind` symbols and colors as well as the distinct EOF `'~'` (`theme.line_nr`).
