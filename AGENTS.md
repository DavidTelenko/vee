# Requirements

- Add yourself as coauthor to all commits
- When I say "grill-me" anywhere it means ask me as much questions as necessary to understand the task better.
- For each task implement small local PLAN.md, after you've finished commit the change.
- Go methodically from one task to another, don't try to mix and match tasks.
- Benchmark changes and measure performance against helix.
- My configs for neovim are in `~/.configs/configs/nvim/` all plugins that I reference have configs there.
- Source code for plugins is in `/home/david/.local/share/nvim/lazy/` or in `%userprofile%/AppData/local/nvim-data` don't modify but feel free to peruse anything there as reference.
- Prioritize bug resolution over feature implementation.
- Ensure that no new bugs are introduced, test and pin behavior.
- Do not over inflate the codebase, be smart and reuse code, introduce relevant abstractions.
- Treat warnings as errors

## When you're done

- Move item that is done from TODO into HISTORY (do this only when relevant).
- Run `cargo install --path .`.
- Send notification via `notify -i <agent> <summary> [body]` with really succinct status using the current agent's own icon (e.g., `claude` for Claude, `antigravity` for Antigravity, etc.).
