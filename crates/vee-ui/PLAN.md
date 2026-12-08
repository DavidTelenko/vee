# Plan: Display Finder Results Bottom-to-Top (Configurable)

1. In `crates/vee-ui/src/viewport.rs`:
   - Add `ResultsOrder { BottomToTop, TopToBottom }` (default `BottomToTop`) with `ResultsOrder::parse(&str)` and re-export from `vee-ui`.
   - Add `results_order: ResultsOrder` to `FinderLayout`.
   - In `render_overlay` for `Overlay::Finder`, compute `row_y` from the bottom of the results box upward (`res_y + res_h - 2 - i`) when `ResultsOrder::BottomToTop`, and top-down (`res_y + 1 + i`) when `ResultsOrder::TopToBottom`.
2. In `crates/vee-editor/src/config.rs`, `crates/vee-editor/src/editor.rs`, and `runtime/config.toml`:
   - Add `results_order = "bottom_to_top"` (`"bottom_to_top"` | `"top_to_bottom"`) to `[finder]`.
   - In `handle_finder_key`, align `Up`/`Ctrl-p`/`Ctrl-k` and `Down`/`Ctrl-n`/`Ctrl-j` visual movement with `results_order` so `Up` always moves visually upward and `Down` always moves visually downward.
3. Add unit tests verifying bottom-to-top and top-to-bottom row placement.
