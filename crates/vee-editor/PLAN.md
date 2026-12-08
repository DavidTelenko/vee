# Plan: Fix Buffer Navigation (`Alt+o`/`Alt+i`) and In-Buffer Jumplist (`Ctrl+o`/`Ctrl+i`)

1. Add `KeyAction::BufferPrev` and `KeyAction::BufferNext` to `crates/vee-editor/src/keymap.rs`.
2. In `crates/vee-editor/src/editor.rs`:
   - Track dedicated buffer navigation history (`buffer_history: Vec<BufferId>`, `buffer_history_idx: usize`) updated on `switch_buffer`, with `buffer_prev()` (`Alt+o`) and `buffer_next()` (`Alt+i`) navigating cleanly without truncating forward history.
   - Track per-buffer point jumplist (`buffer_jumplists: HashMap<BufferId, (Vec<usize>, usize)>`) for `Ctrl+o` (`jump_back`) and `Ctrl+i` / Normal `Tab` (`jump_forward`).
   - Record in-buffer jump points on `gg`, `G`, search (`/`, `?`, `n`, `N`), `half_page_scroll`, `%`/`gm`, `{`/`}`, hop jump, and LSP goto-definition.
3. Update `runtime/config.toml` (`A-o = "buffer_prev"`, `A-i = "buffer_next"`, `C-o = "jump_backward"`, `C-i = "jump_forward"`).
4. Add an E2E test verifying both `Alt+o`/`Alt+i` multi-buffer navigation and `Ctrl+o`/`Ctrl+i` in-buffer point navigation.
