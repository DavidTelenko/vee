# Oil Plugin Changes

Closely follow reference implementation in `/home/david/.local/share/nvim/lazy/oil.nvim/`.

Do the thorough review of the current oil implementation, it has a lot of gotchas right now ensure it is aligned with nvim plugin one to one.

- [x] When deleting entry and pasting it in different buffer it should _move the file_ of that entry into the directory of a buffer, when coping entry and pasting it in different buffer it should _copy the file_ of that entry in the directory of a buffer.
- [x] There's a bug when moving file from a directory to different directory right now which causes the new file to become the copy of the directory above.
- [x] For new entries that is just entered into the buffer but not yet created with `:w` it should highlight the entry distinctivly and add signcolumn state icon.
- [ ] Ensure that cursor behavior in oil buffers are exactly the same as in normal buffers.

## Testing

Cover oil functionality with thorough tests, copying, deleting, moving files is highly sensistive so we should be very careful.

Try to port lua tests from oil.nvim in order to replicate proper feature parity.
