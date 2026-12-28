# Debounce & Decouple Fuzzy Finder File/Grep Search

## Problem
Typing in `FindFiles` or `LiveGrep` inside a directory with many files ran `fff.find_files()` / `fff.live_grep_with_mode()` synchronously on the UI thread on every single keystroke, coupling the prompt input field directly to search latency and making typing feel laggy.

## Plan
1. Wrap `Editor::fff` in `Option<std::sync::Arc<FffEngine>>` so background search threads can query the thread-safe `fff-search` index without blocking the main loop.
2. Add `FinderSearchResult`, `search_debounce_deadline`, `search_generation`, `search_in_flight`, and `search_rx` to `FinderSession`.
3. Split `update_finder_results` into `apply_finder_results` (syncs buffers + `Overlay::Finder`) and `update_finder_results` (synchronous search + apply).
4. Add `schedule_finder_search`:
   - For `FindFiles` / `LiveGrep`, immediately updates `Overlay::Finder { prompt, .. }` in place so the input field is never blocked by results, increments `search_generation`, and sets a 35ms debounce deadline.
   - For small in-memory pickers, continues filtering synchronously.
5. Add `poll_finder_search` (invoked from `poll_lsp_events` and reflected in `has_pending_async_work`) to dispatch debounced searches on a background thread and apply non-stale results when ready.
6. Flush pending/in-flight searches synchronously on `<Enter>` and `<C-q>` so immediate confirmation always targets the up-to-date query.
7. Add tests verifying instant prompt updates, debounce coalescing, background completion, and immediate `<Enter>` flush.
