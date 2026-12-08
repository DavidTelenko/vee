# Plan: Fix Missing Markdown Syntax Highlights (Injections + Markup Scopes)

1. In `crates/vee-syntax/src/lib.rs`:
   - Add lazy `injections_query: OnceLock<Option<Query>>` to `LanguageGrammar`, compiled from `nvim-treesitter`'s `<lang>/injections.scm`.
   - Add reusable `inj_parser: Parser` and `inj_cursor: QueryCursor` to `SyntaxState`.
   - Run viewport-scoped Tree-sitter injections in `SyntaxState::highlights_in_range(...)`:
     - Support `@injection.language` captures (with common fenced-code aliases such as `rs`/`py`/`js`/`ts`/`sh`/`yml`/`md`) and `(#set! injection.language "...")` directives.
     - Support `(#offset! @injection.content sr sc er ec)` (for YAML/TOML frontmatter).
     - Parse injected ranges zero-copy directly from `&Rope` via `Parser::set_included_ranges` so `markdown_inline` (bold, italic, strikethrough, inline code, links) and fenced code blocks (`rust`, `bash`, `lua`, etc.) are highlighted with exact document byte offsets and merged into `resolve_overlapping_spans`.
   - Preserve distinct `markup.*` sub-captures in `intern_capture` (`markup.heading.1`..`6`, `markup.strikethrough`, `markup.quote`, `markup.link.label`, `markup.link.url`, `markup.raw.block`, `markup.list.checked`, `markup.list.unchecked`).
2. In `crates/vee-core/src/buffer.rs`:
   - Detect `.mdx` as `"markdown"` alongside `.md` and `.markdown`.
3. In `runtime/themes/gruvbox.toml` and `runtime/themes/default.toml`:
   - Add theme styles for all `markup.*` scopes (`markup.italic`, `markup.strikethrough`, `markup.quote`, `markup.link.label`, `markup.link.url`, `markup.raw.block`, `markup.list.checked`, `markup.list.unchecked`).
4. Add unit tests verifying full Markdown highlighting (headings, bold, italic, strikethrough, inline code, links, blockquotes, task lists, YAML frontmatter, and fenced code blocks) and Gruvbox theme style resolution.
