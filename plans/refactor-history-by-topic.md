# Plan: Refactor `HISTORY.md` by Topic

## Goal
Reorganize `HISTORY.md` from a flat `# TODO` task list into topic-based sections matching the structure of `TODO.md` (`Platform health`, `Core`, `Editor`, `LSP`, `Treesitter`, `Completions`, `Fuzzy finder`, `Statusline`, `Git integration`, `Oil`, `Plugins & UI`), preserving every completed item.

## Changes
- `HISTORY.md`: Replace header and flat list with `# History` and topic subsections, categorizing every existing `[x]` item.
- `TODO.md`: Remove the completed `[!] feat: refactor HISTORY...` item.
