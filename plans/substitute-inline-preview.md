# Plan: Live Inline Replacement Preview for `:s` Command

## Goal
While typing a substitute command (`:s/pat/rep`, `:%s/pat/rep`, `:'<,'>s/pat/rep`, `:3,10s/pat/rep`, etc.), preview the actual replacement text directly in-place inside the highlighted words in the buffer (like Neovim's `inccommand=nosplit`) without mutating the buffer until `<Enter>`.

## Design

### 1. `vee-core` (`crates/vee-core/src/motion.rs`)
- Extract `compile_substitute_regex(pattern, opts)` shared by `substitute_regex` and the new `substitute_preview_spans`.
- Add `pub fn substitute_preview_spans(text: &str, base_char: usize, pattern: &str, replacement: &str, opts: SearchOptions) -> Result<Vec<(usize, usize, String)>, String>`:
  - Uses `re.captures_iter(text)` + `caps.expand(&norm_rep, &mut expanded)` so capture group backreferences (`$1`..`$9`, `\1`..`\9`, `${name}`) and escapes (`\n`, `\t`, `\\`) preview identically to `execute_substitute`.
  - Tracks running `(byte_off, char_off)` in O(N) time and returns sorted, non-overlapping `(start_char, end_char, replacement_text)` spans in buffer char coordinates.

### 2. `vee-ui` (`crates/vee-ui/src/viewport.rs`, `crates/vee-ui/src/lib.rs`)
- Add `pub struct SubstitutePreview { pub start_char: usize, pub end_char: usize, pub replacement: String }` and `pub substitute_previews: Vec<SubstitutePreview>` on `ViewportOptions` (default empty).
- In `render_buffer_in_rect` (only when `is_focused && !opts.substitute_previews.is_empty()`):
  - Binary-search `substitute_previews` for spans intersecting `[line_start_char, line_visible_end_char]`.
  - Fast path when no previews touch the current line (zero extra overhead).
  - When previews touch the line:
    - Emit each preview's expanded replacement characters styled with `theme.statusline_mode_visual` directly in place of `[start_char, end_char)` (rendering `\n` inside replacement as `↵` so line numbering stays aligned).
    - Support shorter, longer, empty (deletion), zero-width (`^`, `$`), and multi-line-spanning matches, while keeping syntax highlighting, visual selection, diagnostics, wrapping, and horizontal scrolling accurate for surrounding text.

### 3. `vee-editor` (`editor/mod.rs`, `editor/command.rs`, `editor/render.rs`, `editor/multicursor.rs`)
- Add `pub substitute_previews: Vec<SubstitutePreview>` to `Editor` and `clear_search_preview(&mut self)` helper to clear both `incsearch_matches` and `substitute_previews` in one place.
- Track `has_flags_delim: bool` in `SubstituteSpec` (`segments.len() >= 3`):
  - `:%s/foo` (`replacement: None`) and `:%s/foo/` (`replacement: Some("")`, `has_flags_delim: false`, e.g. `<leader>rr` prefill): highlight original matches via `incsearch_matches` without hiding them.
  - `:%s/foo/bar` (non-empty replacement) or `:%s/foo//` (`has_flags_delim: true`, explicit deletion): populate `substitute_previews` via `motion::substitute_preview_spans` (also deriving `incsearch_matches` in a single pass!).
- Pass `self.substitute_previews.clone()` into `ViewportOptions` in `editor/render.rs` when in `Mode::Command(CmdKind::Ex)`.

### 4. Tests & Bookkeeping
- Unit tests in `vee-core` for `substitute_preview_spans` (backreferences, empty replacement, zero-width, case flags).
- Unit tests in `vee-ui` verifying `render_buffer_in_rect` renders inline replacements (shorter, longer, empty deletion, zero-width, wrapped lines, unfocused split isolation).
- E2E rendering tests in `vee-editor` verifying live `:s`, `:%s`, `:'<,'>s`, capture groups (`\1`), `<leader>rr`, deletion `:%s/foo//`, `<Esc>` restore, and `<Enter>` commit.
- Move completed item from `TODO.md` to `HISTORY.md` and commit.
