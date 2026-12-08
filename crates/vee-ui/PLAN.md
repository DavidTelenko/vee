# Plan: Assign Git Icon to Fugitive Buffers

1. `crates/vee-ui/src/icons.rs` & `crates/vee-ui/src/lib.rs`:
   - Define and export `pub const GIT_ICON: DevIcon = icon('\u{e702}', 0xf5, 0x4d, 0x27);` (Nerd Font Git icon ``, matching `nvim-web-devicons`).
   - Return `GIT_ICON` in `file_icon` for `fugitive://...` buffer names and `.git` extensions, and reuse `GIT_ICON` for `.gitignore`/`.gitattributes`/`.gitmodules`/`.gitconfig`/`.gitkeep`.
2. `crates/vee-ui/src/lualine.rs`:
   - In the `filename` component icon match, explicitly map all Fugitive `BufferKind` variants (`GitStatus`, `GitDiff`, `GitCommit`, `GitBlame`, `GitLog`, `GitObject`, `GitGrep`) to `icons::GIT_ICON`.
3. Tests:
   - Add unit tests in `icons.rs` and `lualine.rs` verifying `GIT_ICON` glyph and color for Fugitive buffers.
