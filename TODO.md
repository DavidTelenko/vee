# TODO

- [ ] feat: Add CLI arguments, version (with semver + latest commit hash on alpha) grill-me.
- [ ] feat: Add ability to delete buffer (`:bd`).
- [ ] fugitive: after COMMIT_EDITMSG is closed and commit is successful delete this buffer.
- [ ] oil: ensure that new file (copy or move target) is always highlighted as a "new" entry. I would suggest editing the icon style and similar style to what you did when creating new directory, grill-me.
- [ ] feat: implement meta schema for configurations, each configuration should be self documented via the schema and user should get lsp errors in case they type wrong key or value.
- [ ] feat: add ability to set filetype (set ft=) of a file without explicit extension, add option to persist this per file settings.
- [ ] feat: add highlight to regex find and replace (%s/foo/bar).
- [ ] feat: ensure that treesitter buffer highlighting works on all buffers where applicable. grill-me
- [ ] fix: ensure no virtual text bleeds into real buffer values, I got some weird bug once when the text of an error ended up in the file itself.
