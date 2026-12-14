# Plan: Detailed Diagnostic Floating Popup (`<leader>e`)

## Problem
Diagnostics on the current line are only shown as truncated single-line status messages on `]d`/`[d`; there is no `<leader>e` floating popup to inspect full multi-line errors (Neovim `vim.diagnostic.open_float`).

## Fix
1. **`crates/vee-core/src/buffer.rs` & `crates/vee-lsp/src/lib.rs`**:
   - Add `pub code: Option<String>` to `Diagnostic` and parse string/integer `code` in LSP `publishDiagnostics`.
2. **`crates/vee-editor/src/keymap.rs`, `runtime/config/keymaps.toml`, `crates/vee-editor/src/which_key.rs`**:
   - Add `KeyAction::DiagnosticFloat` (`"diagnostic_float"`), bind `"<leader>e"` in Normal mode, and add which-key hint `"Show diagnostic"`.
3. **`crates/vee-editor/src/editor.rs`**:
   - Add `CursorPopupKind::DiagnosticFloat`.
   - Implement `Editor::show_diagnostic_float()` reusing `open_cursor_popup` / `focus_cursor_popup`:
     - Second press of `<leader>e` while open focuses the popup (matching double-`K` hover).
     - Gathers all diagnostics on the cursor's line sorted by `(severity, col)`.
     - Formats with severity icon (`󰅚`, `󰀪`, `󰋽`, `󰌶`), `[source code]` tag, and word-wrapped message lines (clamped to `min(surface_w - 6, 84)` cols) with `HighlightSpan`s (`diagnostic.error`, `diagnostic.warning`, `diagnostic.info`, `diagnostic.hint`, `comment`).

## Tests
- `e2e_diagnostic_float_popup_and_double_press_focus`: verifies `<leader>e` opens floating popup with sorted diagnostics, source/code metadata, word-wrapped long messages, double-`<leader>e` focus + `<Esc>` dismiss, and empty-line status message.
