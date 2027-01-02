# Plan: Search Result Count in Lualine (`<curr>/<total>`) & `:nosh` / `:nosearch`

## Goal
1. Display the current and total search match count (`<curr>/<total>`) in lualine once a search is confirmed (`/<pat><CR>`, `?<pat><CR>`, `*`, `#`, `n`, `N`), and keep matching ranges highlighted in the buffer until cleared (hlsearch-style).
2. Implement `:nosh` and `:nosearch` Ex commands to clear active search results (highlights, pattern, and lualine indicator) and pop all search-pushed entries from the jump stack (`jumplist`) while keeping the cursor at its current position.

## Design
1. **`vee-ui` (`viewport.rs`, `lualine.rs`) & Configs (`defaults/config/plugins.toml`, local `config/plugins.toml`)**:
   - Add `pub search_count: Option<(usize, usize)>` to `ViewportOptions`.
   - Add `"searchcount"` component to `lualine.rs` rendering ` {curr}/{total} ` (bold accent color on dark backgrounds, shared with `"count"`), hidden when `None` or `total == 0`, plus fallback statusline support in `render_statusline`.
   - Enable `"searchcount"` in `section_x` in `LualineOptions::default()`, `defaults/config/plugins.toml`, and local `%APPDATA%/vee/config/plugins.toml`.
2. **`vee-editor` (`editor/mod.rs`, `editor/buffers.rs`, `editor/command.rs`, `editor/render.rs`, `features/git/fugitive.rs`)**:
   - Add `pub search_active: bool`, `ActiveSearchCache` (keyed by `(buffer_id, buffer_version, pattern, ignorecase, smartcase)`), and `jumplist_is_search: Vec<bool>` (in lockstep with `jumplist` across `record_jump`, `jump_back`, `purge_buffer_metadata`, `close_all_buffers`).
   - Extract shared `search_matches_for_pattern` (handling linked-buffer header filtering) and `ensure_active_search_matches` so repeated `n`/`N` and `render()` frames reuse cached matches in O(1) and compute `<curr>/<total>` via O(log M) `partition_point`.
   - In `search_next`: compute/validate matches before recording a jump, activate `search_active = true`, and record the jump via `record_current_search_jump` (`is_search = true`).
   - In `render.rs`: expose `opts.search_count` when `search_active` and not in `/`/`?` prompt mode, and append viewport-sliced (`O(log M)`) active search matches to `highlight_ranges` when not showing live incsearch/substitute previews.
   - Add `:nosh` / `:nosearch` to `execute_ex_command` and `EX_COMMANDS` completion table, calling `clear_search_and_pop_jumps` to clear search state/highlights/lualine indicator and strip search-pushed entries from `jumplist` while adjusting `jump_index` and leaving the cursor untouched.
3. **Verification**:
   - Add unit tests in `vee-ui` (`lualine.rs`) for `"searchcount"` rendering and hiding.
   - Add E2E tests in `vee-editor` (`command_and_search.rs`) covering `/<CR>`, `?<CR>`, `*`, `#`, `n`/`N` wrap-around, live edits invalidating cache, persistent buffer highlights, `:nosh` and `:nosearch` clearing highlights/lualine and popping only search-pushed jumplist entries while preserving cursor position and non-search jumps, and `:nosh`/`:nosearch` Ex completions.
   - Run `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, benchmarks, and `cargo install --path .`.
