# TODO

- [x] fix: build takes a lot of time on 315/317 (fff-search)
- [ ] feat: Implement `:wa` (write all) command. If lsp or user changed a lot of files we need to be able to save all of them.
- [x] fix: In oil buffer I cannot delete empty lines in insert mode with backspace.
- [ ] feat: when `:<command>` does not exist, notify user about it.

- [ ] feat: Add CLI arguments, version (with semver + latest commit hash on alpha) grill-me.
- [ ] feat: implement meta schema for configurations, each configuration should be self documented via the schema and user should get lsp errors in case they type wrong key or value.
- [ ] feat: ensure that treesitter buffer highlighting works on all buffers where applicable. grill-me
- [ ] fix: ensure no virtual text bleeds into real buffer values, I got some weird bug once when the text of an error ended up in the file itself. grill-me
