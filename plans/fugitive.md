# Refactor Fugitive plugin

Closely follow reference implementation in `/home/david/.local/share/nvim/lazy/vim-fugitive/`.

Currently fugitive has a lot of problems, I constantly go back and forth to adjust countless problems.

Let's reimplement fugitive support with this in mind:

- [ ] If not yet done implement special buffer types. Make it possible to assign special keybindings and traits only for special buffers.
- [ ] Each fugitive buffer is this special buffer it has overlay on top of current keybindings overriding them contextually, but respecting defaults if possible.
- [ ] When commit message or any other "interactive" git prompts are opened, they're just a regular buffers which I can close, save and so on. For example commit should be closed after I issue `:x`.
- [ ] Show command output in split below, when the command is done if there's no error code it should automatically close, this should provide cleaner commiting and pushing experience.

## Testing

Cover fugitive plugin with thorough tests.

Try to port vim tests from vim-fugitive in order to replicate proper feature parity.
