# Plan: `nvim-cmp` Style Inline Code Completion Engine

1. Configuration (`crates/vee-editor/src/config.rs` & `runtime/config/plugins.toml`):
   - Add `CmpConfig` and `CmpSourceConfig` (`name`, `group_index`, `priority`, `keyword_length`, `max_item_count`, `enabled`) under `[cmp]` in `config.toml`, with sensible defaults (`lsp`, `path`, `buffer`).
2. Completion Engine (`crates/vee-editor/src/cmp.rs`, exported from `lib.rs`):
   - Implement `CompletionItem`, `CompletionContext`, `CmpState`, and `collect_completions`:
     - **`lsp` source**: queries attached LSP client (`client.completion`) for file buffers.
     - **`path` source**: detects filesystem path prefixes (`./`, `../`, `/`, `~/`, `dir/...`) and completes real directory entries (appending `/` for directories) relative to the active file's parent directory, Oil directory, or workspace root.
     - **`buffer` source**: collects local buffer identifier words (bounded scan for O(1) latency on huge files), ranked by prefix/fuzzy match quality and line proximity to the cursor.
   - Context-aware source ranking:
     - Boosts `path` above `lsp`/`buffer` when typing a filesystem path or inside an Oil buffer.
     - Ranks `lsp` highest in code buffers with an attached LSP client, falling back cleanly to `buffer` in non-LSP/Markdown/GitCommit/Scratch buffers.
     - Deduplicates by label (keeping highest-ranked source) and ranks by `(effective_priority, match_score, label)`.
3. Editor Integration (`crates/vee-editor/src/editor.rs`):
   - Replace `completion_items` tuple with `pub cmp: Option<CmpState>`.
   - Auto-trigger/update inline completions as the user types or backspaces in Insert mode (respecting `cmp.enabled` and `cmp.auto_trigger`), plus manual trigger via `<C-Space>` / `<A-i>`.
   - Support user's `cmp.lua` keybindings when popup is visible: `<Tab>` / `<CR>` confirm (replacing the exact typed prefix length), `<Down>` / `<A-j>` / `<C-n>` next, `<Up>` / `<A-k>` / `<C-p>` prev, `<C-e>` abort.
   - Anchor `Overlay::Completion` to the real rendered cursor `(cx, cy)` in `Editor::render` instead of hardcoded `(10, 5)`.
4. Add unit tests in `cmp.rs` and E2E tests in `editor.rs` covering `buffer`, `path`, `lsp` sources, context-aware ranking, prefix replacement on `<Tab>` confirm, and `[cmp]` TOML config parsing.
5. Run workspace tests and Helix benchmark, mark item done in `TODO.md`, and commit with co-author.
