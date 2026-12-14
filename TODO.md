# TODO

- [x] fix: If the buffer was closed, then git push of the file opened in buffer, git sign still lingers until I manually reload the buffer with `:w` or `:e`.
- [x] fix: Implement W12: Warning: File "<file>" has changed and the buffer was changed in Vim as well
      See ":help W12" for more info.
- [x] fix: When git status is "changed" on the last line of the file it shows `~` instead of git sign.
- [x] fix: Don't let user close the editor before modified buffers are saved.
- [ ] fix: In markdown when I press enter after `:` it should not add tab.
- [ ] feat: add support for all devicons of languages currently supported by https://github.com/nvim-tree/nvim-web-devicons
- [ ] feat: implement refactor features for lsps that support it, rename, extract, inline.
- [ ] feat: Ensure backspace in insert mode removes the whole block of spaces if they're treated as "tab".
- [ ] feat: Add `]o` and `[o` motions, to add empty line below the current line from normal mode.
- [ ] feat: Add action and keybinding for showing detailed error in floating popup (`<leader>e` in nvim).
- [ ] feat: Add extended command mode, when you press `q:` it opens new split buffer below where you can enter your command using the full force of motions, then run it by saving the buffer.
- [ ] feat: Add simple navigation in regular command buffer similar to insert mode navigation.
- [ ] feat: Add auto-save option, add configuration for it.
- [ ] feat: undo is really cumbersome, every time I enter one letter it is a single operation, so to undo an insert operation I need to hold undo keybind for every letter entered. I think better approach would be to follow neovim's example and record each insert operation as single "get-in" "get-out" cycle, please review nvim's `:help` to get more info about it.
- [ ] feat: add `zz` motion and add option to center when scrolling with `half_page_up` / `half_page_down`
- [ ] feat: add `gcc` motion to comment current line
