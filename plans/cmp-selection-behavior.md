# Plan: `cmp` Selection Behavior (`<Down>` Instant Insert & `<Tab>` First Completion)

## Goal
Align `cmp` completion selection with `nvim-cmp`'s `completeopt = 'menu,menuone,noinsert'` + `SelectBehavior.Insert` + `<Tab>` confirm (`select = true`):
- When the completion popup opens, no item is selected yet (`selected: Option<usize> = None`).
- Pressing `<Down>` / `<A-j>` / `<C-n>` (or `<Up>` / `<A-k>` / `<C-p>`) moves selection to the item landed on (`None -> Some(0)` for Down, `None -> Some(len - 1)` for Up, cycling thereafter) and **immediately inserts** that completion into the buffer (replacing the previously active prefix or previously previewed completion).
- Pressing `<Tab>` (or `<C-y>`) inserts the **first completion** (`items[0]`) when nothing is selected, or confirms the already-inserted item when `selected` is `Some(idx)` (applying callable autopairs `()` or re-triggering directory path completion), and closes the popup.
- Pressing `<CR>` when an item is selected confirms it and closes the popup; when nothing is selected, dismisses the popup and inserts a newline normally.
- Pressing `<C-e>` aborts completion and restores the original prefix if a candidate had been inserted via `<Down>`/`<Up>`.

## Changes
1. **`crates/vee-ui/src/viewport.rs`**:
   - Change `Overlay::Completion.selected` from `usize` to `Option<usize>`.
   - When `selected` is `None`, render `scroll = 0` with no row highlighted as `float_selected`.
2. **`crates/vee-editor/src/cmp.rs`**:
   - Update `CmpState` to track:
     - `selected: Option<usize>` (starts as `None`)
     - `prefix: String` (original typed prefix before any `<Down>`/`<Up>` insertion)
     - `active_len: usize` (number of chars currently before cursor belonging to the completion slot; initialized to `prefix.chars().count()` and updated to `item.insert_text.chars().count()` on each `<Down>`/`<Up>`).
3. **`crates/vee-editor/src/editor.rs`**:
   - Add `replace_cmp_text(&mut self, replace_len: usize, text: &str)` helper and `finish_cmp_confirm(&mut self, item: &CompletionItem)` (autopairs `()` + directory path re-trigger).
   - Update Insert-mode `cmp` key handler for `<Down>`/`<Up>`/`<Tab>`/`<CR>`/`<C-y>`/`<C-e>`.
4. **Tests**:
   - Update `vee-ui` cmp overlay test for `selected: Some(1)` and also test `selected: None`.
   - Add comprehensive e2e test in `vee-editor` verifying:
     - Initial popup has `selected == None` and buffer unchanged.
     - `<Down>` lands on item 0 and immediately inserts it into the buffer.
     - Second `<Down>` lands on item 1 and immediately replaces item 0 with item 1.
     - `<Up>` returns to item 0 and replaces item 1 with item 0.
     - `<C-e>` restores the original typed prefix.
     - `<Tab>` on fresh popup (`selected == None`) inserts the first completion and closes the popup.
     - `<Tab>` after `<Down>` confirms without double-inserting and closes the popup.
