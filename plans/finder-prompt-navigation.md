# Plan: Fuzzy Finder Prompt Navigation

## Goal
Give the fuzzy finder prompt the same cursor-aware single-line navigation and editing as command entry (`:` / `/` / `?`), plus a visible terminal cursor positioned accurately inside the prompt box:
- Cursor movement: `<Left>`, `<Right>`, `<Home>`, `<End>`, `<C-a>`, `<C-e>`, `<C-Left>`, `<C-Right>`, `<A-h>`, `<A-l>`, `<A-b>`, `<A-w>`, `<A-Left>`, `<A-Right>` (plus `<A-j>` / `<A-k>` for result list navigation matching insert/cmp).
- Cursor-aware editing: character insertion and bracketed paste at the cursor, `<Backspace>` (delete char before cursor without closing finder when empty), `<Delete>` (delete char at cursor), `<C-h>` / `<C-BS>` / `<A-BS>` / `<C-w>` (delete word backward from cursor), `<C-d>` (delete word forward from cursor, preserving uninstall in `TreeSitter`/`Spell` pickers), and `<C-u>` (delete from cursor to start of prompt).
- Cursor-only movement updates `prompt_cursor` in place without re-running or rescheduling fuzzy search / grep.
- Terminal cursor is returned by `render_overlay` / `Editor::render` inside the finder prompt box (with horizontal scrolling when the prompt exceeds available width).

## Changes

### 1. Shared Single-Line Input Helper (`crates/vee-editor/src/editor/command.rs`)
- Introduce `LineInputMut<'a>`, `LineEditKeyOptions`, and `LineEditOutcome` encapsulating all single-line cursor movement and editing operations (reused by `command.rs`, `input.rs` paste, and `finder.rs`, replacing the standalone `delete_last_word_in_string`).
- Keep Neovim/readline word-or-punctuation backward deletion boundaries so `<C-w>` / `<C-h>` / `<C-BS>` / `<A-BS>` behave identically at end-of-line and mid-line across both command entry and finder.

### 2. Finder Session & Input Handling (`crates/vee-editor/src/editor/mod.rs`, `crates/vee-editor/src/features/finder.rs`)
- Add `pub prompt_cursor: usize` to `FinderSession`, initialized to `initial_query.chars().count()` and kept synced with `prompt_buf.cursors` and `Overlay::Finder`.
- Route prompt navigation/editing keys in `handle_finder_key` and atomic insertion in `finder_paste` through `LineInputMut`.
- Preserve finder-specific bindings (`<C-k>`/`<C-p>`/`<Up>`/`<A-k>`, `<C-j>`/`<C-n>`/`<Down>`/`<A-j>`, `<S-Tab>`/`<A-r>`, `<C-q>`, `<C-d>` uninstall in TreeSitter/Spell, `<Esc>`/`<C-c>`/`<C-o>`/`<A-o>`, `<Enter>`).
- Fast-path cursor-only moves (`LineEditOutcome::Moved`) via `sync_finder_prompt_cursor()` without triggering a search.

### 3. Finder Prompt Cursor Rendering (`crates/vee-ui/src/viewport.rs`, `crates/vee-editor/src/editor/render.rs`)
- Add `prompt_cursor: usize` to `Overlay::Finder`.
- Change `render_overlay` to return `Option<(u16, u16)>`: for `Overlay::Finder`, compute exact display width of `prompt_prefix` and `prompt` up to `prompt_cursor`, horizontally scroll when needed to keep the cursor inside the prompt box, and return `Some((cursor_x, prompt_y + 1))`.
- Return `render_overlay(surface, overlay, &self.theme)` from `Editor::render` so the terminal displays the insert cursor at the exact prompt position.

### 4. Tests & Verification
- Add UI rendering tests in `crates/vee-ui/src/viewport.rs` (cursor position for bottom/top prompt, mid-line cursor, Unicode width, and horizontal overflow scrolling).
- Add E2E tests in `crates/vee-editor/src/editor/tests/oil_and_finder.rs` covering all navigation/editing keys, mid-line paste, cursor-only non-re-search invariant, `<C-d>` in normal vs TreeSitter/Spell pickers, and rendered cursor coordinates.
- Run `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `./scripts/bench-vs-helix.sh`, and `cargo install --path .`.
- Move item from `TODO.md` to `HISTORY.md`, commit with co-author, and send notification.
