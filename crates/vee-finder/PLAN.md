# Plan: Add Regex (and Fuzzy) Grep Mode to FFF Live Grep

1. In `crates/vee-finder/src/lib.rs`:
   - Add `FinderGrepMode { Plain, Regex, Fuzzy }` with `.cycle()` (`Plain -> Regex -> Fuzzy -> Plain`) and `.label()`.
   - Add `FffEngine::live_grep_with_mode(&self, query_str, mode, limit) -> (Vec<PickerItem>, Option<String>)` passing `fff_search::GrepMode` in `GrepSearchOptions` and returning `regex_fallback_error` (mirroring `fff.nvim`).
2. In `crates/vee-editor/src/editor.rs`:
   - Track `grep_mode: FinderGrepMode` and `grep_regex_error: Option<String>` in `FinderSession`.
   - Bind `<S-Tab>` (`KeyCode::BackTab`) in `handle_finder_key` (matching `fff.nvim`'s `cycle_grep_modes = '<S-Tab>'`) to cycle grep modes in LiveGrep and refresh results.
   - Display active grep mode (and any regex fallback error) in the LiveGrep overlay title.
3. Add unit tests in `vee-finder` and `vee-editor` verifying regex matching, invalid-regex fallback, and `<S-Tab>` cycling.
