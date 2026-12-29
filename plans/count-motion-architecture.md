# Plan: Universal Platform-Level `<count><motion>` Architecture

## Problem
Currently, `Editor.count` is accumulated before keymap lookup and each individual `execute_key_action` arm manually remembers (or forgets!) to call `self.take_count()`. As a result:
- Compound/multi-key motions (`3<C-w>+`, `<C-w>3+`, `3<A-o>`, `3<C-o>`, `3]d`, `3]c`, `3]f`, `3]]`, `3<A-d>`, `3u`, `3<C-r>`, `3*`, `3#`, `3<Left>` in multicursor, etc.) ignore `<count>`.
- Unconsumed counts leak in `self.count` and silently corrupt the next unrelated command (even after `<Esc>` or an unbound key!).
- Compound command prefixes like `<C-w>3+` (Vim's post-prefix count) abort the prefix on the digit instead of accumulating the count.

## Architectural Design (Vim Core Model)

### 1. Compiler-Enforced `CountPolicy` on `KeyAction` & `FugitiveAction` (`crates/vee-editor/src/config/keymap.rs`)
Introduce `pub enum CountPolicy` with an **exhaustive** (no wildcard `_ =>`) `count_policy(&self) -> CountPolicy` method on both `KeyAction` and `FugitiveAction` so every existing and future action has an explicit, compiler-checked count contract:
- **`CountPolicy::Repeat`**: The central dispatcher (`run_key_action`) automatically takes the effective count and executes the action `count` times (zero per-action boilerplate). Covers:
  - History & jumps: `JumpBack` (`<A-o>`), `JumpForward` (`<A-i>`), `BufferPrev` (`<C-o>`), `BufferNext` (`<C-i>`)
  - Window splits & sizing: `WindowHeightIncrease` (`<C-w>+`), `WindowHeightDecrease` (`<C-w>-`), `WindowWidthIncrease` (`<C-w>>`), `WindowWidthDecrease` (`<C-w><`), `WindowFocusLeft/Down/Up/Right`, `WindowNext`, `WindowPrev`, `WindowSwap`
  - Undo/Redo & Dot-repeat: `Undo`, `Redo`, `RepeatLastEdit`
  - Search & navigation: `SearchNext`, `SearchPrev`, `NextDiagnostic`, `PrevDiagnostic`, `NextError`, `PrevError`, `NextWarning`, `PrevWarning`, `NextGitHunk`, `PrevGitHunk`, `NextGitHunkOrClass`, `PrevGitHunkOrClass`, `JumpTextObjectNextStart/End`, `JumpTextObjectPrevStart/End`, `SwapTextObjectNext/Prev`, `NextTag`, `PrevTag`, `QuickfixNext`, `QuickfixPrev`, `LinkedNextSection`, `LinkedPrevSection`, `GrappleCycleNext`, `GrappleCyclePrev`
  - Spider & Multicursor step motions: `SpiderW/E/B/Ge`, `MulticursorAddNext/Prev`, `MulticursorSkipNext/Prev`, `MulticursorAddAbove/Below`, `MulticursorPrevPrimary/NextPrimary`
  - Special buffer motions: `OilParent`, `ImageZoomIn`, `ImageZoomOut`, and Fugitive navigation (`NextItem`, `PrevItem`, `NextHunkAutoExpand`, `PrevHunkAutoExpand`, `NextFile`, `PrevFile`, `NextSection`, `PrevSection`)
  - User macro sequences: `KeyAction::Sequence`
- **`CountPolicy::Native`**: Action consumes `self.count` directly for specialized/atomic semantics (single undo step, line-number addressing, single jumplist entry, etc.):
  - Motions: `MoveLeft/Right/Up/Down`, `MoveLeftOrMulticursorPrev`, `MoveRightOrMulticursorNext`, `MoveUpOrMulticursorAbove`, `MoveDownOrMulticursorBelow`, `MoveWord*`, `MoveBigWord*`, `MoveParagraphNext/Prev`, `GotoFirstLine`, `GotoLastLine`, `GotoLineEnd` (`count - 1` lines down in Vim), `HalfPageUp`, `HalfPageDown`, `RepeatFindChar`, `RepeatFindCharReverse`, `SearchWordForward`, `SearchWordBackward`
  - Atomic edits: `DeleteChar`, `DeleteCharBackward`, `DeleteToEol`, `ChangeToEol`, `YankToEol`, `SubstituteLine`, `PasteAfter`, `PasteBefore`, `JoinLines`, `JoinLinesNoSpace`, `ToggleCharCase`, `IncrementNumber`, `DecrementNumber`, `IncrementNumbersSequential`, `DecrementNumbersSequential`, `InsertBlankLineBelow`, `InsertBlankLineAbove`, `VisualIndent`, `VisualOutdent`, `UndoEarlier`, `UndoLater`
  - Central safety invariant: after any `Native` action finishes with `self.pending == Pending::None`, `run_key_action` enforces `self.clear_count()` so counts can never leak.
- **`CountPolicy::PreserveForPending`**: Action transitions into an argument-taking `Pending` or search state (`FindChar*`, `TillChar*`, `ReplaceChar`, `SelectRegister`, `Operator*`, `SearchForward`, `SearchBackward`, `VisualTextObj*`, `Surround*`), preserving `self.count` for the pending handler.
- **`CountPolicy::Discard`**: Non-countable modal/UI/toggle actions (`NormalMode`, `OpenOil`, `FindFiles`, `SaveIfModified`, `Quit`, `EnterVisual`, `EnterCommand`, etc.) — dispatcher automatically clears `self.count` before running.

### 2. Centralized Count Lifecycle & Mid-Prefix Compound Counts (`editor/mod.rs`, `editor/input.rs`, `editor/normal.rs`, `editor/visual.rs`)
- Add `pending_prefix_count: Option<usize>` on `Editor` alongside `count: Option<usize>`, plus helpers:
  - `clear_count(&mut self)` — resets both `count` and `pending_prefix_count`
  - `finalize_pending_prefix_count(&mut self)` — multiplies `count * pending_prefix_count` (Vim's `2<C-w>3+` -> `6`) into `self.count`
  - `take_effective_count(&mut self) -> usize` — finalizes and returns `self.count.take().unwrap_or(1).max(1)`
- Support mid-prefix counts for `<C-w>` compound window commands (`<C-w>3+`, `<C-w>10>`, `2<C-w>3+`) whenever `[prefix..., digit]` has no trie binding (so digit-bound sequences like `<leader>7u` remain untouched).
- Enforce cleanup on every abort path: `<Esc>` in Normal mode (`CountPolicy::Discard`), `<Esc>` mid-prefix (`pending_custom_keys`), unbound key (`LookupResult::NoMatch`), and cancelled `Pending::FindChar` / `Pending::Register` / `Pending::VisualTextObj`.

### 3. Fix Individual `Native` Actions That Previously Ignored Count
- `MoveLeftOrMulticursorPrev` / `MoveRightOrMulticursorNext` / `MoveUpOrMulticursorAbove` / `MoveDownOrMulticursorBelow`: apply `count` in multicursor mode too.
- `HalfPageUp` / `HalfPageDown`: scroll `half * count` lines in a single jump (one jumplist record).
- `SearchWordForward` / `SearchWordBackward`: search word under cursor and step `count` times.
- `GotoLineEnd` (`$`): in non-insert mode with `count > 1`, move down `count - 1` lines before jumping to EOL (standard Vim `$`).

### 4. Platform-Level Tests
- Exhaustive policy test in `keymap.rs` verifying `count_policy()` invariants across representative `KeyAction` and `FugitiveAction` categories.
- Comprehensive E2E test suite in `vee-editor` testing:
  - Compound window motions: `3<C-w>+`, `<C-w>3+`, `2<C-w>3+`, `3<C-w>-`, `3<C-w>>`, `3<C-w><`, `2<C-w>w`
  - Cross-buffer jump & buffer history: `3<A-o>`, `2<A-i>`, `3<C-o>`, `2<C-i>`
  - Undo/redo, search, word-search, half-page scroll, diagnostics, linked sections, quickfix, oil parent, macros (`Sequence`), spider motions, multicursor cycling, register + count (`3"ap`), visual mode counts (`v3w`, `v2}`), operator counts (`2d3w`), and no-leak invariants (`3<Esc>j`, `3<unbound>j`, `3f<Esc>j`, `<C-w>3<Esc>j`).
- Move completed item from `TODO.md` to `HISTORY.md` and commit.
