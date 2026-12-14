# Refactor plan

Currently the project follows the route of:

- Make it work
- Make it right
- Make it fast

We were aiming at performance from day one but the code got really messy.

## The task

We need to make it right.

### Stage 1

- Refactor to digestible atomic modules.
- Proper modular atomic architecture: no files over 1-2k lines.
- Separate files into modules intelligently.
- Simplify: if something is too complicated bring this up, we don't need to refactor the codebase over and over again, if some feature requires insane crutches we need to implement it properly, or in super rare cases just drop it.

### Stage 2

- Set `neovim` as baseline. We need to use it's `:help` and implement base editor as close as possible. Use neovim's test suite, and run it against this editor, we need to ensure all motions and all behavior is mapped one to one.
- Benchmark against helix and neovim, ensure it beats performance.
- Implement native LSP and TreeSitter support. This goes a little bit against the neovim baseline, but this is industry standard so having native API for it is way better than implementing it as a plugin.

### Stage 3

- Finalize and cross reference against baseline lua implementations the functionality of currently supported "neovim plugins" in this project as native features.

The idea for this stage is to ensure that all neovim plugins that are implemented as native features, are covered with same unit tests as their lua / vimscript counterparts. We need to provide same baseline functionality and pin the behavior against the plugin.

## General guidelines

- Configurable by default: all user provided actions should be possible to set via config.toml, eliminate hardcoded values as much as possible and ensure that we can provide dynamic experience based on the user needs.
- All options should be exposed in config.toml. No hardcoded keybindings only action names, no hardcoded colors only color tokens and config mapping.

## Next steps

- We need to build a digestible roadmap. Review hot spots and add them to comprehensive todo.
- If anything seems like a question worth asking raise this and grill me as much as possible.

## Agent

This task should be run with higher resoning capabilities and effort. (Opus or Carbon + high)
