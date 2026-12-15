# TODO

- [x] fugitive: After COMMIT_EDITMSG is closed and commit is successful delete this buffer.
- [x] oil: Ensure that new file (copy or move target) is always highlighted as a "new" entry. I would suggest editing the icon style and similar style to what you did when creating new directory, grill-me.
- [x] feat: Add highlight to regex find and replace (%s/foo/bar).
- [x] feat: Add ability to delete (close) buffer (`:bd`).
- [x] feat: Ensure that search by buffer aligns icons and numbers properly.
- [x] feat: add ability to set filetype (vim's `set ft=`) to a file.

- [ ] feat: Implement `:wa` (write all) command. If lsp or user changed a lot of files we need to be able to save all of them.
- [ ] fix: In oil buffer I cannot delete empty lines in insert mode with backspace.
- [ ] feat: Add CLI arguments, version (with semver + latest commit hash on alpha) grill-me.
- [ ] feat: implement meta schema for configurations, each configuration should be self documented via the schema and user should get lsp errors in case they type wrong key or value.
- [ ] feat: ensure that treesitter buffer highlighting works on all buffers where applicable. grill-me
- [ ] fix: ensure no virtual text bleeds into real buffer values, I got some weird bug once when the text of an error ended up in the file itself. grill-me
