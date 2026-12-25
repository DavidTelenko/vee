# Plan: Refactor `editor.rs` into Modular Architecture

## Goal
Break down `crates/vee-editor/src/editor.rs` (~31,968 lines) into cohesive, atomic submodules under `crates/vee-editor/src/editor/` so no single file exceeds ~1,500–2,000 lines, while preserving exact public API and behavior.

## Module Layout
- `editor/mod.rs` — Core types (`Mode`, `Operator`, `Pending`, `VisualKind`, `CmdKind`, session structs, `Editor` struct), `Editor::new`, lifecycle/transaction/notification/status helpers, and submodule declarations.
- `editor/buffers.rs` — Buffer & window management, jump/buffer history, file/image opening, external modification checks, saving, auto-save, formatting, config reload/apply, restart.
- `editor/input.rs` — Key dispatch pipeline, keymap layer resolution, custom keymap lookup, and `KeyAction` execution.
- `editor/normal.rs` — Normal mode key handler, vertical/wrapped scrolling, bracket matching, folds, `gf`/`gx` resolution and URL/path helpers.
- `editor/insert.rs` — Insert/Replace mode handlers, autopairs/autotag integration, inline completion (`cmp`).
- `editor/visual.rs` — Visual mode handler, selection helpers, visual operators/indent/case/paste.
- `editor/operators.rs` — Operator-pending motions, text objects, surround, commenting, indent/auto-indent, registers, paste, line joining.
- `editor/multicursor.rs` — Multicursor creation/navigation/alignment/regex match and number incrementing (`g<C-a>`).
- `editor/command.rs` — Command-line editing, Ex commands, extended command window (`q:`), shell commands, `:sort`, `:s` substitute, incremental search & search navigation.
- `editor/lsp.rs` — LSP client lifecycle, diagnostics, hover cache/highlighting, goto-def, references, symbols, workspace edits, rename, code actions, spell suggestions, cursor popups.
- `editor/oil.rs` — Oil directory browser, archive view/unpack/pack, Oil cursor clamping & navigation.
- `editor/finder.rs` — Fuzzy finder, `fff` engine integration, preview resolution, grep highlighting, quickfix export.
- `editor/quickfix.rs` — Quickfix list buffer, navigation, import/export, magic save, highlights, and undotree panel.
- `editor/git.rs` — Git signs, background git jobs, git editor shim, hunk stage/reset/preview/blame, fugitive status toggle.
- `editor/syntax_spell.rs` — Tree-sitter & spell manager pickers, install/uninstall, async event polling, filetype/syntax initialization.
- `editor/hop_grapple.rs` — Hop motion sessions and Grapple quick-list menu.
- `editor/render.rs` — `Editor::render` composition and viewport/overlay rendering.
- `editor/prompt.rs` — Existing prompt module.
- `editor/tests/` — Split the ~12k-line unit test module into thematic test files with shared helpers in `tests/mod.rs`.

## Verification
- `cargo test --workspace` (ensuring zero regressions; zero warnings with `RUSTFLAGS="-D warnings"`).
- Verify all files in `crates/vee-editor/src/editor/` are concise and well-scoped.
