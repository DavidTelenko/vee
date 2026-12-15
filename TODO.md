# TODO

- [x] fix: `gm` motion can match a matching character inside string, ensure that we can leverage treesitter for such use cases (e.g when I select `{` on the last line of the editor.rs, it jumps to string `}`)

- [ ] feat: Add CLI arguments, version (with semver + latest commit hash on alpha) grill-me.
- [ ] feat: implement meta schema for configurations, each configuration should be self documented via the schema and user should get lsp errors in case they type wrong key or value.
- [ ] feat: ensure that treesitter buffer highlighting works on all buffers where applicable. grill-me
- [ ] fix: ensure no virtual text bleeds into real buffer values, I got some weird bug once when the text of an error ended up in the file itself. grill-me
