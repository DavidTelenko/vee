use std::borrow::Cow;
use std::collections::HashMap;

use crossterm::style::Color;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
use vee_core::{Buffer, BufferKind, DiagnosticSeverity, DiffLineKind, GitSignKind, HighlightSpan};

use crate::icons;
use crate::lualine::{LualineOptions, render_lualine};
use crate::surface::{BorderStyle, Surface};
use crate::theme::{Style, Theme};

/// Where the finder prompt box is placed relative to the results list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PromptPosition {
    #[default]
    Bottom,
    Top,
}

impl PromptPosition {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "top" => Self::Top,
            _ => Self::Bottom,
        }
    }
}

/// Where the finder preview pane is placed relative to the prompt + results pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PreviewPosition {
    #[default]
    Right,
    Left,
    Top,
    Bottom,
    None,
}

impl PreviewPosition {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "left" => Self::Left,
            "top" => Self::Top,
            "bottom" => Self::Bottom,
            "none" | "off" | "hidden" => Self::None,
            _ => Self::Right,
        }
    }
}

/// Ordering of items inside the finder results box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ResultsOrder {
    #[default]
    BottomToTop,
    TopToBottom,
}

impl ResultsOrder {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "top_to_bottom" | "top-to-bottom" | "top" | "descending" => Self::TopToBottom,
            _ => Self::BottomToTop,
        }
    }
}

/// Configurable layout & appearance for the floating Finder overlay.
/// Defaults: full-screen (1.0 x 1.0), prompt at bottom, preview on right (40%), rounded borders, flex @ 100 cols.
#[derive(Debug, Clone)]
pub struct FinderLayout {
    pub width: f32,
    pub height: f32,
    pub prompt_prefix: String,
    pub pointer: String,
    pub nerd_font: bool,
    pub show_line_numbers: bool,
    pub prompt_position: PromptPosition,
    pub results_order: ResultsOrder,
    pub preview_position: PreviewPosition,
    pub preview_size: f32,
    pub flex_size: u16,
    pub border: BorderStyle,
}

impl Default for FinderLayout {
    fn default() -> Self {
        Self {
            width: 1.0,
            height: 1.0,
            prompt_prefix: "> ".to_string(),
            pointer: String::new(),
            nerd_font: true,
            show_line_numbers: false,
            prompt_position: PromptPosition::Bottom,
            results_order: ResultsOrder::BottomToTop,
            preview_position: PreviewPosition::Right,
            preview_size: 0.4,
            flex_size: 100,
            border: BorderStyle::Rounded,
        }
    }
}

/// Structured grep match metadata for grouped, syntax-highlighted live grep results.
#[derive(Debug, Clone)]
pub struct GrepResultInfo {
    /// Relative path used to group matches under a single file header (e.g. `"runtime/config.toml"`).
    pub relative_path: String,
    /// 1-based line number.
    pub line_number: usize,
    /// 1-based column number.
    pub col_number: usize,
    /// Raw matched line content (preserving original indentation).
    pub line_content: String,
    /// Byte ranges `(start, end)` within `line_content` for matched spans.
    pub match_ranges: Vec<(usize, usize)>,
    /// Tree-sitter syntax highlight spans (byte offsets within `line_content`).
    pub highlights: Vec<HighlightSpan>,
}

/// A single item displayed in the Finder results list.
#[derive(Debug, Clone)]
pub struct FinderResultItem {
    pub display: String,
    /// Optional file path used to resolve the Nerd Font devicon and color.
    pub path: Option<String>,
    /// Optional git status label (e.g. `"modified"`, `"untracked"`, `"staged_new"`, `"deleted"`).
    pub git_status: Option<String>,
    /// Optional `fff.nvim`-style frecency indicator `(emoji, score)`.
    pub frecency: Option<(char, i32)>,
    /// Optional live-grep metadata; when present, results are grouped by file with
    /// `:line:col` prefixes, syntax highlighting, and inline match highlights.
    pub grep: Option<GrepResultInfo>,
    /// Optional buffer ID for `:Buffers` picker rows (rendered right-aligned before the icon).
    pub buffer_number: Option<usize>,
}

impl From<String> for FinderResultItem {
    fn from(display: String) -> Self {
        Self {
            display,
            path: None,
            git_status: None,
            frecency: None,
            grep: None,
            buffer_number: None,
        }
    }
}

impl From<&str> for FinderResultItem {
    fn from(display: &str) -> Self {
        Self {
            display: display.to_string(),
            path: None,
            git_status: None,
            frecency: None,
            grep: None,
            buffer_number: None,
        }
    }
}

/// A single `hop.nvim`-style jump hint rendered over a buffer coordinate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HopHint {
    pub line: usize,
    pub col: usize,
    pub label: String,
}

/// Configuration for rendering invisible whitespace symbols (mirrors Neovim `list` + `listchars`).
#[derive(Debug, Clone)]
pub struct ListCharsOptions {
    pub enabled: bool,
    pub space: char,
    pub tab: char,
    pub trail: char,
    pub nbsp: char,
}

impl Default for ListCharsOptions {
    fn default() -> Self {
        Self {
            enabled: true,
            space: '·',
            tab: '·',
            trail: '·',
            nbsp: '+',
        }
    }
}

/// Active indent scope range to highlight in a distinct color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndentScope {
    /// 0-based start line of the scope (inclusive).
    pub from: usize,
    /// 0-based end line of the scope (inclusive).
    pub to: usize,
    /// Visual column (0-based) of the highlighted scope guide.
    pub indent: usize,
}

/// Configuration for rendering vertical indent guides (`snacks.indent`-style).
#[derive(Debug, Clone)]
pub struct IndentGuidesOptions {
    pub enabled: bool,
    pub ch: char,
    pub scope_enabled: bool,
    pub scope_ch: char,
    pub scope_only_current: bool,
    /// Column step between indent guides (e.g. 2 or 4 for spaces, 1 for tabs).
    pub indent_width: usize,
    /// Precomputed active scope (e.g. from Tree-sitter). When `None` and `scope_enabled` is
    /// `true`, `render_buffer_in_rect` falls back to indentation-based scope detection.
    pub active_scope: Option<IndentScope>,
}

impl Default for IndentGuidesOptions {
    fn default() -> Self {
        Self {
            enabled: true,
            ch: '│',
            scope_enabled: true,
            scope_ch: '│',
            scope_only_current: true,
            indent_width: 4,
            active_scope: None,
        }
    }
}

/// Returns `(leading_ws_cols, is_blank)` for a buffer line.
/// Each leading `' '` or `'\t'` counts as 1 rendered column (matching `render_buffer_in_rect`).
fn line_leading_indent(buf: &Buffer, line_idx: usize) -> (usize, bool) {
    let line = buf.rope.line(line_idx);
    let mut indent = 0usize;
    for ch in line.chars() {
        match ch {
            ' ' | '\t' => indent += 1,
            '\n' | '\r' => return (0, true),
            _ => return (indent, false),
        }
    }
    (0, true)
}

fn prev_nonblank_indent(
    buf: &Buffer,
    from_exclusive: usize,
    max_scan: usize,
) -> Option<(usize, usize)> {
    let start = from_exclusive.saturating_sub(max_scan);
    for l in (start..from_exclusive).rev() {
        let (ind, is_blank) = line_leading_indent(buf, l);
        if !is_blank {
            return Some((l, ind));
        }
    }
    None
}

fn next_nonblank_indent(
    buf: &Buffer,
    from_exclusive: usize,
    total_lines: usize,
    max_scan: usize,
) -> Option<(usize, usize)> {
    let end = total_lines.min(from_exclusive.saturating_add(1).saturating_add(max_scan));
    for l in (from_exclusive + 1)..end {
        let (ind, is_blank) = line_leading_indent(buf, l);
        if !is_blank {
            return Some((l, ind));
        }
    }
    None
}

/// Detects the active indent scope around `(cursor_line, cursor_col)` using indentation
/// (mirrors `snacks.scope`'s `IndentScope:find` + `with_edge`).
pub fn detect_indent_scope(
    buf: &Buffer,
    cursor_line: usize,
    cursor_col: usize,
    indent_width: usize,
) -> Option<IndentScope> {
    const MAX_SCAN: usize = 500;
    let total = buf.rope.len_lines();
    if total == 0 || cursor_line >= total {
        return None;
    }
    let _sw = indent_width.max(1);

    let (raw_indent, is_blank) = line_leading_indent(buf, cursor_line);
    let (mut line, mut indent) = if is_blank {
        let prev = prev_nonblank_indent(buf, cursor_line, MAX_SCAN);
        let next = next_nonblank_indent(buf, cursor_line, total, MAX_SCAN);
        match (prev, next) {
            (Some(p), Some(n)) => {
                if p.1 > n.1 {
                    p
                } else {
                    n
                }
            }
            (Some(p), None) => p,
            (None, Some(n)) => n,
            (None, None) => return None,
        }
    } else {
        (cursor_line, raw_indent)
    };

    let prev = prev_nonblank_indent(buf, line, MAX_SCAN);
    let next = next_nonblank_indent(buf, line, total, MAX_SCAN);
    let prev_i = prev.map_or(0, |(_, i)| i);
    let next_i = next.map_or(0, |(_, i)| i);

    if prev_i <= indent && next_i > indent {
        // Cursor is on the top edge of a deeper block (e.g. `options = {`)
        if let Some((nl, ni)) = next {
            line = nl;
            indent = ni;
        }
    } else if next_i <= indent && prev_i > indent {
        // Cursor is on the bottom edge of a deeper block (e.g. `}`)
        if let Some((pl, pi)) = prev {
            line = pl;
            indent = pi;
        }
    } else if next_i > indent && prev_i > indent {
        // Between two blocks (e.g. `} else {`): prefer the block below
        if let Some((nl, ni)) = next {
            line = nl;
            indent = ni;
        }
    }

    // Cursor column narrowing (mirrors snacks.scope `cursor = true`)
    if !is_blank && cursor_col + 1 < indent {
        indent = (cursor_col + 1).max(1);
    }

    if indent == 0 {
        return None;
    }

    // Expand upward while previous non-blank lines have indent >= target indent
    let mut from = line;
    let mut steps = 0usize;
    while steps < MAX_SCAN {
        let Some((pl, pi)) = prev_nonblank_indent(buf, from, MAX_SCAN) else {
            break;
        };
        if pi == 0 || pi < indent {
            break;
        }
        from = pl;
        steps += 1;
    }

    // Expand downward while next non-blank lines have indent >= target indent
    let mut to = line;
    steps = 0;
    while steps < MAX_SCAN {
        let Some((nl, ni)) = next_nonblank_indent(buf, to, total, MAX_SCAN) else {
            break;
        };
        if ni == 0 || ni < indent {
            break;
        }
        to = nl;
        steps += 1;
    }

    // Apply `with_edge`: include opening header line above and matching closing line below
    let before = prev_nonblank_indent(buf, from, MAX_SCAN);
    let after = next_nonblank_indent(buf, to, total, MAX_SCAN);
    let scope_indent = match (before, after) {
        (Some((_, bi)), _) if bi < indent => bi,
        (_, Some((_, ai))) if ai < indent => ai,
        _ => indent.saturating_sub(_sw),
    };
    if let Some((bl, bi)) = before
        && bi == scope_indent
    {
        from = bl;
    }
    if let Some((al, ai)) = after
        && ai == scope_indent
    {
        to = al;
    }

    if to > from {
        Some(IndentScope {
            from,
            to,
            indent: scope_indent,
        })
    } else {
        None
    }
}

/// Render options for the main single-viewport buffer display.
/// Per-item gutter metadata for a `BufferKind::Quickfix` buffer (quicker.nvim layout).
#[derive(Debug, Clone)]
pub struct QuickfixGutterRow {
    pub id: usize,
    /// Display filename, already left-truncated with `..` if wider than `filename_col_width`.
    pub filename: String,
    /// 1-based source line number (if known).
    pub src_lnum: Option<usize>,
    /// Whether the entry points to a valid location.
    pub valid: bool,
}

/// Metadata for a single file header banner inside a `BufferKind::Linked` multibuffer.
#[derive(Debug, Clone)]
pub struct LinkedHeaderRow {
    pub id: usize,
    pub display_path: String,
    pub line_count: usize,
    pub dirty: bool,
    pub readonly: bool,
}

/// Precomputed section layout passed to `render_buffer_in_rect` for `BufferKind::Linked`.
#[derive(Debug, Clone, Default)]
pub struct LinkedViewportData {
    /// Map from section ID (`\u{1e}<id>`) to header banner metadata.
    pub headers: HashMap<usize, LinkedHeaderRow>,
    /// Sorted `(header_line, section_id)` pairs for O(log S) section & local-line lookup.
    pub section_starts: Vec<(usize, usize)>,
}

impl LinkedViewportData {
    /// Returns `(header_line, section_id)` for the section containing `line_idx`, if any.
    pub fn section_for_line(&self, line_idx: usize) -> Option<(usize, usize)> {
        let pos = self
            .section_starts
            .partition_point(|&(hl, _)| hl <= line_idx);
        pos.checked_sub(1).map(|i| self.section_starts[i])
    }

    /// Returns the 1-based local line number for a content line (or `None` on a header line).
    pub fn local_line_1based(&self, line_idx: usize) -> Option<usize> {
        let (header_line, _) = self.section_for_line(line_idx)?;
        if line_idx == header_line {
            None
        } else {
            Some(line_idx - header_line)
        }
    }

    /// Formats the statusline cursor location as `<linked>:<current>:<position>`
    /// (1-based whole-buffer line including headers, 1-based file-local line with `0`
    /// on section header rows, and 1-based column).
    pub fn format_location(&self, line_idx: usize, col: usize) -> String {
        let linked_line = line_idx + 1;
        let current_line = self.local_line_1based(line_idx).unwrap_or(0);
        format!("{linked_line}:{current_line}:{}", col + 1)
    }
}

/// Precomputed quickfix gutter layout passed to `render_buffer_in_rect`.
#[derive(Debug, Clone)]
pub struct QuickfixViewportData {
    /// Map from concealed entry ID (`/<id> `) to its gutter metadata.
    pub rows: HashMap<usize, QuickfixGutterRow>,
    pub filename_col_width: usize,
    pub lnum_col_width: usize,
    pub vert_border: char,
    pub current_entry_id: Option<usize>,
}

impl Default for QuickfixViewportData {
    fn default() -> Self {
        Self {
            rows: HashMap::new(),
            filename_col_width: 0,
            lnum_col_width: 2,
            vert_border: '┃',
            current_entry_id: None,
        }
    }
}

/// Parses a concealed `/<digits> ` prefix at the start of a line, returning `(id, prefix_bytes)`.
fn parse_concealed_id_prefix(line: &str) -> Option<(usize, usize)> {
    let rest = line.strip_prefix('/')?;
    let (id_str, _) = rest.split_once(' ')?;
    if id_str.is_empty() || !id_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let id = id_str.parse::<usize>().ok()?;
    Some((id, 1 + id_str.len() + 1))
}

/// Controls whether diagnostic source names are shown in inline virtual text
/// (maps Neovim's `vim.diagnostic.config({ virtual_text = { source = ... } })`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VirtualTextSource {
    /// Never include diagnostic source (default).
    #[default]
    Never,
    /// Always include diagnostic source when present (e.g. `source: message`).
    Always,
    /// Include diagnostic source only when the buffer has diagnostics from multiple sources.
    IfMany,
}

/// Inline diagnostic virtual text options, mapping Neovim's
/// `vim.diagnostic.config({ virtual_text = ... })`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VirtualTextOptions {
    /// Master toggle for inline virtual diagnostic text.
    pub enabled: bool,
    /// Only render virtual text on the cursor's current line (`virtual_text = { current_line = true }`).
    pub current_line: bool,
    /// Prefix glyph/string drawn before the diagnostic message (Neovim default `"■"`).
    pub prefix: String,
    /// Number of spaces inserted between end-of-line text and virtual text.
    pub spacing: usize,
    /// Optional minimum severity threshold (`Error < Warning < Info < Hint`).
    /// When `Some(min)`, only diagnostics with `severity <= min` are displayed.
    pub min_severity: Option<DiagnosticSeverity>,
    /// Whether to prepend the diagnostic's `source` label to the message.
    pub source: VirtualTextSource,
}

impl Default for VirtualTextOptions {
    fn default() -> Self {
        Self {
            enabled: true,
            current_line: false,
            prefix: "■".to_string(),
            spacing: 2,
            min_severity: None,
            source: VirtualTextSource::Never,
        }
    }
}

/// Display style for LSP `textDocument/documentColor` previews.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DocumentColorStyle {
    /// Render an inline virtual text swatch (e.g. `■ `) before the color token.
    #[default]
    Virtual,
    /// Highlight the color token text with its color as background and contrasting foreground.
    Background,
    /// Highlight the color token text with its color as foreground.
    Foreground,
}

/// Default Nerd Font swatch (`\u{f0c8} `, FontAwesome rounded square) matching
/// Neovim's `vim.lsp.document_color` virtual style.
pub const DEFAULT_DOCUMENT_COLOR_SYMBOL: &str = "\u{f0c8} ";

/// Fallback Unicode swatch used when `nerd_font = false` and the default Nerd Font symbol is active.
pub const FALLBACK_DOCUMENT_COLOR_SYMBOL: &str = "■ ";

/// Configuration for LSP `textDocument/documentColor` previews.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentColorOptions {
    /// Master toggle for LSP document color previews.
    pub enabled: bool,
    /// Visual presentation style (`Virtual`, `Background`, or `Foreground`).
    pub style: DocumentColorStyle,
    /// Virtual text string rendered before each color token when `style == Virtual`.
    pub symbol: String,
}

impl Default for DocumentColorOptions {
    fn default() -> Self {
        Self {
            enabled: true,
            style: DocumentColorStyle::Virtual,
            symbol: DEFAULT_DOCUMENT_COLOR_SYMBOL.to_string(),
        }
    }
}

#[inline]
fn contrast_fg_for_rgb(r: u8, g: u8, b: u8) -> Color {
    let lum = 0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b);
    if lum > 150.0 {
        Color::Rgb { r: 0, g: 0, b: 0 }
    } else {
        Color::Rgb {
            r: 255,
            g: 255,
            b: 255,
        }
    }
}

/// An inline replacement preview rendered directly in-place over buffer char range
/// `[start_char, end_char)` while typing `:s/pattern/replacement` (without mutating the buffer).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubstitutePreview {
    pub start_char: usize,
    pub end_char: usize,
    pub replacement: String,
}

#[derive(Debug, Clone)]
pub struct ViewportOptions {
    pub show_line_numbers: bool,
    pub relative_line_numbers: bool,
    pub linked_line_numbers: bool,
    pub linked_relative_line_numbers: bool,
    pub show_signcolumn: bool,
    pub nerd_font: bool,
    pub list_chars: ListCharsOptions,
    pub indent_guides: IndentGuidesOptions,
    pub virtual_text: VirtualTextOptions,
    pub document_color: DocumentColorOptions,
    pub mode_name: String,
    pub is_visual: bool,
    pub is_visual_line: bool,
    /// Optional explicit inclusive char selection ranges `(start, end)` to highlight
    /// when `is_visual` or `is_visual_line` is set (e.g. preserving visual selection
    /// highlighting for `:'<,'>` in Ex command mode while cursors stay collapsed).
    pub visual_selections: Option<Vec<(usize, usize)>>,
    pub is_insert: bool,
    /// Soft-wrap long lines across visual rows (`:set wrap`).
    pub wrap: bool,
    pub git_branch: Option<String>,
    pub status_message: String,
    pub cmdline: Option<String>,
    pub hop_hints: Vec<HopHint>,
    pub hop_dim_unmatched: bool,
    /// Temporary char ranges `[start, end)` to highlight strongly (yank flash, surround `cs`, `:s` preview).
    pub highlight_ranges: Vec<(usize, usize)>,
    /// Search match char ranges `[start, end)` rendered with subtle alpha-tinted `theme.search_match_bg`,
    /// preserving syntax foreground colors.
    pub search_highlight_ranges: Vec<(usize, usize)>,
    /// Sorted, non-overlapping inline substitute previews rendered directly in-place on the focused pane.
    pub substitute_previews: Vec<SubstitutePreview>,
    /// Currently active numeric `<count>` prefix (e.g. `12`, `2d3`, `<C-w>5`) shown in lualine.
    pub active_count: Option<usize>,
    /// Active search match position `(current_1based, total)` shown in lualine after confirming a search.
    pub search_count: Option<(usize, usize)>,
    pub relative_path: Option<String>,
    pub lsp_clients: Vec<String>,
    /// When `true`, hide the dedicated bottom command-line row (`cmdheight = 0`) and
    /// render lualine on row `h - 1`, replacing it with the command line when `:` / `/` / `?` is active.
    pub hide_cmdline: bool,
    pub lualine: LualineOptions,
    /// Optional gutter metadata when rendering a `BufferKind::Quickfix` buffer.
    pub quickfix: Option<QuickfixViewportData>,
    /// Optional section header & local-line metadata when rendering a `BufferKind::Linked` buffer.
    pub linked: Option<LinkedViewportData>,
    /// Optional 0-based line indices of unsaved oil entries (brand-new, copied, moved, or renamed).
    pub oil_new_lines: Option<std::collections::HashSet<usize>>,
    /// Optional 0-based line indices of broken/dangling symlinks in an oil buffer.
    pub oil_broken_symlink_lines: Option<std::collections::HashSet<usize>>,
}

impl Default for ViewportOptions {
    fn default() -> Self {
        Self {
            show_line_numbers: true,
            relative_line_numbers: true,
            linked_line_numbers: false,
            linked_relative_line_numbers: false,
            show_signcolumn: true,
            nerd_font: true,
            list_chars: ListCharsOptions::default(),
            indent_guides: IndentGuidesOptions::default(),
            virtual_text: VirtualTextOptions::default(),
            document_color: DocumentColorOptions::default(),
            mode_name: "NORMAL".to_string(),
            is_visual: false,
            is_visual_line: false,
            visual_selections: None,
            is_insert: false,
            wrap: false,
            git_branch: None,
            status_message: String::new(),
            cmdline: None,
            hop_hints: Vec::new(),
            hop_dim_unmatched: true,
            highlight_ranges: Vec::new(),
            search_highlight_ranges: Vec::new(),
            substitute_previews: Vec::new(),
            active_count: None,
            search_count: None,
            relative_path: None,
            lsp_clients: Vec::new(),
            hide_cmdline: false,
            lualine: LualineOptions::default(),
            quickfix: None,
            linked: None,
            oil_new_lines: None,
            oil_broken_symlink_lines: None,
        }
    }
}

struct OilLineInfo<'a> {
    id_prefix_bytes: usize,
    icon_name: &'a str,
    is_dir: bool,
    is_hidden: bool,
    is_symlink: bool,
    is_broken_symlink: bool,
    is_new: bool,
    link_arrow_byte: Option<usize>,
    is_empty: bool,
}

fn parse_oil_display_line(line: &str) -> OilLineInfo<'_> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return OilLineInfo {
            id_prefix_bytes: 0,
            icon_name: "",
            is_dir: false,
            is_hidden: false,
            is_symlink: false,
            is_broken_symlink: false,
            is_new: false,
            link_arrow_byte: None,
            is_empty: true,
        };
    }
    let (id_prefix_bytes, body) = if let Some(rest) = line.strip_prefix('/')
        && let Some((id_str, name_part)) = rest.split_once(' ')
        && !id_str.is_empty()
        && id_str.bytes().all(|b| b.is_ascii_digit())
    {
        (1 + id_str.len() + 1, name_part)
    } else {
        (0, line)
    };

    let body_trimmed = body.trim();
    if body_trimmed.is_empty() {
        return OilLineInfo {
            id_prefix_bytes,
            icon_name: "",
            is_dir: false,
            is_hidden: false,
            is_symlink: false,
            is_broken_symlink: false,
            is_new: false,
            link_arrow_byte: None,
            is_empty: true,
        };
    }

    let is_special = matches!(body_trimmed, ".." | "../" | "." | "./" | "/");

    if let Some(rel_arrow) = body.find(" -> ") {
        let lhs = body[..rel_arrow].trim();
        let rhs = body[rel_arrow + 4..].trim();
        let is_dir = lhs.ends_with('/');
        let is_hidden = lhs.starts_with('.');
        let target_clean = rhs.trim_end_matches('/');
        let icon_name = target_clean
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(lhs);
        return OilLineInfo {
            id_prefix_bytes,
            icon_name,
            is_dir,
            is_hidden,
            is_symlink: true,
            is_broken_symlink: false,
            is_new: id_prefix_bytes == 0 && !lhs.is_empty(),
            link_arrow_byte: Some(id_prefix_bytes + rel_arrow),
            is_empty: lhs.is_empty(),
        };
    }

    let is_dir = body_trimmed == ".." || body_trimmed.ends_with('/');
    let is_hidden = body_trimmed.starts_with('.');
    OilLineInfo {
        id_prefix_bytes,
        icon_name: body_trimmed,
        is_dir,
        is_hidden,
        is_symlink: false,
        is_broken_symlink: false,
        is_new: id_prefix_bytes == 0 && !is_special,
        link_arrow_byte: None,
        is_empty: false,
    }
}

/// Screen rectangle for split panes and overlays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

impl Rect {
    pub const fn new(x: u16, y: u16, width: u16, height: u16) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

#[inline]
fn diff_line_bg_for(kind: DiffLineKind, theme: &Theme) -> Color {
    match kind {
        DiffLineKind::Added => theme.diff_add_bg,
        DiffLineKind::Deleted => theme.diff_delete_bg,
        DiffLineKind::HunkHeader => theme.diff_hunk_bg,
    }
}

#[inline]
fn diff_emphasis_bg_for(kind: DiffLineKind, theme: &Theme) -> Color {
    match kind {
        DiffLineKind::Added => theme.diff_add_emphasis_bg,
        DiffLineKind::Deleted => theme.diff_delete_emphasis_bg,
        DiffLineKind::HunkHeader => theme.diff_hunk_bg,
    }
}

/// Renders a 1-cell vertical (`│`) or horizontal (`─`) separator between split panes.
pub fn render_split_separator(
    surface: &mut Surface,
    x: u16,
    y: u16,
    len: u16,
    vertical: bool,
    theme: &Theme,
) {
    let style = theme.float_border;
    if vertical {
        for dy in 0..len {
            surface.set(x, y + dy, '│', style);
        }
    } else {
        for dx in 0..len {
            surface.set(x + dx, y, '─', style);
        }
    }
}

/// Renders the active `Buffer` into `surface` (leaving bottom 1 or 2 rows for statusline + cmdline).
/// Returns the terminal `(x, y)` of the primary cursor if visible.
pub fn render_buffer(
    surface: &mut Surface,
    buf: &Buffer,
    theme: &Theme,
    opts: &ViewportOptions,
) -> Option<(u16, u16)> {
    let w = surface.width;
    let h = surface.height;
    let min_h = if opts.hide_cmdline { 2 } else { 3 };
    if w == 0 || h < min_h {
        return None;
    }

    let text_height = if opts.hide_cmdline { h - 1 } else { h - 2 };
    let pos = render_buffer_in_rect(
        surface,
        Rect::new(0, 0, w, text_height),
        buf,
        theme,
        opts,
        true,
    );
    render_statusline_and_cmdline(surface, buf, theme, opts);
    pos
}

/// Renders a `Buffer` inside an arbitrary `Rect` (for split panes).
/// Returns the terminal `(x, y)` of the primary cursor if `is_focused` and visible.
pub fn render_buffer_in_rect(
    surface: &mut Surface,
    rect: Rect,
    buf: &Buffer,
    theme: &Theme,
    opts: &ViewportOptions,
    is_focused: bool,
) -> Option<(u16, u16)> {
    let ox = rect.x;
    let oy = rect.y;
    let w = rect.width;
    let text_height = rect.height as usize;
    if w == 0 || text_height == 0 {
        return None;
    }
    let max_x = ox + w;
    let total_lines = buf.line_count();
    let (primary_line, primary_col) = buf.cursor_line_col(buf.cursors.primary().head);
    let render_lines = if is_focused {
        total_lines.max(primary_line + 1).min(buf.rope.len_lines())
    } else {
        total_lines
    };

    let is_oil = matches!(buf.kind, BufferKind::Oil(_));
    let is_qf = matches!(buf.kind, BufferKind::Quickfix);
    let is_linked = matches!(buf.kind, BufferKind::Linked);
    let is_image = matches!(buf.kind, BufferKind::Image(_));
    if is_image && buf.rope.len_bytes() == 0 {
        return None;
    }
    let qf_data = if is_qf { opts.quickfix.as_ref() } else { None };
    let linked_data = if is_linked {
        opts.linked.as_ref()
    } else {
        None
    };
    let active_linked_section_id = linked_data
        .and_then(|ld| ld.section_for_line(primary_line))
        .map(|(_, sid)| sid);
    let show_signcolumn = opts.show_signcolumn && !is_qf && !is_image;
    let show_line_numbers = if is_qf {
        true
    } else if is_image {
        false
    } else if is_linked {
        opts.show_line_numbers || opts.linked_line_numbers || opts.linked_relative_line_numbers
    } else {
        opts.show_line_numbers
    };
    let sign_w: u16 = if show_signcolumn { 2 } else { 0 };
    let num_digits = if is_qf {
        render_lines.to_string().len().max(2) as u16
    } else {
        render_lines.to_string().len().max(3) as u16
    };
    let linenr_end: u16 = sign_w + if show_line_numbers { num_digits + 1 } else { 0 };
    let icon_w: u16 = if is_oil && opts.nerd_font { 3 } else { 0 };
    let qf_gutter_w: u16 = if let Some(qf) = qf_data {
        if qf.filename_col_width == 0 {
            1
        } else {
            (qf.filename_col_width + 1 + 1 + qf.lnum_col_width + 1) as u16
        }
    } else {
        0
    };
    let gutter_w: u16 = (linenr_end + icon_w + qf_gutter_w).min(w);

    let mut primary_screen_pos = None;

    // Precompute selection ranges for visual mode (only in focused pane)
    let selections: Vec<(usize, usize)> = if is_focused && (opts.is_visual || opts.is_visual_line) {
        if let Some(ref custom) = opts.visual_selections {
            custom.clone()
        } else {
            buf.cursors.cursors().iter().map(|c| c.range()).collect()
        }
    } else {
        Vec::new()
    };

    // O(log N) binary search once at viewport start for sorted highlights & cursors
    let first_vis_line = buf.scroll_line.min(render_lines.saturating_sub(1));
    let first_vis_byte = buf.rope.line_to_byte(first_vis_line);
    let first_vis_char = buf.rope.line_to_char(first_vis_line);

    let highlights = &buf.highlights;
    let mut span_idx = highlights.partition_point(|s| s.end_byte <= first_vis_byte);
    let has_diff_lines = !buf.diff_lines.is_empty();
    let diff_emphasis = &buf.diff_emphasis;
    let mut diff_emph_idx = diff_emphasis.partition_point(|s| s.end_byte <= first_vis_byte);

    let cursors = buf.cursors.cursors();
    let primary_idx = buf.cursors.primary_index();
    let mut cursor_idx = cursors.partition_point(|c| c.head < first_vis_char);

    let wrap = opts.wrap && !is_oil && !is_qf && gutter_w < w;
    let sorted_hops: Vec<&HopHint> = if is_focused && !opts.hop_hints.is_empty() {
        let mut v: Vec<&HopHint> = opts.hop_hints.iter().collect();
        v.sort_by_key(|h| (h.line, h.col));
        v
    } else {
        Vec::new()
    };
    let mut hop_idx = 0usize;
    let mut resolved_hops: Vec<(u16, u16, &HopHint)> = Vec::with_capacity(sorted_hops.len());
    let show_indent_guides = opts.indent_guides.enabled
        && matches!(
            buf.kind,
            BufferKind::File(_) | BufferKind::Scratch(_) | BufferKind::Linked
        );
    let indent_sw = opts.indent_guides.indent_width.max(1);
    let active_scope: Option<IndentScope> = if show_indent_guides
        && opts.indent_guides.scope_enabled
        && (is_focused || !opts.indent_guides.scope_only_current)
    {
        opts.indent_guides
            .active_scope
            .or_else(|| detect_indent_scope(buf, primary_line, primary_col, indent_sw))
    } else {
        None
    };
    let mut ig_parent_indent = 0usize;
    let mut ig_current_indent: Option<usize> = None;
    let show_doc_colors = opts.document_color.enabled && !buf.document_colors.is_empty();
    let doc_color_is_virtual =
        show_doc_colors && opts.document_color.style == DocumentColorStyle::Virtual;
    let doc_color_symbol: &str =
        if !opts.nerd_font && opts.document_color.symbol == DEFAULT_DOCUMENT_COLOR_SYMBOL {
            FALLBACK_DOCUMENT_COLOR_SYMBOL
        } else {
            opts.document_color.symbol.as_str()
        };
    let mut doc_color_idx = 0usize;
    let mut screen_row = 0usize;
    let mut line_idx = buf.scroll_line;

    while screen_row < text_height {
        let mut y = oy + screen_row as u16;

        if line_idx >= render_lines {
            if !is_image {
                surface.set(ox, y, '~', theme.line_nr);
            }
            screen_row += 1;
            line_idx += 1;
            continue;
        }
        if buf.is_line_hidden_by_fold(line_idx) {
            line_idx += 1;
            continue;
        }

        let line_start_char = buf.rope.line_to_char(line_idx);
        let line_start_byte = buf.rope.line_to_byte(line_idx);
        let line_slice = buf.rope.line(line_idx);

        // Linked multibuffer Zed-style file header banner row
        if let Some(ld) = linked_data {
            let line_cow: Cow<'_, str> = match line_slice.as_str() {
                Some(s) => Cow::Borrowed(s),
                None => Cow::Owned(line_slice.to_string()),
            };
            if let Some(sec_id) = vee_core::parse_linked_header_line(&line_cow) {
                let line_end_char = line_start_char + line_slice.len_chars();
                let mut has_primary = false;
                if is_focused {
                    while cursor_idx < cursors.len() && cursors[cursor_idx].head < line_start_char {
                        cursor_idx += 1;
                    }
                    let mut scan = cursor_idx;
                    while scan < cursors.len() && cursors[scan].head < line_end_char {
                        if scan == primary_idx {
                            has_primary = true;
                        }
                        scan += 1;
                    }
                }
                let is_folded = buf.fold_end_at(line_idx).is_some();
                let is_active_sec = active_linked_section_id == Some(sec_id);
                let header_style = if is_active_sec {
                    theme.linked_header_active
                } else {
                    theme.linked_header
                };
                let rule_style = theme.linked_header_rule;
                for x in ox..max_x {
                    surface.set(x, y, '─', rule_style);
                }
                let mut hx = ox;
                let chevron = if is_folded { "▶" } else { "▼" };
                let lead = format!("── {chevron} ");
                surface.put_str(hx, y, &lead, rule_style, max_x);
                hx = (hx + UnicodeWidthStr::width(lead.as_str()) as u16).min(max_x);

                if let Some(hdr) = ld.headers.get(&sec_id) {
                    if opts.nerd_font && hx + 2 <= max_x {
                        let dev = icons::file_icon(&hdr.display_path);
                        let icon_st = Style {
                            fg: dev.color,
                            bg: header_style.bg,
                            bold: false,
                            ..Style::default()
                        };
                        surface.set(hx, y, dev.glyph, icon_st);
                        hx += 1;
                        if hx < max_x {
                            surface.set(hx, y, ' ', header_style);
                            hx += 1;
                        }
                    }
                    let name_text = format!("{} ", hdr.display_path);
                    surface.put_str(hx, y, &name_text, header_style, max_x);
                    hx = (hx + UnicodeWidthStr::width(name_text.as_str()) as u16).min(max_x);

                    if hdr.dirty && hx < max_x {
                        let badge = "[+] ";
                        let badge_st = Style {
                            fg: theme.git_change.fg,
                            bg: header_style.bg,
                            bold: true,
                            ..Style::default()
                        };
                        surface.put_str(hx, y, badge, badge_st, max_x);
                        hx = (hx + badge.len() as u16).min(max_x);
                    }
                    if hdr.readonly && hx < max_x {
                        let badge = "[RO] ";
                        let badge_st = Style {
                            fg: theme.diag_warn.fg,
                            bg: header_style.bg,
                            bold: true,
                            ..Style::default()
                        };
                        surface.put_str(hx, y, badge, badge_st, max_x);
                        hx = (hx + badge.len() as u16).min(max_x);
                    }

                    let noun = if hdr.line_count == 1 { "line" } else { "lines" };
                    let right_label = if is_folded {
                        format!(" {} {noun} folded ──", hdr.line_count)
                    } else {
                        format!(" {} {noun} ──", hdr.line_count)
                    };
                    let right_w = UnicodeWidthStr::width(right_label.as_str()) as u16;
                    if hx + right_w < max_x {
                        let rx = max_x - right_w;
                        surface.put_str(rx, y, &right_label, rule_style, max_x);
                    }
                }

                if is_focused && has_primary && ox + 3 < max_x {
                    let cx = ox + 3;
                    let ch = if is_folded { '▶' } else { '▼' };
                    surface.set(cx, y, ch, theme.cursor_primary);
                    primary_screen_pos = Some((cx, y));
                }

                screen_row += 1;
                line_idx += 1;
                continue;
            }
        }

        let line_visible_len = vee_core::motion::line_slice_visible_len(line_slice);
        let line_visible_end_char = line_start_char + line_visible_len;
        let line_previews: &[SubstitutePreview] =
            if is_focused && !opts.substitute_previews.is_empty() {
                let first = opts.substitute_previews.partition_point(|p| {
                    p.end_char < line_start_char
                        || (p.end_char == line_start_char && p.start_char < line_start_char)
                });
                let count = opts.substitute_previews[first..]
                    .partition_point(|p| p.start_char <= line_visible_end_char);
                &opts.substitute_previews[first..first + count]
            } else {
                &[]
            };

        let text_w = w.saturating_sub(gutter_w) as usize;
        let wrap_layout = if wrap && text_w > 0 {
            if line_previews.is_empty() {
                vee_core::motion::LineWrapLayout::for_line(line_slice, text_w)
            } else {
                let previewed =
                    build_previewed_line_text(line_slice, line_start_char, line_previews);
                vee_core::motion::LineWrapLayout::for_line(
                    vee_core::RopeSlice::from(previewed.as_str()),
                    text_w,
                )
            }
        } else {
            vee_core::motion::LineWrapLayout::WordBreaks {
                vis_len: line_visible_len,
                breaks: Vec::new(),
            }
        };
        let skip_rows = if wrap && line_idx == buf.scroll_line && buf.scroll_sub_row > 0 {
            buf.scroll_sub_row.min(wrap_layout.row_count())
        } else {
            0
        };

        let oil_line_cow: Option<Cow<'_, str>> = if is_oil || is_qf {
            Some(match line_slice.as_str() {
                Some(s) => Cow::Borrowed(s),
                None => Cow::Owned(line_slice.to_string()),
            })
        } else {
            None
        };
        let oil_info = if is_oil {
            oil_line_cow.as_deref().map(|s| {
                let mut info = parse_oil_display_line(s.trim_end_matches(['\n', '\r']));
                if let Some(new_lines) = &opts.oil_new_lines
                    && new_lines.contains(&line_idx)
                {
                    info.is_new = true;
                }
                if info.is_symlink
                    && let Some(broken_lines) = &opts.oil_broken_symlink_lines
                    && broken_lines.contains(&line_idx)
                {
                    info.is_broken_symlink = true;
                }
                info
            })
        } else {
            None
        };
        let qf_line_prefix = if is_qf {
            oil_line_cow
                .as_deref()
                .and_then(|s| parse_concealed_id_prefix(s.trim_end_matches(['\n', '\r'])))
        } else {
            None
        };

        // 1. Signcolumn: col 0 = diagnostic (priority), oil unsaved-entry state, or git sign; col 1 = padding
        if skip_rows == 0 && show_signcolumn && w >= 2 {
            let diag = if !buf.diagnostics.is_empty() {
                buf.diagnostics
                    .iter()
                    .filter(|d| d.line == line_idx)
                    .min_by_key(|d| d.severity)
            } else {
                None
            };
            if let Some(diag) = diag {
                let ch = icons::diagnostic_sign_icon(diag.severity, opts.nerd_font);
                let st = match diag.severity {
                    DiagnosticSeverity::Error => theme.diag_error,
                    DiagnosticSeverity::Warning => theme.diag_warn,
                    DiagnosticSeverity::Info => theme.diag_info,
                    DiagnosticSeverity::Hint => theme.diag_hint,
                };
                surface.set(ox, y, ch, st);
            } else if let Some(info) = &oil_info
                && info.is_new
            {
                surface.set(ox, y, '+', theme.git_add.bold());
            } else if let Some(sign) = buf.git_signs.get(&line_idx) {
                let (ch, st) = match sign {
                    GitSignKind::Added => ('+', theme.git_add),
                    GitSignKind::Modified => ('~', theme.git_change),
                    GitSignKind::Deleted => ('_', theme.git_delete),
                    GitSignKind::TopDeleted => ('‾', theme.git_delete),
                    GitSignKind::ChangeDelete => ('~', theme.git_change),
                };
                surface.set(ox, y, ch, st);
            }
        }

        // 2. Line numbers
        if skip_rows == 0 && show_line_numbers && sign_w < w {
            let num = if let Some(ld) = linked_data {
                let use_rel = opts.linked_relative_line_numbers || opts.relative_line_numbers;
                if use_rel && line_idx != primary_line {
                    line_idx.abs_diff(primary_line)
                } else if opts.linked_line_numbers {
                    line_idx + 1
                } else if opts.show_line_numbers {
                    ld.local_line_1based(line_idx).unwrap_or(line_idx + 1)
                } else {
                    0
                }
            } else if !is_qf && opts.relative_line_numbers && line_idx != primary_line {
                line_idx.abs_diff(primary_line)
            } else {
                line_idx + 1
            };
            let style = if !is_qf && is_focused && line_idx == primary_line {
                theme.line_nr_active
            } else {
                theme.line_nr
            };
            let label = format!("{:>width$} ", num, width = num_digits as usize);
            surface.put_str(ox + sign_w, y, &label, style, (ox + linenr_end).min(max_x));
        }

        // 2c. Quickfix gutter columns: `<filename padded> ┃<src_lnum>┃` (quicker.nvim layout)
        if let Some(qf) = qf_data
            && linenr_end < w
        {
            let mut gx = ox + linenr_end;
            let row = qf_line_prefix.and_then(|(id, _)| qf.rows.get(&id));
            let is_active_row = (is_focused && line_idx == primary_line)
                || (!is_focused
                    && qf_line_prefix.is_some_and(|(id, _)| qf.current_entry_id == Some(id)));
            if qf.filename_col_width > 0 {
                let fn_end = (gx + qf.filename_col_width as u16).min(max_x);
                let (fname, fn_style) = match row {
                    Some(r) => {
                        let st = if is_active_row {
                            theme.quickfix_filename_active
                        } else if !r.valid {
                            theme.quickfix_invalid
                        } else {
                            theme.quickfix_filename
                        };
                        (r.filename.as_str(), st)
                    }
                    None => ("", theme.quickfix_invalid),
                };
                surface.put_str(gx, y, fname, fn_style, fn_end);
                gx = fn_end;
                // 1 space separating filename from left border (matches quicker.nvim EM_QUAD)
                if gx < max_x {
                    surface.set(gx, y, ' ', theme.normal);
                    gx += 1;
                }
                if gx < max_x {
                    surface.set(gx, y, qf.vert_border, theme.quickfix_border);
                    gx += 1;
                }
                let lnum_end = (gx + qf.lnum_col_width as u16).min(max_x);
                let lnum_str = match row.and_then(|r| r.src_lnum) {
                    Some(n) => format!("{:>width$}", n, width = qf.lnum_col_width),
                    None => " ".repeat(qf.lnum_col_width),
                };
                surface.put_str(gx, y, &lnum_str, theme.quickfix_linenr, lnum_end);
                gx = lnum_end;
                if gx < max_x {
                    surface.set(gx, y, qf.vert_border, theme.quickfix_border);
                }
            } else if gx < max_x {
                surface.set(gx, y, qf.vert_border, theme.quickfix_border);
            }
        }

        // 2b. Oil mode Nerd Font devicon column (mirrors oil.nvim + nvim-web-devicons)
        if let Some(info) = &oil_info
            && opts.nerd_font
            && !info.is_empty
            && linenr_end < w
        {
            let dev_icon = icons::icon_for_entry(info.icon_name, info.is_dir);
            let icon_style = Style {
                fg: if info.is_broken_symlink {
                    theme.diag_error.fg
                } else if info.is_new {
                    theme.git_add.fg
                } else if info.is_dir {
                    theme.directory.fg
                } else {
                    dev_icon.color
                },
                bg: theme.normal.bg,
                bold: info.is_new,
                ..Style::default()
            };
            surface.set(ox + linenr_end, y, dev_icon.glyph, icon_style);
            if linenr_end + 1 < w {
                surface.set(ox + linenr_end + 1, y, ' ', icon_style);
            }
            if linenr_end + 2 < w {
                surface.set(ox + linenr_end + 2, y, ' ', theme.normal);
            }
        }

        let conceal_chars = oil_info
            .as_ref()
            .map(|info| info.id_prefix_bytes)
            .or_else(|| qf_line_prefix.map(|(_, bytes)| bytes))
            .unwrap_or(0);
        let skip_visible_col = if skip_rows == 0 {
            0
        } else if skip_rows <= wrap_layout.continuation_count() {
            wrap_layout.row_start(skip_rows)
        } else {
            usize::MAX
        };
        let mut line_color_start = doc_color_idx;
        let mut line_color_end = doc_color_idx;
        if show_doc_colors {
            while doc_color_idx < buf.document_colors.len()
                && buf.document_colors[doc_color_idx].end_line < line_idx
            {
                doc_color_idx += 1;
            }
            line_color_start = doc_color_idx;
            let mut scan = doc_color_idx;
            while scan < buf.document_colors.len() && buf.document_colors[scan].line <= line_idx {
                scan += 1;
            }
            line_color_end = scan;
        }
        let line_colors = if show_doc_colors {
            &buf.document_colors[line_color_start..line_color_end]
        } else {
            &[]
        };
        let has_virtual_colors_on_line = doc_color_is_virtual
            && !doc_color_symbol.is_empty()
            && !wrap_layout.is_virtual()
            && line_colors.iter().any(|c| c.line == line_idx);

        let start_char_in_line = if !line_previews.is_empty() || has_virtual_colors_on_line {
            0
        } else if wrap {
            if skip_rows == 0 {
                0
            } else if skip_rows <= wrap_layout.continuation_count() {
                wrap_layout.row_start(skip_rows)
            } else {
                line_visible_len
            }
        } else if conceal_chars == 0 && buf.scroll_col > 0 {
            buf.scroll_col.min(line_visible_len)
        } else {
            0
        };
        let mut x = gutter_w;
        let mut byte_offset = line_start_byte + line_slice.char_to_byte(start_char_in_line);
        let mut char_offset = start_char_in_line;
        let mut visible_col = start_char_in_line;
        // Jump highlight sweep pointer in O(log H) to the first span overlapping `byte_offset`.
        if span_idx < highlights.len() && highlights[span_idx].end_byte <= byte_offset {
            span_idx += highlights[span_idx..].partition_point(|s| s.end_byte <= byte_offset);
        }
        if diff_emph_idx < diff_emphasis.len()
            && diff_emphasis[diff_emph_idx].end_byte <= byte_offset
        {
            diff_emph_idx +=
                diff_emphasis[diff_emph_idx..].partition_point(|s| s.end_byte <= byte_offset);
        }
        // Defensive fallback: if a cursor sits inside a concealed oil ID prefix,
        // snap its visual indicator onto the first visible cell of the line.
        let mut concealed_cursor_is_primary: Option<bool> = None;

        let line_visual_selected = is_focused
            && opts.is_visual_line
            && selections.iter().any(|&(s, e)| {
                let sl = buf.rope.char_to_line(s.min(buf.rope.len_chars()));
                let el = buf.rope.char_to_line(e.min(buf.rope.len_chars()));
                line_idx >= sl && line_idx <= el
            });

        let line_diff_bg: Option<Color> = if has_diff_lines {
            buf.diff_lines
                .get(&line_idx)
                .map(|&k| diff_line_bg_for(k, theme))
        } else {
            None
        };
        let fill_diff_row = |surface: &mut Surface, row_y: u16| {
            if let Some(bg) = line_diff_bg {
                let fill_st = Style {
                    bg: if line_visual_selected {
                        theme.selection.bg
                    } else {
                        bg
                    },
                    ..theme.normal
                };
                for fx in (ox + gutter_w)..max_x {
                    surface.set(fx, row_y, ' ', fill_st);
                }
            }
        };
        fill_diff_row(surface, y);

        let mut line_clipped_bottom = false;
        let show_invis = opts.list_chars.enabled && !is_oil && !is_qf;
        let (line_raw_indent, line_is_blank, line_effective_indent) =
            if show_indent_guides && start_char_in_line == 0 {
                let (raw, is_blank) = line_leading_indent(buf, line_idx);
                let bridged = if is_blank {
                    let prev_i = prev_nonblank_indent(buf, line_idx, 64).map_or(0, |(_, i)| i);
                    let next_i =
                        next_nonblank_indent(buf, line_idx, render_lines, 64).map_or(0, |(_, i)| i);
                    let mut ind = prev_i.min(next_i);
                    if prev_i != next_i && ind > 0 {
                        ind += indent_sw;
                    }
                    ind
                } else {
                    raw
                };
                if Some(bridged) != ig_current_indent {
                    ig_parent_indent = ig_current_indent.unwrap_or(bridged);
                    ig_current_indent = Some(bridged);
                }
                let eff = bridged.min(ig_parent_indent + indent_sw);
                (raw, is_blank, eff)
            } else {
                (0, false, 0)
            };
        let line_scope_col: Option<usize> = active_scope.and_then(|sc| {
            if line_idx >= sc.from
                && line_idx <= sc.to
                && (line_is_blank || line_raw_indent > sc.indent)
            {
                Some(sc.indent)
            } else {
                None
            }
        });
        let hop_dimmed = is_focused && !opts.hop_hints.is_empty() && opts.hop_dim_unmatched;
        let max_visible_end_char = if wrap {
            start_char_in_line.saturating_add(text_w.saturating_mul(text_height))
        } else {
            start_char_in_line.saturating_add(text_w)
        };
        let trail_start_char = if show_invis
            && (!wrap_layout.is_virtual() || max_visible_end_char >= line_visible_len)
        {
            let mut end = line_slice.len_chars();
            while end > 0 && matches!(line_slice.char(end - 1), '\n' | '\r') {
                end -= 1;
            }
            while end > 0 && matches!(line_slice.char(end - 1), ' ' | '\t') {
                end -= 1;
            }
            end
        } else {
            usize::MAX
        };
        let mut next_wrap_idx = skip_rows;
        let mut preview_idx = 0usize;
        let mut virtual_color_idx = 0usize;
        let emit_preview = |replacement: &str,
                            surface: &mut Surface,
                            next_wrap_idx: &mut usize,
                            screen_row: &mut usize,
                            y: &mut u16,
                            x: &mut u16,
                            visible_col: &mut usize,
                            line_clipped_bottom: &mut bool| {
            for pch in replacement.chars() {
                let display_ch = match pch {
                    '\n' => '↵',
                    '\r' => continue,
                    '\t' => ' ',
                    other => other,
                };
                if *visible_col < skip_visible_col {
                    *visible_col += 1;
                    continue;
                }
                let at_word_break =
                    wrap && wrap_layout.break_at(*next_wrap_idx) == Some(*visible_col);
                if at_word_break {
                    *next_wrap_idx += 1;
                    *screen_row += 1;
                    if *screen_row >= text_height {
                        *line_clipped_bottom = true;
                        break;
                    }
                    *y = oy + *screen_row as u16;
                    *x = gutter_w;
                }
                let in_view = if wrap {
                    *x < w
                } else {
                    *visible_col >= buf.scroll_col && *x < w
                };
                if in_view {
                    let cw = UnicodeWidthChar::width(display_ch).unwrap_or(0);
                    if cw == 2 {
                        if ox + *x + 1 < max_x {
                            surface.set(ox + *x, *y, display_ch, theme.statusline_mode_visual);
                            surface.set(ox + *x + 1, *y, '\0', theme.statusline_mode_visual);
                            *x += 2;
                        } else {
                            *x += 1;
                        }
                    } else if cw == 1 {
                        surface.set(ox + *x, *y, display_ch, theme.statusline_mode_visual);
                        *x += 1;
                    }
                }
                *visible_col += 1;
            }
        };
        for ch in line_slice.chars_at(start_char_in_line) {
            if ch == '\n' || ch == '\r' {
                break;
            }
            let abs_char = line_start_char + char_offset;
            if char_offset < conceal_chars {
                if is_focused {
                    while cursor_idx < cursors.len() && cursors[cursor_idx].head < abs_char {
                        cursor_idx += 1;
                    }
                    let mut scan = cursor_idx;
                    while scan < cursors.len() && cursors[scan].head == abs_char {
                        let is_prim = scan == primary_idx;
                        if concealed_cursor_is_primary != Some(true) {
                            concealed_cursor_is_primary = Some(is_prim);
                        }
                        scan += 1;
                    }
                }
                byte_offset += ch.len_utf8();
                char_offset += 1;
                continue;
            }
            if !line_previews.is_empty() {
                while preview_idx < line_previews.len()
                    && line_previews[preview_idx].end_char <= abs_char
                    && !(line_previews[preview_idx].start_char == abs_char
                        && line_previews[preview_idx].end_char == abs_char)
                {
                    preview_idx += 1;
                }
                while preview_idx < line_previews.len()
                    && line_previews[preview_idx].start_char == abs_char
                    && line_previews[preview_idx].end_char == abs_char
                {
                    emit_preview(
                        &line_previews[preview_idx].replacement,
                        surface,
                        &mut next_wrap_idx,
                        &mut screen_row,
                        &mut y,
                        &mut x,
                        &mut visible_col,
                        &mut line_clipped_bottom,
                    );
                    preview_idx += 1;
                    if line_clipped_bottom {
                        break;
                    }
                }
                if line_clipped_bottom {
                    break;
                }
                if preview_idx < line_previews.len() {
                    let p = &line_previews[preview_idx];
                    if p.start_char <= abs_char && abs_char < p.end_char {
                        if p.start_char == abs_char {
                            emit_preview(
                                &p.replacement,
                                surface,
                                &mut next_wrap_idx,
                                &mut screen_row,
                                &mut y,
                                &mut x,
                                &mut visible_col,
                                &mut line_clipped_bottom,
                            );
                            if line_clipped_bottom {
                                break;
                            }
                        }
                        byte_offset += ch.len_utf8();
                        char_offset += 1;
                        continue;
                    }
                }
            }
            if !line_previews.is_empty() && visible_col < skip_visible_col {
                byte_offset += ch.len_utf8();
                char_offset += 1;
                visible_col += 1;
                continue;
            }
            let at_word_break = wrap && wrap_layout.break_at(next_wrap_idx) == Some(visible_col);
            if at_word_break {
                next_wrap_idx += 1;
                screen_row += 1;
                if screen_row >= text_height {
                    line_clipped_bottom = true;
                    break;
                }
                y = oy + screen_row as u16;
                x = gutter_w;
                fill_diff_row(surface, y);
            }
            if has_virtual_colors_on_line {
                while virtual_color_idx < line_colors.len()
                    && (line_colors[virtual_color_idx].line != line_idx
                        || line_colors[virtual_color_idx].col < char_offset)
                {
                    virtual_color_idx += 1;
                }
                while virtual_color_idx < line_colors.len()
                    && line_colors[virtual_color_idx].line == line_idx
                    && line_colors[virtual_color_idx].col == char_offset
                {
                    let dc = &line_colors[virtual_color_idx];
                    let (r, g, b) = (dc.r, dc.g, dc.b);
                    let mut swatch_style = Style {
                        fg: Color::Rgb { r, g, b },
                        bg: if line_visual_selected {
                            theme.selection.bg
                        } else {
                            theme.normal.bg
                        },
                        ..Style::default()
                    };
                    if hop_dimmed {
                        swatch_style.fg = theme.hop_unmatched.fg;
                    }
                    for vch in doc_color_symbol.chars() {
                        let cw = UnicodeWidthChar::width(vch).unwrap_or(0);
                        if cw == 0 {
                            continue;
                        }
                        if wrap {
                            if x + cw as u16 > w {
                                screen_row += 1;
                                if screen_row >= text_height {
                                    line_clipped_bottom = true;
                                    break;
                                }
                                y = oy + screen_row as u16;
                                x = gutter_w;
                            }
                            if cw == 2 {
                                if ox + x + 1 < max_x {
                                    surface.set(ox + x, y, vch, swatch_style);
                                    surface.set(ox + x + 1, y, '\0', swatch_style);
                                    x += 2;
                                } else {
                                    x += 1;
                                }
                            } else if x < w {
                                surface.set(ox + x, y, vch, swatch_style);
                                x += 1;
                            }
                        } else {
                            if visible_col >= buf.scroll_col && x < w {
                                if cw == 2 {
                                    if ox + x + 1 < max_x {
                                        surface.set(ox + x, y, vch, swatch_style);
                                        surface.set(ox + x + 1, y, '\0', swatch_style);
                                        x += 2;
                                    } else {
                                        x += 1;
                                    }
                                } else {
                                    surface.set(ox + x, y, vch, swatch_style);
                                    x += 1;
                                }
                            }
                            visible_col += 1;
                        }
                    }
                    virtual_color_idx += 1;
                    if line_clipped_bottom {
                        break;
                    }
                }
                if line_clipped_bottom {
                    break;
                }
            }
            if wrap && has_virtual_colors_on_line && x >= w {
                screen_row += 1;
                if screen_row >= text_height {
                    line_clipped_bottom = true;
                    break;
                }
                y = oy + screen_row as u16;
                x = gutter_w;
            }
            if !wrap && x >= w {
                break;
            }
            let in_view = if wrap {
                x < w
            } else {
                visible_col >= buf.scroll_col && x < w
            };
            if in_view {
                if !sorted_hops.is_empty() {
                    while hop_idx < sorted_hops.len()
                        && (sorted_hops[hop_idx].line < line_idx
                            || (sorted_hops[hop_idx].line == line_idx
                                && sorted_hops[hop_idx].col < char_offset))
                    {
                        hop_idx += 1;
                    }
                    while hop_idx < sorted_hops.len()
                        && sorted_hops[hop_idx].line == line_idx
                        && sorted_hops[hop_idx].col == char_offset
                    {
                        resolved_hops.push((x, y, sorted_hops[hop_idx]));
                        hop_idx += 1;
                    }
                }
                // Advance highlight sweep pointer in O(1) amortized time
                while span_idx < highlights.len() && highlights[span_idx].end_byte <= byte_offset {
                    span_idx += 1;
                }
                let mut style =
                    if is_focused && !opts.hop_hints.is_empty() && opts.hop_dim_unmatched {
                        theme.hop_unmatched
                    } else if span_idx < highlights.len()
                        && byte_offset >= highlights[span_idx].start_byte
                    {
                        theme.style_for_capture(&highlights[span_idx].capture)
                    } else if let Some(info) = &oil_info {
                        if info.is_broken_symlink {
                            if info.is_new {
                                theme.diag_error.bold().italic()
                            } else {
                                theme.diag_error
                            }
                        } else if let Some(arrow_byte) = info.link_arrow_byte
                            && byte_offset >= line_start_byte + arrow_byte
                        {
                            theme.hidden
                        } else if info.is_new {
                            theme.git_add.bold().italic()
                        } else if info.is_hidden {
                            theme.hidden
                        } else if info.is_dir {
                            theme.directory
                        } else if info.is_symlink {
                            theme.diag_info
                        } else {
                            theme.normal
                        }
                    } else {
                        theme.normal
                    };

                // GitHub-style full-line diff alpha tint + intraline word emphasis background
                // (preserving syntax foreground colors; visual selection/search/cursor override below).
                if let Some(base_diff_bg) = line_diff_bg {
                    let mut cell_diff_bg = base_diff_bg;
                    if !diff_emphasis.is_empty() {
                        while diff_emph_idx < diff_emphasis.len()
                            && diff_emphasis[diff_emph_idx].end_byte <= byte_offset
                        {
                            diff_emph_idx += 1;
                        }
                        if diff_emph_idx < diff_emphasis.len()
                            && byte_offset >= diff_emphasis[diff_emph_idx].start_byte
                        {
                            cell_diff_bg =
                                diff_emphasis_bg_for(diff_emphasis[diff_emph_idx].kind, theme);
                        }
                    }
                    if style.bg == theme.normal.bg {
                        style.bg = cell_diff_bg;
                    }
                }

                // LSP documentColor background / foreground highlight styles
                if show_doc_colors
                    && !doc_color_is_virtual
                    && !hop_dimmed
                    && let Some(dc) = line_colors.iter().find(|c| {
                        let start = if line_idx == c.line { c.col } else { 0 };
                        let end = if line_idx == c.end_line {
                            c.end_col
                        } else {
                            usize::MAX
                        };
                        char_offset >= start && char_offset < end
                    })
                {
                    let (r, g, b) = (dc.r, dc.g, dc.b);
                    match opts.document_color.style {
                        DocumentColorStyle::Background => {
                            style.bg = Color::Rgb { r, g, b };
                            style.fg = contrast_fg_for_rgb(r, g, b);
                        }
                        DocumentColorStyle::Foreground => {
                            style.fg = Color::Rgb { r, g, b };
                        }
                        DocumentColorStyle::Virtual => {}
                    }
                }

                // Visual selection highlight
                if line_visual_selected
                    || (is_focused
                        && !opts.is_visual_line
                        && !selections.is_empty()
                        && selections
                            .iter()
                            .any(|&(s, e)| abs_char >= s && abs_char <= e))
                {
                    style.bg = theme.selection.bg;
                }

                // Diagnostic squiggly underline (undercurl) for errors, warnings, info, and hints.
                // Highest severity wins when multiple diagnostics overlap the same cell.
                if !buf.diagnostics.is_empty() {
                    let mut best_sev: Option<DiagnosticSeverity> = None;
                    for d in &buf.diagnostics {
                        if line_idx < d.line || line_idx > d.end_line {
                            continue;
                        }
                        let d_start = if line_idx == d.line { d.col } else { 0 };
                        let d_end = if line_idx == d.end_line {
                            d.end_col.max(d_start + 1)
                        } else {
                            usize::MAX
                        };
                        if char_offset >= d_start
                            && char_offset < d_end
                            && best_sev.is_none_or(|cur| d.severity < cur)
                        {
                            best_sev = Some(d.severity);
                        }
                    }
                    if let Some(sev) = best_sev {
                        style.undercurl_color = Some(match sev {
                            DiagnosticSeverity::Error => theme.diag_error.fg,
                            DiagnosticSeverity::Warning => theme.diag_warn.fg,
                            DiagnosticSeverity::Info => theme.diag_info.fg,
                            DiagnosticSeverity::Hint => theme.diag_hint.fg,
                        });
                    }
                }

                // Search match highlight (low-alpha tinted background preserving syntax fg)
                if is_focused
                    && !opts.search_highlight_ranges.is_empty()
                    && opts
                        .search_highlight_ranges
                        .iter()
                        .any(|&(s, e)| abs_char >= s && abs_char < e)
                {
                    style.bg = theme.search_match_bg;
                }

                // Temporary highlight ranges (yank flash / surround `cs` / `:s` preview)
                if is_focused
                    && !opts.highlight_ranges.is_empty()
                    && opts
                        .highlight_ranges
                        .iter()
                        .any(|&(s, e)| abs_char >= s && abs_char < e)
                {
                    style = theme.statusline_mode_visual;
                }

                // Advance sorted cursor sweep pointer in O(1) amortized time.
                // The primary cursor is rendered exclusively by the terminal's hardware cursor
                // (never software-painted with `theme.cursor_primary`), avoiding double-inversion
                // in terminals whose default block cursor inverts the cell's fg/bg (e.g. foot).
                let mut is_secondary_cursor = false;
                if is_focused {
                    while cursor_idx < cursors.len() && cursors[cursor_idx].head < abs_char {
                        cursor_idx += 1;
                    }
                    let mut has_primary = false;
                    let mut has_secondary = false;
                    let mut scan = cursor_idx;
                    while scan < cursors.len() && cursors[scan].head == abs_char {
                        if scan == primary_idx {
                            has_primary = true;
                        } else {
                            has_secondary = true;
                        }
                        scan += 1;
                    }
                    if has_primary {
                        primary_screen_pos = Some((ox + x, y));
                    } else if has_secondary {
                        style = theme.cursor_secondary;
                        is_secondary_cursor = true;
                    } else if visible_col == 0
                        && let Some(is_prim) = concealed_cursor_is_primary.take()
                    {
                        if is_prim {
                            primary_screen_pos = Some((ox + x, y));
                        } else {
                            style = theme.cursor_secondary;
                            is_secondary_cursor = true;
                        }
                    }
                }

                let indent_guide_cell = if show_indent_guides
                    && matches!(ch, ' ' | '\t')
                    && (line_is_blank || visible_col < line_raw_indent)
                {
                    if line_scope_col == Some(visible_col) {
                        Some((opts.indent_guides.scope_ch, theme.indent_guide_scope.fg))
                    } else if visible_col < line_effective_indent && visible_col % indent_sw == 0 {
                        Some((opts.indent_guides.ch, theme.indent_guide.fg))
                    } else {
                        None
                    }
                } else {
                    None
                };

                let (display_ch, cell_style) = if let Some((gch, gfg)) = indent_guide_cell {
                    let mut st = style;
                    if !is_secondary_cursor {
                        st.fg = if hop_dimmed {
                            theme.hop_unmatched.fg
                        } else {
                            gfg
                        };
                    }
                    (gch, st)
                } else if show_invis {
                    match ch {
                        ' ' => {
                            let sym = if char_offset >= trail_start_char {
                                opts.list_chars.trail
                            } else {
                                opts.list_chars.space
                            };
                            let mut st = style;
                            if !is_secondary_cursor {
                                st.fg = theme.line_nr.fg;
                            }
                            (sym, st)
                        }
                        '\t' => {
                            let mut st = style;
                            if !is_secondary_cursor {
                                st.fg = theme.line_nr.fg;
                            }
                            (opts.list_chars.tab, st)
                        }
                        '\u{00a0}' => {
                            let mut st = style;
                            if !is_secondary_cursor {
                                st.fg = theme.line_nr.fg;
                            }
                            (opts.list_chars.nbsp, st)
                        }
                        _ => (ch, style),
                    }
                } else {
                    let display_ch = if ch == '\t' { ' ' } else { ch };
                    (display_ch, style)
                };
                let cw = UnicodeWidthChar::width(display_ch).unwrap_or(0);
                if cw == 2 {
                    if ox + x + 1 < max_x {
                        surface.set(ox + x, y, display_ch, cell_style);
                        surface.set(ox + x + 1, y, '\0', cell_style);
                        x += 2;
                    } else {
                        x += 1;
                    }
                } else if cw == 1 {
                    surface.set(ox + x, y, display_ch, cell_style);
                    x += 1;
                }
            }
            byte_offset += ch.len_utf8();
            char_offset += 1;
            visible_col += 1;
        }

        // Emit any zero-width substitute previews anchored at end-of-line (e.g. `:%s/$/_end/`).
        if !line_clipped_bottom && !line_previews.is_empty() {
            let eol_char = line_start_char + char_offset;
            while preview_idx < line_previews.len()
                && line_previews[preview_idx].end_char <= eol_char
                && !(line_previews[preview_idx].start_char == eol_char
                    && line_previews[preview_idx].end_char == eol_char)
            {
                preview_idx += 1;
            }
            while preview_idx < line_previews.len()
                && line_previews[preview_idx].start_char == eol_char
                && line_previews[preview_idx].end_char == eol_char
            {
                emit_preview(
                    &line_previews[preview_idx].replacement,
                    surface,
                    &mut next_wrap_idx,
                    &mut screen_row,
                    &mut y,
                    &mut x,
                    &mut visible_col,
                    &mut line_clipped_bottom,
                );
                preview_idx += 1;
                if line_clipped_bottom {
                    break;
                }
            }
        }

        // Render virtual indent guides on blank lines (beyond actual line characters)
        if !line_clipped_bottom && show_indent_guides && line_is_blank {
            let max_col = line_effective_indent.max(line_scope_col.map_or(0, |c| c + 1));
            for col in visible_col..max_col {
                let guide = if line_scope_col == Some(col) {
                    Some((opts.indent_guides.scope_ch, theme.indent_guide_scope.fg))
                } else if col < line_effective_indent && col % indent_sw == 0 {
                    Some((opts.indent_guides.ch, theme.indent_guide.fg))
                } else {
                    None
                };
                if let Some((gch, gfg)) = guide {
                    let sx_opt = if wrap {
                        if col < text_w {
                            Some(gutter_w + col as u16)
                        } else {
                            None
                        }
                    } else if col >= buf.scroll_col {
                        let sx = gutter_w + (col - buf.scroll_col) as u16;
                        (sx < w).then_some(sx)
                    } else {
                        None
                    };
                    if let Some(sx) = sx_opt {
                        let mut st = theme.normal;
                        if line_visual_selected {
                            st.bg = theme.selection.bg;
                        }
                        st.fg = if hop_dimmed {
                            theme.hop_unmatched.fg
                        } else {
                            gfg
                        };
                        surface.set(ox + sx, y, gch, st);
                    }
                }
            }
        }

        // Render cursors positioned at end-of-line (e.g., empty line, Insert mode EOL, or CRLF)
        if !line_clipped_bottom {
            if !sorted_hops.is_empty() {
                while hop_idx < sorted_hops.len()
                    && (sorted_hops[hop_idx].line < line_idx
                        || (sorted_hops[hop_idx].line == line_idx
                            && sorted_hops[hop_idx].col < char_offset))
                {
                    hop_idx += 1;
                }
                while hop_idx < sorted_hops.len()
                    && sorted_hops[hop_idx].line == line_idx
                    && sorted_hops[hop_idx].col == char_offset
                {
                    if x < w {
                        resolved_hops.push((x, y, sorted_hops[hop_idx]));
                    }
                    hop_idx += 1;
                }
            }
            if is_focused {
                let eol_char = line_start_char + char_offset;
                let line_end_char = line_start_char + line_slice.len_chars();
                while cursor_idx < cursors.len() && cursors[cursor_idx].head < eol_char {
                    cursor_idx += 1;
                }
                let mut has_primary = false;
                let mut has_secondary = false;
                let mut scan = cursor_idx;
                while scan < cursors.len()
                    && (cursors[scan].head == eol_char
                        || (cursors[scan].head > eol_char && cursors[scan].head < line_end_char))
                {
                    if scan == primary_idx {
                        has_primary = true;
                    } else {
                        has_secondary = true;
                    }
                    scan += 1;
                }
                if has_primary || has_secondary {
                    if wrap && x >= w {
                        if screen_row + 1 < text_height {
                            screen_row += 1;
                            y = oy + screen_row as u16;
                            x = gutter_w;
                        } else {
                            x = w.saturating_sub(1);
                        }
                    }
                    if x < w {
                        if has_primary {
                            primary_screen_pos = Some((ox + x, y));
                        } else {
                            surface.set(ox + x, y, ' ', theme.cursor_secondary);
                        }
                    }
                } else if let Some(is_prim) = concealed_cursor_is_primary.take()
                    && x < w
                {
                    if is_prim {
                        primary_screen_pos = Some((ox + x, y));
                    } else {
                        surface.set(ox + x, y, ' ', theme.cursor_secondary);
                    }
                }
            }

            // Fold indicator badge on closed fold header lines
            if let Some(fold_end) = buf.fold_end_at(line_idx) {
                let hidden = fold_end.saturating_sub(line_idx);
                let badge = format!(" \u{22ef} (+{hidden} lines)");
                let badge_st = Style {
                    bg: line_diff_bg.unwrap_or(theme.line_nr.bg),
                    ..theme.line_nr
                };
                surface.put_str(ox + x, y, &badge, badge_st, max_x);
            }

            // Inline virtual diagnostic text at end of line
            if opts.virtual_text.enabled
                && !buf.diagnostics.is_empty()
                && (!opts.virtual_text.current_line || (is_focused && line_idx == primary_line))
            {
                let diag = buf
                    .diagnostics
                    .iter()
                    .filter(|d| {
                        d.line == line_idx
                            && opts
                                .virtual_text
                                .min_severity
                                .is_none_or(|min| d.severity <= min)
                    })
                    .min_by_key(|d| d.severity);
                if let Some(diag) = diag {
                    let start_x = x.saturating_add(1);
                    if start_x.saturating_add(3) < w {
                        let st = match diag.severity {
                            DiagnosticSeverity::Error => theme.diag_error,
                            DiagnosticSeverity::Warning => theme.diag_warn,
                            DiagnosticSeverity::Info => theme.diag_info,
                            DiagnosticSeverity::Hint => theme.diag_hint,
                        };
                        let show_source = match opts.virtual_text.source {
                            VirtualTextSource::Never => false,
                            VirtualTextSource::Always => true,
                            VirtualTextSource::IfMany => {
                                let mut first_src: Option<&str> = None;
                                buf.diagnostics.iter().any(|d| {
                                    if let Some(src) = d.source.as_deref() {
                                        if let Some(first) = first_src {
                                            first != src
                                        } else {
                                            first_src = Some(src);
                                            false
                                        }
                                    } else {
                                        false
                                    }
                                })
                            }
                        };
                        let spacing = " ".repeat(opts.virtual_text.spacing);
                        let prefix = if opts.virtual_text.prefix.is_empty() {
                            String::new()
                        } else {
                            format!("{} ", opts.virtual_text.prefix)
                        };
                        let msg = if show_source
                            && let Some(src) = diag.source.as_deref().filter(|s| !s.is_empty())
                        {
                            format!("{spacing}{prefix}{src}: {}", diag.message)
                        } else {
                            format!("{spacing}{prefix}{}", diag.message)
                        };
                        surface.put_str(ox + start_x, y, &msg, st, max_x);
                    }
                }
            }
            screen_row += 1;
        } else if is_focused && line_idx == primary_line && primary_screen_pos.is_none() {
            // Single wrapped line exceeded viewport height before reaching the primary cursor:
            // keep the cursor visible at the bottom-right cell rather than hiding it.
            let fx = w.saturating_sub(1);
            let fy = oy + (text_height - 1) as u16;
            primary_screen_pos = Some((ox + fx, fy));
        }
        line_idx += 1;
    }

    // 3b. Render `hop.nvim` jump hint overlays at their exact rendered screen coordinates
    //     (automatically accounts for line wrapping, tabs, horizontal scroll, and Oil conceal).
    for (x0, y, hint) in resolved_hops {
        let chars: Vec<char> = hint.label.chars().collect();
        if chars.len() == 1 {
            if x0 < w {
                surface.set(ox + x0, y, chars[0], theme.hop_next_key);
            }
        } else if chars.len() >= 2 {
            if x0 < w {
                surface.set(ox + x0, y, chars[0], theme.hop_next_key1);
            }
            if x0 + 1 < w {
                surface.set(ox + x0 + 1, y, chars[1], theme.hop_next_key2);
            }
        }
    }

    primary_screen_pos
}

/// Builds the displayed single-line text after applying inline `SubstitutePreview`
/// replacements on `line_slice`, used to compute accurate word-wrap breakpoints.
fn build_previewed_line_text(
    line_slice: vee_core::RopeSlice<'_>,
    line_start_char: usize,
    previews: &[SubstitutePreview],
) -> String {
    let mut out = String::with_capacity(line_slice.len_bytes());
    let mut pidx = 0usize;
    let mut char_off = 0usize;
    for ch in line_slice.chars() {
        if ch == '\n' || ch == '\r' {
            break;
        }
        let abs = line_start_char + char_off;
        while pidx < previews.len()
            && previews[pidx].end_char <= abs
            && !(previews[pidx].start_char == abs && previews[pidx].end_char == abs)
        {
            pidx += 1;
        }
        while pidx < previews.len()
            && previews[pidx].start_char == abs
            && previews[pidx].end_char == abs
        {
            for pch in previews[pidx].replacement.chars() {
                match pch {
                    '\n' => out.push('↵'),
                    '\r' => {}
                    '\t' => out.push(' '),
                    other => out.push(other),
                }
            }
            pidx += 1;
        }
        if pidx < previews.len()
            && previews[pidx].start_char <= abs
            && abs < previews[pidx].end_char
        {
            if previews[pidx].start_char == abs {
                for pch in previews[pidx].replacement.chars() {
                    match pch {
                        '\n' => out.push('↵'),
                        '\r' => {}
                        '\t' => out.push(' '),
                        other => out.push(other),
                    }
                }
            }
            char_off += 1;
            continue;
        }
        out.push(ch);
        char_off += 1;
    }
    let eol = line_start_char + char_off;
    while pidx < previews.len()
        && previews[pidx].end_char <= eol
        && !(previews[pidx].start_char == eol && previews[pidx].end_char == eol)
    {
        pidx += 1;
    }
    while pidx < previews.len()
        && previews[pidx].start_char == eol
        && previews[pidx].end_char == eol
    {
        for pch in previews[pidx].replacement.chars() {
            match pch {
                '\n' => out.push('↵'),
                '\r' => {}
                '\t' => out.push(' '),
                other => out.push(other),
            }
        }
        pidx += 1;
    }
    out
}

/// Renders the global bottom statusline and command-line / message line.
pub fn render_statusline_and_cmdline(
    surface: &mut Surface,
    buf: &Buffer,
    theme: &Theme,
    opts: &ViewportOptions,
) {
    let w = surface.width;
    let h = surface.height;
    let min_h = if opts.hide_cmdline { 2 } else { 3 };
    if w == 0 || h < min_h {
        return;
    }
    let (primary_line, primary_col) = buf.cursor_line_col(buf.cursors.primary().head);

    if opts.hide_cmdline {
        let bottom_y = h - 1;
        if let Some(cmd) = &opts.cmdline {
            for x in 0..w {
                surface.set(x, bottom_y, ' ', theme.cmdline);
            }
            surface.put_str(0, bottom_y, cmd, theme.cmdline, w);
        } else {
            render_statusline(
                surface,
                buf,
                theme,
                opts,
                primary_line,
                primary_col,
                bottom_y,
            );
        }
    } else {
        // 4. Statusline (row h - 2)
        render_statusline(surface, buf, theme, opts, primary_line, primary_col, h - 2);

        // 5. Command-line / message line (row h - 1)
        let cmd_y = h - 1;
        if let Some(cmd) = &opts.cmdline {
            surface.put_str(0, cmd_y, cmd, theme.cmdline, w);
        } else if !opts.status_message.is_empty() {
            surface.put_str(0, cmd_y, &opts.status_message, theme.cmdline, w);
        }
    }
}

fn render_statusline(
    surface: &mut Surface,
    buf: &Buffer,
    theme: &Theme,
    opts: &ViewportOptions,
    line: usize,
    col: usize,
    y: u16,
) {
    if opts.lualine.enabled {
        render_lualine(surface, buf, theme, opts, line, col, y);
        return;
    }
    let w = surface.width;
    for x in 0..w {
        surface.set(x, y, ' ', theme.statusline);
    }

    let mode_style = match opts.mode_name.as_str() {
        "INSERT" => theme.statusline_mode_insert,
        "VISUAL" | "V-LINE" | "V-BLOCK" => theme.statusline_mode_visual,
        "COMMAND" => theme.statusline_mode_command,
        "REPLACE" => theme.statusline_mode_replace,
        _ => theme.statusline_mode_normal,
    };

    let mode_badge = format!(" {} ", opts.mode_name);
    let mut x = surface.put_str(0, y, &mode_badge, mode_style, w);

    let modified = if buf.dirty { " [+]" } else { "" };
    let name = format!(" {}{}", buf.kind.display_name(), modified);
    x = surface.put_str(x, y, &name, theme.statusline.bold(), w);

    if let Some(branch) = &opts.git_branch {
        let br = format!("  {branch}");
        x = surface.put_str(x, y, &br, theme.statusline, w);
    }

    if buf.cursors.is_multi() {
        let mc = format!("  [{} cursors]", buf.cursors.len());
        surface.put_str(x, y, &mc, theme.statusline_mode_visual, w);
    }

    let errors = buf
        .diagnostics
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Error)
        .count();
    let warns = buf
        .diagnostics
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Warning)
        .count();
    let diag_str = if errors > 0 || warns > 0 {
        format!("E:{errors} W:{warns}  ")
    } else {
        String::new()
    };

    let search_str = opts
        .search_count
        .filter(|&(_, total)| total > 0)
        .map(|(curr, total)| format!("{curr}/{total}  "))
        .unwrap_or_default();
    let count_str = opts
        .active_count
        .map(|n| format!("{n}×  "))
        .unwrap_or_default();
    let lang = buf.language.as_deref().unwrap_or("plain");
    let loc = match &opts.linked {
        Some(ld) => ld.format_location(line, col),
        None => format!("{}:{}", line + 1, col + 1),
    };
    let right = format!("{search_str}{count_str}{diag_str}{lang}  {loc} ");
    let right_len = right.chars().count() as u16;
    if right_len < w {
        surface.put_str(w - right_len, y, &right, theme.statusline, w);
    }
}

/// Single row in the Grapple quick-list overlay.
#[derive(Debug, Clone)]
pub struct GrappleItem {
    pub quick_key: Option<char>,
    pub display_path: String,
    pub name: Option<String>,
    pub is_current: bool,
    pub exists: bool,
    pub icon: Option<(String, Option<crossterm::style::Color>)>,
}

/// Semantic kind of a completion item, covering all 25 LSP 3.17 `CompletionItemKind`
/// variants plus non-LSP sources (`Buffer`, `PathFile`, `PathDir`, `Cmdline`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionKind {
    // LSP 3.17 CompletionItemKind (1..=25)
    Text,
    Method,
    Function,
    Constructor,
    Field,
    Variable,
    Class,
    Interface,
    Module,
    Property,
    Unit,
    Value,
    Enum,
    Keyword,
    Snippet,
    Color,
    File,
    Reference,
    Folder,
    EnumMember,
    Constant,
    Struct,
    Event,
    Operator,
    TypeParameter,
    // Non-LSP sources
    Buffer,
    PathFile,
    PathDir,
    Cmdline,
    Spell,
}

impl CompletionKind {
    /// Returns the Nerd Font icon for this completion kind (matching `lspkind.nvim` default preset,
    /// with per-file devicons for `PathFile`).
    pub fn icon(self, label: &str) -> char {
        match self {
            Self::Text => '󰉿',
            Self::Method => '󰆧',
            Self::Function => '󰊕',
            Self::Constructor => '',
            Self::Field => '󰜢',
            Self::Variable => '󰀫',
            Self::Class => '󰠱',
            Self::Interface => '',
            Self::Module => '',
            Self::Property => '󰜢',
            Self::Unit => '󰑭',
            Self::Value => '󰎠',
            Self::Enum => '',
            Self::Keyword => '󰌋',
            Self::Snippet => '',
            Self::Color => '󰏘',
            Self::File => '󰈙',
            Self::Reference => '󰈇',
            Self::Folder => '󰉋',
            Self::EnumMember => '',
            Self::Constant => '󰏿',
            Self::Struct => '󰙅',
            Self::Event => '',
            Self::Operator => '󰆕',
            Self::TypeParameter => '',
            Self::Buffer => '󰦪',
            Self::PathFile => icons::file_icon(label.trim_end_matches('/')).glyph,
            Self::PathDir => '󰉋',
            Self::Cmdline => '',
            Self::Spell => '󰓆',
        }
    }

    /// Short type label displayed before the suggestion (`<icon> <type> <suggestion>`).
    pub fn label(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::Method => "Method",
            Self::Function => "Fn",
            Self::Constructor => "Ctor",
            Self::Field => "Field",
            Self::Variable => "Var",
            Self::Class => "Class",
            Self::Interface => "Iface",
            Self::Module => "Mod",
            Self::Property => "Prop",
            Self::Unit => "Unit",
            Self::Value => "Val",
            Self::Enum => "Enum",
            Self::Keyword => "Key",
            Self::Snippet => "Snip",
            Self::Color => "Color",
            Self::File => "File",
            Self::Reference => "Ref",
            Self::Folder => "Dir",
            Self::EnumMember => "Item",
            Self::Constant => "Const",
            Self::Struct => "Struct",
            Self::Event => "Event",
            Self::Operator => "Op",
            Self::TypeParameter => "TypeP",
            Self::Buffer => "Buf",
            Self::PathFile => "Path",
            Self::PathDir => "Dir",
            Self::Cmdline => "Cmd",
            Self::Spell => "Spell",
        }
    }

    /// Theme-adaptive foreground style matching `gruvbox.nvim`'s `CmpItemKind*` highlight groups.
    pub fn style(self, theme: &Theme, label: &str) -> Style {
        let fg = match self {
            Self::Method
            | Self::Function
            | Self::Unit
            | Self::Field
            | Self::Module
            | Self::Property
            | Self::File
            | Self::Folder
            | Self::PathDir => theme.diag_info.fg,
            Self::PathFile => icons::file_icon(label.trim_end_matches('/')).color,
            Self::Constructor
            | Self::Class
            | Self::Interface
            | Self::Enum
            | Self::Struct
            | Self::TypeParameter => theme.style_for_capture("type").fg,
            Self::Text | Self::Variable | Self::Value | Self::Constant | Self::Operator => {
                theme.style_for_capture("operator").fg
            }
            Self::Keyword | Self::Event | Self::Reference | Self::Color => {
                theme.style_for_capture("constant").fg
            }
            Self::Snippet | Self::Spell => theme.style_for_capture("string").fg,
            Self::EnumMember | Self::Buffer => theme.diag_hint.fg,
            Self::Cmdline => theme.style_for_capture("keyword").fg,
        };
        Style {
            fg,
            bg: theme.float_bg.bg,
            ..Style::default()
        }
    }
}

/// A single styled item rendered in `Overlay::Completion`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionOverlayItem {
    pub label: String,
    pub detail: String,
    pub kind: CompletionKind,
}

/// Floating buffer-backed overlays (Telescope finder, LSP hover, completion, oil confirm, grapple).
#[derive(Debug, Clone)]
pub enum Overlay {
    /// Telescope / fff-style 3-pane floating modal (Prompt + Results + Preview).
    Finder {
        title: String,
        prompt: String,
        /// Char index of the cursor within `prompt`.
        prompt_cursor: usize,
        /// Optional right-aligned hint inside the prompt box (e.g. `"<S-Tab> plain"`).
        prompt_hint: Option<String>,
        results: Vec<FinderResultItem>,
        selected: usize,
        preview_title: String,
        preview_lines: Vec<String>,
        preview_start_line: Option<usize>,
        preview_highlight_line: Option<usize>,
        preview_highlights: Vec<HighlightSpan>,
        layout: FinderLayout,
    },
    /// Floating text popup (LSP hover, git hunk preview, oil help).
    Popup { title: String, lines: Vec<String> },
    /// Completion menu anchored near cursor (`<icon> <type> <suggestion> [detail]`).
    Completion {
        items: Vec<CompletionOverlayItem>,
        selected: usize,
        prefix: String,
        anchor_x: u16,
        anchor_y: u16,
    },
    /// Confirmation modal (e.g., `vee-oil` filesystem operations).
    Confirm { title: String, lines: Vec<String> },
    /// `grapple.nvim` per-branch quick list menu.
    Grapple {
        title: String,
        footer: String,
        items: Vec<GrappleItem>,
        selected: usize,
        width: f32,
        height: f32,
        border: BorderStyle,
    },
}

type BoxRect = (u16, u16, u16, u16);

fn compute_finder_rects(w: u16, h: u16, layout: &FinderLayout) -> (BoxRect, Option<BoxRect>) {
    let w_frac = layout.width.clamp(0.1, 1.0);
    let h_frac = layout.height.clamp(0.1, 1.0);
    let box_w = ((w as f32 * w_frac).round() as u16).max(20).min(w);
    let box_h = ((h as f32 * h_frac).round() as u16).max(8).min(h);
    let x0 = (w.saturating_sub(box_w)) / 2;
    let y0 = (h.saturating_sub(box_h)) / 2;

    // Effective preview position (respects `flex_size` like fff.lua)
    let eff_preview = match layout.preview_position {
        PreviewPosition::Right | PreviewPosition::Left
            if layout.flex_size > 0 && box_w < layout.flex_size =>
        {
            if box_h >= 12 {
                PreviewPosition::Top
            } else {
                PreviewPosition::None
            }
        }
        other => other,
    };

    let p_frac = layout.preview_size.clamp(0.0, 0.85);
    match eff_preview {
        PreviewPosition::None => ((x0, y0, box_w, box_h), None),
        PreviewPosition::Right => {
            let pw = ((box_w as f32 * p_frac).round() as u16)
                .max(10)
                .min(box_w.saturating_sub(10));
            let mw = box_w.saturating_sub(pw);
            ((x0, y0, mw, box_h), Some((x0 + mw, y0, pw, box_h)))
        }
        PreviewPosition::Left => {
            let pw = ((box_w as f32 * p_frac).round() as u16)
                .max(10)
                .min(box_w.saturating_sub(10));
            let mw = box_w.saturating_sub(pw);
            ((x0 + pw, y0, mw, box_h), Some((x0, y0, pw, box_h)))
        }
        PreviewPosition::Top => {
            let ph = ((box_h as f32 * p_frac).round() as u16)
                .max(4)
                .min(box_h.saturating_sub(6));
            let mh = box_h.saturating_sub(ph);
            ((x0, y0 + ph, box_w, mh), Some((x0, y0, box_w, ph)))
        }
        PreviewPosition::Bottom => {
            let ph = ((box_h as f32 * p_frac).round() as u16)
                .max(4)
                .min(box_h.saturating_sub(6));
            let mh = box_h.saturating_sub(ph);
            ((x0, y0, box_w, mh), Some((x0, y0 + mh, box_w, ph)))
        }
    }
}

/// Returns the inner drawable rectangle of the Finder preview pane (inside its border),
/// or `None` when the surface is too small or the preview pane is hidden.
pub fn finder_preview_inner_rect(w: u16, h: u16, layout: &FinderLayout) -> Option<Rect> {
    if w < 10 || h < 6 {
        return None;
    }
    let (_, prev) = compute_finder_rects(w, h, layout);
    let (px, py, pw, ph) = prev?;
    let iw = pw.saturating_sub(2);
    let ih = ph.saturating_sub(2);
    if iw == 0 || ih == 0 {
        return None;
    }
    Some(Rect::new(px + 1, py + 1, iw, ih))
}

pub fn render_overlay(
    surface: &mut Surface,
    overlay: &Overlay,
    theme: &Theme,
) -> Option<(u16, u16)> {
    let w = surface.width;
    let h = surface.height;
    if w < 10 || h < 6 {
        return None;
    }

    match overlay {
        Overlay::Finder {
            title,
            prompt,
            prompt_cursor,
            prompt_hint,
            results,
            selected,
            preview_title,
            preview_lines,
            preview_start_line,
            preview_highlight_line,
            preview_highlights,
            layout,
        } => {
            let (main_rect, prev_rect) = compute_finder_rects(w, h, layout);

            let (mx, my, mw, mh) = main_rect;
            let prompt_h: u16 = 3;
            let res_h = mh.saturating_sub(prompt_h);
            let (prompt_y, res_y) = match layout.prompt_position {
                PromptPosition::Top => (my, my + prompt_h),
                PromptPosition::Bottom => (my + res_h, my),
            };

            let is_grouped_grep = !results.is_empty() && results.iter().all(|r| r.grep.is_some());
            let (prompt_box_title, results_box_title): (&str, Cow<'_, str>) =
                if is_grouped_grep || prompt_hint.is_some() {
                    if layout.prompt_position == PromptPosition::Bottom {
                        ("", Cow::Borrowed(title.as_str()))
                    } else {
                        (
                            title.as_str(),
                            Cow::Owned(format!("Results ({})", results.len())),
                        )
                    }
                } else {
                    (
                        title.as_str(),
                        Cow::Owned(format!("Results ({})", results.len())),
                    )
                };

            // Prompt box
            surface.draw_box_styled(
                mx,
                prompt_y,
                mw,
                prompt_h,
                prompt_box_title,
                theme.finder_bg,
                theme.finder_border,
                theme.finder_title,
                layout.border,
            );
            let prompt_right_limit = if let Some(hint) = prompt_hint.as_deref() {
                let hint_w = hint.chars().count() as u16;
                let inner_right = mx + mw.saturating_sub(2);
                if inner_right > mx + 2 + hint_w + 2 {
                    let hint_x = inner_right - hint_w;
                    let hint_style = Style {
                        fg: theme.line_nr.fg,
                        bg: theme.finder_bg.bg,
                        ..Style::default()
                    };
                    surface.put_str(hint_x, prompt_y + 1, hint, hint_style, inner_right);
                    hint_x.saturating_sub(1)
                } else {
                    mx + mw.saturating_sub(1)
                }
            } else {
                mx + mw.saturating_sub(1)
            };
            let input_start_x = surface.put_str(
                mx + 2,
                prompt_y + 1,
                &layout.prompt_prefix,
                theme.finder_prompt,
                prompt_right_limit,
            );
            let avail_w = prompt_right_limit.saturating_sub(input_start_x) as usize;
            let cursor_x = if avail_w == 0 {
                input_start_x.min(w.saturating_sub(1))
            } else {
                let mut cursor_col = 0usize;
                for ch in prompt.chars().take(*prompt_cursor) {
                    if ch == '\n' || ch == '\r' {
                        break;
                    }
                    cursor_col += UnicodeWidthChar::width(ch).unwrap_or(0);
                }
                let min_scroll_col = cursor_col.saturating_sub(avail_w.saturating_sub(1));
                let mut scroll_col = 0usize;
                let mut start_byte = 0usize;
                if min_scroll_col > 0 {
                    for (byte_idx, ch) in prompt.char_indices() {
                        if scroll_col >= min_scroll_col {
                            break;
                        }
                        if ch == '\n' || ch == '\r' {
                            break;
                        }
                        scroll_col += UnicodeWidthChar::width(ch).unwrap_or(0);
                        start_byte = byte_idx + ch.len_utf8();
                    }
                }
                surface.put_str(
                    input_start_x,
                    prompt_y + 1,
                    &prompt[start_byte..],
                    theme.finder_prompt,
                    prompt_right_limit,
                );
                let rel_col = cursor_col.saturating_sub(scroll_col) as u16;
                input_start_x
                    .saturating_add(rel_col)
                    .min(prompt_right_limit.saturating_sub(1))
                    .min(w.saturating_sub(1))
            };
            let finder_cursor = Some((cursor_x, (prompt_y + 1).min(h.saturating_sub(1))));

            // Results box
            surface.draw_box_styled(
                mx,
                res_y,
                mw,
                res_h,
                &results_box_title,
                theme.finder_bg,
                theme.finder_border,
                theme.finder_title,
                layout.border,
            );
            let visible_rows = res_h.saturating_sub(2) as usize;
            let pointer_width = layout.pointer.chars().count();
            let unselected_prefix: String = " ".repeat(pointer_width);
            let bar_start_x = mx + 2;
            let bar_end_x = mx + mw.saturating_sub(2);
            let num_fg = theme.style_for_capture("constant.numeric").fg;

            if is_grouped_grep {
                #[derive(Clone, Copy)]
                enum GrepRow {
                    FileHeader { first_item_idx: usize },
                    Match { item_idx: usize },
                }

                // Group consecutive matches sharing the same relative path under a file header.
                let mut rows: Vec<GrepRow> = Vec::with_capacity(results.len() + 16);
                let mut idx = 0usize;
                while idx < results.len() {
                    let group_path = results[idx]
                        .grep
                        .as_ref()
                        .map(|g| g.relative_path.as_str())
                        .unwrap_or("");
                    let start = idx;
                    while idx < results.len()
                        && results[idx]
                            .grep
                            .as_ref()
                            .map(|g| g.relative_path.as_str())
                            .unwrap_or("")
                            == group_path
                    {
                        idx += 1;
                    }
                    match layout.results_order {
                        ResultsOrder::TopToBottom => {
                            rows.push(GrepRow::FileHeader {
                                first_item_idx: start,
                            });
                            for item_idx in start..idx {
                                rows.push(GrepRow::Match { item_idx });
                            }
                        }
                        ResultsOrder::BottomToTop => {
                            for item_idx in start..idx {
                                rows.push(GrepRow::Match { item_idx });
                            }
                            // In BottomToTop, pushing the header after its group places it
                            // visually directly above the group's matches.
                            rows.push(GrepRow::FileHeader {
                                first_item_idx: start,
                            });
                        }
                    }
                }

                let selected_row_idx = rows
                    .iter()
                    .position(
                        |r| matches!(r, GrepRow::Match { item_idx } if *item_idx == *selected),
                    )
                    .unwrap_or(0);
                let mut scroll = if selected_row_idx >= visible_rows {
                    selected_row_idx - visible_rows + 1
                } else {
                    0
                };
                // Keep the file header directly adjacent to the selected match visible when possible.
                match layout.results_order {
                    ResultsOrder::BottomToTop => {
                        if visible_rows > 1
                            && selected_row_idx + 1 < rows.len()
                            && matches!(rows[selected_row_idx + 1], GrepRow::FileHeader { .. })
                            && selected_row_idx + 1 == scroll + visible_rows
                        {
                            scroll += 1;
                        }
                    }
                    ResultsOrder::TopToBottom => {
                        if visible_rows > 1
                            && selected_row_idx > 0
                            && matches!(rows[selected_row_idx - 1], GrepRow::FileHeader { .. })
                            && scroll == selected_row_idx
                        {
                            scroll -= 1;
                        }
                    }
                }

                // Compute a consistent `:line:col` column width across visible match rows.
                let mut max_loc_w: usize = 7;
                for row in rows.iter().skip(scroll).take(visible_rows) {
                    if let GrepRow::Match { item_idx } = row
                        && let Some(g) = &results[*item_idx].grep
                    {
                        let w = format!(":{}:{}", g.line_number, g.col_number).len();
                        if w > max_loc_w {
                            max_loc_w = w;
                        }
                    }
                }
                let loc_col_w = (max_loc_w + 2).min(14);

                for (i, row) in rows.iter().skip(scroll).take(visible_rows).enumerate() {
                    let row_y = match layout.results_order {
                        ResultsOrder::BottomToTop => res_y + res_h.saturating_sub(2) - i as u16,
                        ResultsOrder::TopToBottom => res_y + 1 + i as u16,
                    };
                    match *row {
                        GrepRow::FileHeader { first_item_idx } => {
                            let item = &results[first_item_idx];
                            let st = theme.finder_bg;
                            let mut cx = bar_start_x;

                            // Optional git status sign
                            let git_sign = item.git_status.as_deref().and_then(|s| match s {
                                "untracked" | "ignored" => Some(('┆', theme.git_change.fg)),
                                "modified" => Some(('┃', theme.diag_warn.fg)),
                                "staged_new" | "staged_modified" => Some(('┃', theme.git_add.fg)),
                                "deleted" | "staged_deleted" => Some(('▁', theme.git_delete.fg)),
                                "renamed" => Some(('┃', theme.diag_info.fg)),
                                _ => None,
                            });
                            if let Some((sign_ch, sign_fg)) = git_sign
                                && cx + 1 < bar_end_x
                            {
                                let sign_style = Style {
                                    fg: sign_fg,
                                    bg: st.bg,
                                    bold: false,
                                    ..Style::default()
                                };
                                surface.set(cx, row_y, sign_ch, sign_style);
                                surface.set(cx + 1, row_y, ' ', st);
                                cx += 2;
                            }

                            // Nerd Font devicon
                            if layout.nerd_font
                                && let Some(path) = &item.path
                            {
                                let devicon = icons::file_icon(path);
                                let icon_style = Style {
                                    fg: devicon.color,
                                    bg: st.bg,
                                    bold: false,
                                    ..Style::default()
                                };
                                if cx < bar_end_x {
                                    surface.set(cx, row_y, devicon.glyph, icon_style);
                                    cx += 1;
                                }
                                if cx < bar_end_x {
                                    surface.set(cx, row_y, ' ', icon_style);
                                    cx += 1;
                                }
                            }

                            // Basename in primary fg + parent dir dimmed
                            let rel = item
                                .grep
                                .as_ref()
                                .map(|g| g.relative_path.as_str())
                                .unwrap_or(item.display.as_str());
                            if let Some((dir, file)) = rel.rsplit_once('/') {
                                cx = surface.put_str(cx, row_y, file, st, bar_end_x);
                                let dir_style = Style {
                                    fg: theme.line_nr.fg,
                                    bg: st.bg,
                                    ..Style::default()
                                };
                                if cx + 1 < bar_end_x {
                                    surface.set(cx, row_y, ' ', st);
                                    cx += 1;
                                    cx = surface.put_str(cx, row_y, dir, dir_style, bar_end_x);
                                }
                            } else {
                                cx = surface.put_str(cx, row_y, rel, st, bar_end_x);
                            }

                            // Frecency indicator right after directory
                            if let Some((emoji, score)) = item.frecency {
                                let score_str = score.to_string();
                                let emoji_w: u16 = if emoji == '•' { 1 } else { 2 };
                                if cx + 1 + emoji_w + score_str.len() as u16 <= bar_end_x {
                                    surface.set(cx, row_y, ' ', st);
                                    cx += 1;
                                    let frec_style = Style {
                                        fg: num_fg,
                                        bg: st.bg,
                                        bold: false,
                                        ..Style::default()
                                    };
                                    surface.set(cx, row_y, emoji, frec_style);
                                    if emoji_w == 2 {
                                        surface.set(cx + 1, row_y, '\0', frec_style);
                                    }
                                    cx += emoji_w;
                                    surface.put_str(cx, row_y, &score_str, frec_style, bar_end_x);
                                }
                            }
                        }
                        GrepRow::Match { item_idx } => {
                            let item = &results[item_idx];
                            let Some(grep) = &item.grep else {
                                continue;
                            };
                            let is_sel = item_idx == *selected;
                            let st = if is_sel {
                                theme.finder_selected
                            } else {
                                theme.finder_bg
                            };
                            if is_sel {
                                for fx in bar_start_x..bar_end_x {
                                    surface.set(fx, row_y, ' ', st);
                                }
                            }
                            let mut cx = bar_start_x;

                            // 1-space indent under file header (or pointer if configured)
                            if !layout.pointer.is_empty() {
                                let prefix = if is_sel {
                                    layout.pointer.as_str()
                                } else {
                                    unselected_prefix.as_str()
                                };
                                cx = surface.put_str(cx, row_y, prefix, st, bar_end_x);
                            } else if cx < bar_end_x {
                                surface.set(cx, row_y, ' ', st);
                                cx += 1;
                            }

                            // `:line:col` in muted line_nr color, padded to `loc_col_w`
                            let loc = format!(":{}:{}", grep.line_number, grep.col_number);
                            let loc_style = Style {
                                fg: theme.line_nr.fg,
                                bg: st.bg,
                                ..Style::default()
                            };
                            let loc_start = cx;
                            cx = surface.put_str(cx, row_y, &loc, loc_style, bar_end_x);
                            let target_code_x = (loc_start + loc_col_w as u16).min(bar_end_x);
                            while cx < target_code_x {
                                surface.set(cx, row_y, ' ', st);
                                cx += 1;
                            }

                            // Expand tabs and render syntax + match highlighted line content
                            let avail_w = bar_end_x.saturating_sub(cx) as usize;
                            if avail_w == 0 {
                                continue;
                            }
                            let mut cells: Vec<(char, usize, usize)> =
                                Vec::with_capacity(grep.line_content.len());
                            let mut total_w = 0usize;
                            let first_match_byte = grep.match_ranges.first().map(|&(s, _)| s);
                            let mut first_match_col: Option<usize> = None;
                            for (b, ch) in grep.line_content.char_indices() {
                                if first_match_col.is_none()
                                    && first_match_byte.is_some_and(|mb| b >= mb)
                                {
                                    first_match_col = Some(total_w);
                                }
                                if ch == '\t' {
                                    let tab_spaces = 4 - (total_w % 4);
                                    for _ in 0..tab_spaces {
                                        cells.push((' ', b, 1));
                                        total_w += 1;
                                    }
                                } else if !ch.is_control() {
                                    let w = ch.width().unwrap_or(1).max(1);
                                    cells.push((ch, b, w));
                                    total_w += w;
                                }
                            }

                            // If deep indentation pushes the first match past the right edge,
                            // scroll horizontally so the match stays visible.
                            let skip_cols = if let Some(mc) = first_match_col
                                && mc + 6 > avail_w
                            {
                                mc.saturating_sub(avail_w / 3)
                            } else {
                                0
                            };

                            if skip_cols > 0 && cx < bar_end_x {
                                surface.set(cx, row_y, '…', loc_style);
                                cx += 1;
                            }
                            let remaining_w = bar_end_x.saturating_sub(cx) as usize;
                            let needs_ellipsis =
                                total_w.saturating_sub(skip_cols) > remaining_w && remaining_w >= 4;
                            let content_limit_x = if needs_ellipsis {
                                bar_end_x.saturating_sub(3)
                            } else {
                                bar_end_x
                            };

                            let is_in_match = |byte_idx: usize| -> bool {
                                grep.match_ranges
                                    .iter()
                                    .any(|&(ms, me)| byte_idx >= ms && byte_idx < me)
                            };

                            let mut col = 0usize;
                            let mut span_idx = 0usize;
                            let mut trunc_byte: Option<usize> = None;
                            for (ch, byte_idx, ch_w) in cells {
                                if col < skip_cols {
                                    col += ch_w;
                                    continue;
                                }
                                if cx + ch_w as u16 > content_limit_x {
                                    trunc_byte = Some(byte_idx);
                                    break;
                                }
                                let cell_style = if is_in_match(byte_idx) {
                                    theme.finder_match
                                } else {
                                    while span_idx < grep.highlights.len()
                                        && grep.highlights[span_idx].end_byte <= byte_idx
                                    {
                                        span_idx += 1;
                                    }
                                    if let Some(span) = grep.highlights.get(span_idx)
                                        && byte_idx >= span.start_byte
                                        && byte_idx < span.end_byte
                                    {
                                        let mut s = theme.style_for_capture(&span.capture);
                                        s.bg = st.bg;
                                        s
                                    } else {
                                        st
                                    }
                                };
                                surface.set(cx, row_y, ch, cell_style);
                                if ch_w == 2 && cx + 1 < content_limit_x {
                                    surface.set(cx + 1, row_y, '\0', cell_style);
                                }
                                cx += ch_w as u16;
                                col += ch_w;
                            }

                            if needs_ellipsis {
                                let ell_style = if trunc_byte.is_some_and(is_in_match) {
                                    theme.finder_match
                                } else {
                                    loc_style
                                };
                                surface.put_str(cx, row_y, "...", ell_style, bar_end_x);
                            }
                        }
                    }
                }
            } else {
                let buf_num_w = results
                    .iter()
                    .filter_map(|it| it.buffer_number)
                    .map(|n| n.to_string().len())
                    .max()
                    .map(|w| w.max(2));
                let any_has_icon = layout.nerd_font
                    && (buf_num_w.is_some() || results.iter().any(|it| it.path.is_some()));
                let scroll = if *selected >= visible_rows {
                    *selected - visible_rows + 1
                } else {
                    0
                };
                for (i, item) in results.iter().skip(scroll).take(visible_rows).enumerate() {
                    let row_y = match layout.results_order {
                        ResultsOrder::BottomToTop => res_y + res_h.saturating_sub(2) - i as u16,
                        ResultsOrder::TopToBottom => res_y + 1 + i as u16,
                    };
                    let is_sel = scroll + i == *selected;
                    let st = if is_sel {
                        theme.finder_selected
                    } else {
                        theme.finder_bg
                    };
                    if is_sel {
                        for cx in bar_start_x..bar_end_x {
                            surface.set(cx, row_y, ' ', st);
                        }
                    }
                    let mut cx = bar_start_x;

                    // 1. Left git status sign bar (`fff.nvim` style: `┆` untracked, `┃` modified/staged, `▁` deleted)
                    let git_sign = item.git_status.as_deref().and_then(|s| match s {
                        "untracked" | "ignored" => Some(('┆', theme.git_change.fg)),
                        "modified" => Some(('┃', theme.diag_warn.fg)),
                        "staged_new" | "staged_modified" => Some(('┃', theme.git_add.fg)),
                        "deleted" | "staged_deleted" => Some(('▁', theme.git_delete.fg)),
                        "renamed" => Some(('┃', theme.diag_info.fg)),
                        _ => None,
                    });
                    if cx < bar_end_x {
                        if let Some((sign_ch, sign_fg)) = git_sign {
                            let sign_style = Style {
                                fg: sign_fg,
                                bg: st.bg,
                                bold: false,
                                ..Style::default()
                            };
                            surface.set(cx, row_y, sign_ch, sign_style);
                        } else {
                            surface.set(cx, row_y, ' ', st);
                        }
                        cx += 1;
                    }
                    if cx < bar_end_x {
                        surface.set(cx, row_y, ' ', st);
                        cx += 1;
                    }

                    // 2. Optional user-configured pointer prefix
                    if !layout.pointer.is_empty() {
                        let prefix = if is_sel {
                            layout.pointer.as_str()
                        } else {
                            unselected_prefix.as_str()
                        };
                        cx = surface.put_str(cx, row_y, prefix, st, bar_end_x);
                    }

                    // 2b. Optional right-aligned buffer number column (e.g. `:Buffers`)
                    if let Some(num_w) = buf_num_w {
                        let num_style = Style {
                            fg: theme.line_nr.fg,
                            bg: st.bg,
                            ..Style::default()
                        };
                        let num_text = match item.buffer_number {
                            Some(n) => format!("{n:>num_w$} "),
                            None => " ".repeat(num_w + 1),
                        };
                        cx = surface.put_str(cx, row_y, &num_text, num_style, bar_end_x);
                    }

                    // 3. Nerd Font devicon (icon + trailing space share exact `icon_style` so bg is seamless)
                    if any_has_icon {
                        let resolved_icon = if let Some(path) = &item.path {
                            let is_dir_path = path.ends_with('/') || path.ends_with('\\');
                            let devicon = if is_dir_path {
                                icons::directory_icon(path)
                            } else {
                                icons::file_icon(path)
                            };
                            let fg = if is_dir_path {
                                theme.directory.fg
                            } else {
                                devicon.color
                            };
                            Some((devicon.glyph, fg))
                        } else if item.display.starts_with("oil://") {
                            let devicon = icons::directory_icon(&item.display);
                            Some((devicon.glyph, theme.directory.fg))
                        } else if item.buffer_number.is_some() {
                            let devicon = icons::file_icon(&item.display);
                            Some((devicon.glyph, devicon.color))
                        } else {
                            None
                        };

                        if let Some((glyph, fg)) = resolved_icon {
                            let icon_style = Style {
                                fg,
                                bg: st.bg,
                                bold: false,
                                ..Style::default()
                            };
                            if cx < bar_end_x {
                                surface.set(cx, row_y, glyph, icon_style);
                                cx += 1;
                            }
                            if cx < bar_end_x {
                                surface.set(cx, row_y, ' ', icon_style);
                                cx += 1;
                            }
                        } else {
                            for _ in 0..2 {
                                if cx < bar_end_x {
                                    surface.set(cx, row_y, ' ', st);
                                    cx += 1;
                                }
                            }
                        }
                    }

                    // 4. Filename (basename in primary fg, parent dir dimmed like `fff.nvim`)
                    let is_plain_file_path = item.path.is_some()
                        && !item.display.contains(": ")
                        && item.display.contains('/');
                    if is_plain_file_path {
                        if let Some((dir, file)) = item.display.rsplit_once('/')
                            && !file.is_empty()
                        {
                            cx = surface.put_str(cx, row_y, file, st, bar_end_x);
                            let dir_style = Style {
                                fg: theme.line_nr.fg,
                                bg: st.bg,
                                ..Style::default()
                            };
                            if cx + 1 < bar_end_x {
                                surface.set(cx, row_y, ' ', st);
                                cx += 1;
                                cx = surface.put_str(cx, row_y, dir, dir_style, bar_end_x);
                            }
                        } else {
                            cx = surface.put_str(cx, row_y, &item.display, st, bar_end_x);
                        }
                    } else {
                        cx = surface.put_str(cx, row_y, &item.display, st, bar_end_x);
                    }

                    // 5. Frecency indicator (`🔥25`, `⭐16`, `✨3`, `•1`) right after filename
                    if let Some((emoji, score)) = item.frecency {
                        let score_str = score.to_string();
                        let emoji_w: u16 = if emoji == '•' { 1 } else { 2 };
                        if cx + 2 + emoji_w + score_str.len() as u16 <= bar_end_x {
                            surface.set(cx, row_y, ' ', st);
                            surface.set(cx + 1, row_y, ' ', st);
                            cx += 2;
                            let frec_style = Style {
                                fg: num_fg,
                                bg: st.bg,
                                bold: false,
                                ..Style::default()
                            };
                            surface.set(cx, row_y, emoji, frec_style);
                            if emoji_w == 2 {
                                surface.set(cx + 1, row_y, '\0', frec_style);
                            }
                            cx += emoji_w;
                            surface.put_str(cx, row_y, &score_str, frec_style, bar_end_x);
                        }
                    }
                }
            }

            // Preview box (if enabled)
            if let Some((px, py, pw, ph)) = prev_rect {
                surface.draw_box_styled(
                    px,
                    py,
                    pw,
                    ph,
                    preview_title,
                    theme.finder_preview,
                    theme.finder_border,
                    theme.finder_title,
                    layout.border,
                );
                let prev_rows = ph.saturating_sub(2) as usize;
                let max_x = px + pw.saturating_sub(1);
                let mut byte_offset = 0usize;
                let mut span_idx = 0usize;
                for (i, line) in preview_lines.iter().take(prev_rows).enumerate() {
                    let row_y = py + 1 + i as u16;
                    let is_selected_line = *preview_highlight_line == Some(i);
                    let base_style = if is_selected_line {
                        theme.finder_selected
                    } else {
                        theme.finder_preview
                    };
                    if is_selected_line {
                        for fx in (px + 1)..max_x {
                            surface.set(fx, row_y, ' ', base_style);
                        }
                    }

                    let mut cx = px + 2;
                    if layout.show_line_numbers
                        && let Some(start_line) = preview_start_line
                    {
                        let gutter = format!("{:>4} │ ", start_line + i + 1);
                        let mut g_style = theme.line_nr;
                        g_style.bg = base_style.bg;
                        cx = surface.put_str(cx, row_y, &gutter, g_style, max_x);
                    }

                    if preview_highlights.is_empty() {
                        surface.put_str(cx, row_y, line, base_style, max_x);
                    } else {
                        for (rel_b, ch) in line.char_indices() {
                            if cx >= max_x {
                                break;
                            }
                            let abs_b = byte_offset + rel_b;
                            while span_idx < preview_highlights.len()
                                && preview_highlights[span_idx].end_byte <= abs_b
                            {
                                span_idx += 1;
                            }
                            let mut st = base_style;
                            if span_idx < preview_highlights.len()
                                && preview_highlights[span_idx].start_byte <= abs_b
                                && abs_b < preview_highlights[span_idx].end_byte
                            {
                                let hl =
                                    theme.style_for_capture(&preview_highlights[span_idx].capture);
                                st.fg = hl.fg;
                                st.bold = hl.bold;
                                st.underline = hl.underline;
                            }
                            let display_ch = if ch == '\t' { ' ' } else { ch };
                            surface.set(cx, row_y, display_ch, st);
                            cx += 1;
                        }
                    }
                    byte_offset += line.len() + 1;
                }
            }
            finder_cursor
        }
        Overlay::Popup { title, lines } | Overlay::Confirm { title, lines } => {
            let max_line = lines
                .iter()
                .map(|l| l.chars().count())
                .max()
                .unwrap_or(20)
                .max(title.len() + 4);
            let box_w = ((max_line + 4) as u16).min(w.saturating_sub(4)).max(20);
            let box_h = ((lines.len() + 2) as u16).min(h.saturating_sub(4)).max(4);
            let x0 = (w - box_w) / 2;
            let y0 = (h - box_h) / 2;
            surface.draw_box(
                x0,
                y0,
                box_w,
                box_h,
                title,
                theme.float_bg,
                theme.float_border,
            );
            for (i, line) in lines.iter().take((box_h - 2) as usize).enumerate() {
                surface.put_str(
                    x0 + 2,
                    y0 + 1 + i as u16,
                    line,
                    theme.float_bg,
                    x0 + box_w - 1,
                );
            }
            None
        }
        Overlay::Completion {
            items,
            selected,
            prefix,
            anchor_x,
            anchor_y,
        } => {
            if items.is_empty() || w < 10 || h < 4 {
                return None;
            }
            let avail_h = h.saturating_sub(1);
            let desired_h = (items.len() as u16 + 2).min(12).min(avail_h.max(3));
            let avail_below = avail_h.saturating_sub(anchor_y + 1);
            let (y0, box_h) = if avail_below >= desired_h {
                (anchor_y + 1, desired_h)
            } else if avail_below >= 4 && avail_below >= *anchor_y {
                (anchor_y + 1, avail_below)
            } else if *anchor_y >= 3 {
                let bh = desired_h.min(*anchor_y);
                (anchor_y.saturating_sub(bh), bh)
            } else {
                (anchor_y + 1, avail_below.max(3).min(desired_h))
            };
            let vis = (box_h.saturating_sub(2)) as usize;
            let scroll = if *selected >= vis && vis > 0 {
                *selected - vis + 1
            } else {
                0
            };

            let visible_items = &items[scroll..(scroll + vis).min(items.len())];
            let max_kind_w = visible_items
                .iter()
                .map(|it| it.kind.label().len())
                .max()
                .unwrap_or(3);
            let max_content_w = visible_items
                .iter()
                .map(|it| {
                    // ` <icon> <type_padded> <label>[  <detail>] `
                    let base = 1 + 2 + max_kind_w + 1 + it.label.width() + 1;
                    if it.detail.is_empty() {
                        base
                    } else {
                        base + 2 + it.detail.width().min(28)
                    }
                })
                .max()
                .unwrap_or(28);
            let max_allowed_w = w.saturating_sub(2).clamp(20, 68);
            let box_w = ((max_content_w + 2) as u16).clamp(24.min(max_allowed_w), max_allowed_w);
            let x0 = (*anchor_x).min(w.saturating_sub(box_w));

            surface.draw_box_styled(
                x0,
                y0,
                box_w,
                box_h,
                "",
                theme.float_bg,
                theme.float_border,
                theme.float_border,
                BorderStyle::Rounded,
            );

            let right_limit = x0 + box_w - 1;
            let prefix_lower: Vec<char> = prefix.to_lowercase().chars().collect();
            let detail_fg = theme.style_for_capture("comment").fg;

            for (i, item) in visible_items.iter().enumerate() {
                let row_y = y0 + 1 + i as u16;
                let is_sel = scroll + i == *selected;
                let row_bg = if is_sel {
                    theme.float_selected.bg
                } else {
                    theme.float_bg.bg
                };
                let fill_style = Style {
                    fg: if is_sel {
                        theme.float_selected.fg
                    } else {
                        theme.float_bg.fg
                    },
                    bg: row_bg,
                    bold: is_sel,
                    ..Style::default()
                };
                for col in (x0 + 1)..right_limit {
                    surface.set(col, row_y, ' ', fill_style);
                }

                // 1. `<icon> <type>` BEFORE suggestion (colorized per LSP kind / source)
                let mut kind_st = item.kind.style(theme, &item.label);
                kind_st.bg = row_bg;
                let mut icon_buf = [0u8; 4];
                let icon_str = item.kind.icon(&item.label).encode_utf8(&mut icon_buf);
                let kind_lbl = item.kind.label();
                let mut cx = x0 + 2;
                cx = surface.put_str(cx, row_y, icon_str, kind_st, right_limit);
                cx = surface.put_str(cx, row_y, " ", kind_st, right_limit);
                cx = surface.put_str(cx, row_y, kind_lbl, kind_st, right_limit);
                let pad = max_kind_w.saturating_sub(kind_lbl.len()) + 1;
                for _ in 0..pad {
                    if cx < right_limit {
                        surface.set(cx, row_y, ' ', fill_style);
                        cx += 1;
                    }
                }

                // 2. `<suggestion>` with `CmpItemAbbrMatch`-style matched character highlight
                let match_st = Style {
                    fg: theme.diag_info.fg,
                    bg: row_bg,
                    bold: true,
                    ..Style::default()
                };
                let mut q_idx = 0usize;
                for ch in item.label.chars() {
                    if cx >= right_limit {
                        break;
                    }
                    let cw = ch.width().unwrap_or(1) as u16;
                    if cw == 0 || cx + cw > right_limit {
                        break;
                    }
                    let matched = if q_idx < prefix_lower.len()
                        && ch.to_lowercase().next() == Some(prefix_lower[q_idx])
                    {
                        q_idx += 1;
                        true
                    } else {
                        false
                    };
                    let st = if matched { match_st } else { fill_style };
                    surface.set(cx, row_y, ch, st);
                    cx += cw;
                }

                // 3. Optional dimmed detail (e.g. LSP signature) after suggestion
                if !item.detail.is_empty() && cx + 2 < right_limit {
                    let detail_st = Style {
                        fg: detail_fg,
                        bg: row_bg,
                        ..Style::default()
                    };
                    cx = surface.put_str(cx, row_y, "  ", detail_st, right_limit);
                    surface.put_str(cx, row_y, &item.detail, detail_st, right_limit);
                }
            }

            // 4. Visible scrollbar on the right border when items overflow the popup height
            if items.len() > vis && vis > 0 {
                let total = items.len();
                let max_scroll = total - vis;
                let thumb_len = ((vis * vis) / total).max(1).min(vis);
                let thumb_top = (scroll * (vis - thumb_len) + max_scroll / 2)
                    .checked_div(max_scroll)
                    .unwrap_or(0);
                let thumb_style = Style {
                    fg: theme.finder_title.fg,
                    bg: theme.float_border.bg,
                    bold: true,
                    ..Style::default()
                };
                for row in thumb_top..(thumb_top + thumb_len).min(vis) {
                    surface.set(right_limit, y0 + 1 + row as u16, '┃', thumb_style);
                }
            }
            None
        }
        Overlay::Grapple {
            title,
            footer,
            items,
            selected,
            width,
            height,
            border,
        } => {
            let w_frac = width.clamp(0.2, 1.0);
            let h_frac = height.clamp(0.2, 1.0);
            let box_w = ((w as f32 * w_frac).round() as u16).max(32).min(w);
            let box_h = ((h as f32 * h_frac).round() as u16).max(6).min(h);
            let x0 = (w.saturating_sub(box_w)) / 2;
            let y0 = (h.saturating_sub(box_h)) / 2;

            surface.draw_box_styled(
                x0,
                y0,
                box_w,
                box_h,
                title,
                theme.float_bg,
                theme.float_border,
                theme.float_border,
                *border,
            );
            let inner_x = x0 + 2;
            let max_x = x0 + box_w.saturating_sub(2);
            let vis = box_h.saturating_sub(3) as usize; // top border, bottom border, footer row
            if items.is_empty() {
                let empty_style = Style {
                    fg: theme.line_nr.fg,
                    bg: theme.float_bg.bg,
                    ..Style::default()
                };
                surface.put_str(
                    inner_x,
                    y0 + 1,
                    "(empty quick list — press <leader>ha to tag a file)",
                    empty_style,
                    max_x,
                );
            } else {
                let scroll = if vis > 0 && *selected >= vis {
                    *selected - vis + 1
                } else {
                    0
                };
                for (i, item) in items.iter().skip(scroll).take(vis).enumerate() {
                    let row_y = y0 + 1 + i as u16;
                    let is_sel = scroll + i == *selected;
                    let row_st = if is_sel {
                        theme.float_selected
                    } else {
                        theme.float_bg
                    };
                    // Fill full row background so highlight spans the width
                    for cx in (x0 + 1)..(x0 + box_w.saturating_sub(1)) {
                        surface.set(cx, row_y, ' ', row_st);
                    }
                    let mut x = inner_x;
                    // Quick-select badge `[1]`
                    let key_badge = match item.quick_key {
                        Some(k) => format!("[{k}] "),
                        None => "    ".to_string(),
                    };
                    let key_st = Style {
                        fg: theme.line_nr_active.fg,
                        bg: row_st.bg,
                        bold: true,
                        ..Style::default()
                    };
                    x = surface.put_str(x, row_y, &key_badge, key_st, max_x);

                    // Current buffer marker
                    let marker = if item.is_current { "● " } else { "  " };
                    let marker_st = Style {
                        fg: theme.git_add.fg,
                        bg: row_st.bg,
                        bold: item.is_current,
                        ..Style::default()
                    };
                    x = surface.put_str(x, row_y, marker, marker_st, max_x);

                    // Optional devicon
                    if let Some((icon_str, icon_color)) = &item.icon {
                        let icon_st = Style {
                            fg: icon_color.unwrap_or(row_st.fg),
                            bg: row_st.bg,
                            ..Style::default()
                        };
                        x = surface.put_str(x, row_y, icon_str, icon_st, max_x);
                        x = surface.put_str(x, row_y, " ", row_st, max_x);
                    }

                    // File path
                    let path_st = if !item.exists {
                        Style {
                            fg: theme.diag_error.fg,
                            bg: row_st.bg,
                            ..Style::default()
                        }
                    } else {
                        row_st
                    };
                    x = surface.put_str(x, row_y, &item.display_path, path_st, max_x);

                    if let Some(name) = &item.name {
                        let name_st = Style {
                            fg: theme.line_nr_active.fg,
                            bg: row_st.bg,
                            ..Style::default()
                        };
                        x = surface.put_str(x, row_y, &format!("  [{name}]"), name_st, max_x);
                    }
                    if !item.exists {
                        let miss_st = Style {
                            fg: theme.diag_error.fg,
                            bg: row_st.bg,
                            ..Style::default()
                        };
                        let _ = surface.put_str(x, row_y, "  [missing]", miss_st, max_x);
                    }
                }
            }
            // Footer hint line inside the bottom of the box
            if box_h >= 4 {
                let foot_y = y0 + box_h - 2;
                let foot_st = Style {
                    fg: theme.line_nr.fg,
                    bg: theme.float_bg.bg,
                    ..Style::default()
                };
                surface.put_str(inner_x, foot_y, footer, foot_st, max_x);
            }
            None
        }
    }
}

/// Layout preset for the `which-key.nvim`-style keybinding popup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhichKeyPreset {
    /// Bottom-right compact floating popup (matches `preset = 'helix'` in `which-key.lua`).
    Helix,
    /// Full-width bottom multi-column floating popup (`preset = 'classic'`).
    Classic,
}

impl WhichKeyPreset {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "classic" | "modern" | "bottom" => Self::Classic,
            _ => Self::Helix,
        }
    }
}

/// Single keybinding entry displayed inside the which-key popup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhichKeyItem {
    pub key: String,
    pub desc: String,
    pub is_group: bool,
    pub icon: Option<String>,
}

/// Data model for rendering a live `which-key.nvim` guide popup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhichKeyPopup {
    pub title: String,
    pub items: Vec<WhichKeyItem>,
    pub preset: WhichKeyPreset,
    pub border: BorderStyle,
}

/// Renders a `which-key.nvim`-style popup above the bottom statusline/cmdline.
pub fn render_which_key(
    surface: &mut Surface,
    popup: &WhichKeyPopup,
    theme: &Theme,
    bottom_chrome: u16,
) {
    if popup.items.is_empty() {
        return;
    }
    let w = surface.width;
    let h = surface.height;
    let avail_h = h.saturating_sub(bottom_chrome);
    if w < 18 || avail_h < 4 {
        return;
    }

    let key_style = Style {
        fg: theme.line_nr_active.fg,
        bg: theme.float_bg.bg,
        bold: true,
        ..Style::default()
    };
    let sep_style = Style {
        fg: theme.line_nr.fg,
        bg: theme.float_bg.bg,
        ..Style::default()
    };
    let group_style = Style {
        fg: theme.directory.fg,
        bg: theme.float_bg.bg,
        bold: true,
        ..Style::default()
    };
    let desc_style = theme.float_bg;

    match popup.preset {
        WhichKeyPreset::Helix => {
            let max_key_w = popup
                .items
                .iter()
                .map(|it| it.key.chars().count())
                .max()
                .unwrap_or(1)
                .clamp(1, 8);
            let max_desc_w = popup
                .items
                .iter()
                .map(|it| {
                    let icon_extra = it.icon.as_ref().map(|i| i.chars().count() + 1).unwrap_or(0);
                    icon_extra + it.desc.chars().count()
                })
                .max()
                .unwrap_or(8);

            // Box inner width: padding(1) + key + " ➜ "(3) + desc + padding(1)
            let desired_w = (max_key_w + 3 + max_desc_w + 4) as u16;
            let min_w = (popup.title.chars().count() as u16 + 4).max(26);
            let box_w = desired_w.max(min_w).min(w.saturating_sub(2)).min(52);
            let max_rows = avail_h.saturating_sub(3).min(20) as usize;
            if max_rows == 0 {
                return;
            }
            let visible_rows = popup.items.len().min(max_rows);
            let box_h = (visible_rows as u16) + 2;

            let x0 = w.saturating_sub(box_w + 1);
            let y0 = avail_h.saturating_sub(box_h);

            surface.draw_box_styled(
                x0,
                y0,
                box_w,
                box_h,
                &popup.title,
                theme.float_bg,
                theme.float_border,
                theme.finder_title,
                popup.border,
            );

            let right_limit = x0 + box_w.saturating_sub(1);
            for (i, item) in popup.items.iter().take(visible_rows).enumerate() {
                let row_y = y0 + 1 + i as u16;
                let mut cx = x0 + 2;
                let key_pad = format!("{:>width$}", item.key, width = max_key_w);
                cx = surface.put_str(cx, row_y, &key_pad, key_style, right_limit);
                cx = surface.put_str(cx, row_y, " ➜ ", sep_style, right_limit);
                if let Some(icon) = &item.icon {
                    let icon_str = format!("{icon} ");
                    cx = surface.put_str(
                        cx,
                        row_y,
                        &icon_str,
                        if item.is_group {
                            group_style
                        } else {
                            key_style
                        },
                        right_limit,
                    );
                }
                let st = if item.is_group {
                    group_style
                } else {
                    desc_style
                };
                surface.put_str(cx, row_y, &item.desc, st, right_limit);
            }
        }
        WhichKeyPreset::Classic => {
            let box_w = w;
            let col_w: u16 = 28;
            let cols = ((box_w.saturating_sub(2)) / col_w).max(1) as usize;
            let rows_needed = popup.items.len().div_ceil(cols);
            let visible_rows = rows_needed.min(avail_h.saturating_sub(3).max(1) as usize);
            let box_h = (visible_rows as u16) + 2;
            let y0 = avail_h.saturating_sub(box_h);

            surface.draw_box_styled(
                0,
                y0,
                box_w,
                box_h,
                &popup.title,
                theme.float_bg,
                theme.float_border,
                theme.finder_title,
                popup.border,
            );

            for (idx, item) in popup.items.iter().enumerate() {
                let col = idx / visible_rows;
                let row = idx % visible_rows;
                if col >= cols {
                    break;
                }
                let cell_x = 2 + (col as u16) * col_w;
                let cell_end = (cell_x + col_w - 1).min(box_w.saturating_sub(1));
                let row_y = y0 + 1 + row as u16;
                let mut cx = surface.put_str(cell_x, row_y, &item.key, key_style, cell_end);
                cx = surface.put_str(cx, row_y, " ➜ ", sep_style, cell_end);
                let st = if item.is_group {
                    group_style
                } else {
                    desc_style
                };
                surface.put_str(cx, row_y, &item.desc, st, cell_end);
            }
        }
    }
}

/// Single auto-suggestion item for the Ex command-line completion popup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CmdSuggestion {
    pub label: String,
    pub kind: String,
    pub detail: Option<String>,
}

/// Renders a floating auto-suggestion menu directly above the bottom command line.
pub fn render_cmdline_suggestions(
    surface: &mut Surface,
    items: &[CmdSuggestion],
    selected: Option<usize>,
    theme: &Theme,
    bottom_chrome: u16,
) {
    if items.is_empty() {
        return;
    }
    let w = surface.width;
    let h = surface.height;
    let avail_h = h.saturating_sub(bottom_chrome);
    if w < 16 || avail_h < 4 {
        return;
    }

    let max_visible = 10usize.min(avail_h.saturating_sub(2) as usize).max(1);
    let visible_rows = items.len().min(max_visible);
    let sel_idx = selected.unwrap_or(0).min(items.len().saturating_sub(1));
    let scroll = if sel_idx >= visible_rows {
        sel_idx + 1 - visible_rows
    } else {
        0
    };

    let max_label_w = items
        .iter()
        .skip(scroll)
        .take(visible_rows)
        .map(|it| it.label.chars().count())
        .max()
        .unwrap_or(8)
        .clamp(8, 36);

    let max_kind_w = items
        .iter()
        .skip(scroll)
        .take(visible_rows)
        .map(|it| it.kind.chars().count())
        .max()
        .unwrap_or(0)
        .min(10);

    let box_w = w.saturating_sub(2).clamp(28, 88);
    let box_h = (visible_rows as u16) + 2;
    let x0 = 0u16;
    let y0 = avail_h.saturating_sub(box_h);

    let title = format!(" Suggestions ({}) ", items.len());
    surface.draw_box_styled(
        x0,
        y0,
        box_w,
        box_h,
        &title,
        theme.float_bg,
        theme.float_border,
        theme.finder_title,
        BorderStyle::Rounded,
    );

    let right_limit = x0 + box_w.saturating_sub(1);
    let kind_style = Style {
        fg: theme.finder_title.fg,
        bg: theme.float_bg.bg,
        bold: false,
        italic: false,
        underline: false,
        reverse: false,
        undercurl_color: None,
    };
    let detail_style = Style {
        fg: theme.line_nr.fg,
        bg: theme.float_bg.bg,
        bold: false,
        italic: false,
        underline: false,
        reverse: false,
        undercurl_color: None,
    };

    for (row_i, item) in items.iter().enumerate().skip(scroll).take(visible_rows) {
        let row_y = y0 + 1 + (row_i - scroll) as u16;
        let is_sel = selected == Some(row_i);
        let row_bg = if is_sel {
            theme.finder_selected
        } else {
            theme.float_bg
        };
        for x in (x0 + 1)..right_limit {
            surface.set(x, row_y, ' ', row_bg);
        }
        let mut cx = x0 + 2;
        let label_st = if is_sel {
            Style {
                bold: true,
                ..theme.finder_selected
            }
        } else {
            theme.float_bg
        };
        let padded_label = format!("{:<width$}", item.label, width = max_label_w);
        cx = surface.put_str(cx, row_y, &padded_label, label_st, right_limit);
        if max_kind_w > 0 && !item.kind.is_empty() && cx + 2 < right_limit {
            let kst = if is_sel {
                theme.finder_selected
            } else {
                kind_style
            };
            let badge = format!(" [{:<width$}]", item.kind, width = max_kind_w);
            cx = surface.put_str(cx, row_y, &badge, kst, right_limit);
        }
        if let Some(detail) = &item.detail
            && !detail.is_empty()
            && cx + 2 < right_limit
        {
            let dst = if is_sel {
                theme.finder_selected
            } else {
                detail_style
            };
            cx = surface.put_str(cx, row_y, "  ", dst, right_limit);
            surface.put_str(cx, row_y, detail, dst, right_limit);
        }
    }
}

/// Formats the top-border title for a floating cursor popup.
fn cursor_popup_title(title: &str, focused: bool) -> String {
    if focused {
        format!("{title} [focused]")
    } else {
        title.to_string()
    }
}

/// Computes the screen rectangle for a floating "on cursor" popup anchored at `(anchor_x, anchor_y)`.
#[allow(clippy::too_many_arguments)]
pub fn cursor_popup_rect(
    surface_w: u16,
    surface_h: u16,
    bottom_chrome: u16,
    buf: &Buffer,
    title: &str,
    focused: bool,
    anchor_x: u16,
    anchor_y: u16,
) -> Rect {
    let avail_h = surface_h.saturating_sub(bottom_chrome);
    if surface_w < 10 || avail_h < 3 {
        return Rect::new(0, 0, 0, 0);
    }

    let display_title = cursor_popup_title(title, focused);
    // `draw_box_styled` renders `╭─ <title> ─╮` (title_str starts at x+2, ends at x+w-2,
    // with 1 leading + 1 trailing space around `display_title`), requiring `width + 6` cols.
    let title_box_w = if display_title.is_empty() {
        0
    } else {
        (display_title.width() + 6) as u16
    };

    let line_count = buf.line_count().max(1);
    let max_line_w = (0..line_count.min(200))
        .map(|i| {
            let line = buf.rope.line(i);
            let mut len = line.len_chars();
            if len > 0 && line.char(len - 1) == '\n' {
                len -= 1;
            }
            len
        })
        .max()
        .unwrap_or(20);

    let preferred_max = surface_w.saturating_sub(2).min(88);
    let max_box_w = preferred_max.max(title_box_w).min(surface_w);
    let min_box_w = 16u16.max(title_box_w).min(max_box_w);
    let box_w = ((max_line_w + 4) as u16).clamp(min_box_w, max_box_w);

    let max_box_h = avail_h.saturating_sub(1).clamp(3, 20);
    let mut box_h = ((line_count + 2) as u16).clamp(3, max_box_h);

    let y0 = if anchor_y + 1 + box_h <= avail_h {
        anchor_y + 1
    } else if anchor_y >= box_h {
        anchor_y - box_h
    } else if avail_h.saturating_sub(anchor_y + 1) >= anchor_y {
        let y = anchor_y + 1;
        box_h = avail_h.saturating_sub(y).max(3);
        y
    } else {
        box_h = anchor_y.max(3);
        0
    };

    let x0 = anchor_x.min(surface_w.saturating_sub(box_w));
    Rect::new(x0, y0, box_w, box_h)
}

/// Renders a buffer-backed "on cursor" floating popup with syntax highlighting, scrolling,
/// and optional cursor + visual selection when focused (e.g. double-`K` LSP hover).
/// Returns the terminal cursor screen position if `focused` and the cursor is visible.
#[allow(clippy::too_many_arguments)]
pub fn render_cursor_popup(
    surface: &mut Surface,
    buf: &Buffer,
    title: &str,
    anchor_x: u16,
    anchor_y: u16,
    focused: bool,
    border: BorderStyle,
    theme: &Theme,
    bottom_chrome: u16,
) -> Option<(u16, u16)> {
    let rect = cursor_popup_rect(
        surface.width,
        surface.height,
        bottom_chrome,
        buf,
        title,
        focused,
        anchor_x,
        anchor_y,
    );
    if rect.width < 6 || rect.height < 3 {
        return None;
    }

    let border_style = if focused {
        theme.finder_title
    } else {
        theme.float_border
    };
    let title_style = if focused {
        Style {
            bold: true,
            ..theme.finder_title
        }
    } else {
        theme.float_border
    };
    let display_title = cursor_popup_title(title, focused);

    surface.draw_box_styled(
        rect.x,
        rect.y,
        rect.width,
        rect.height,
        &display_title,
        theme.float_bg,
        border_style,
        title_style,
        border,
    );

    let inner_x = rect.x + 1;
    let inner_y = rect.y + 1;
    let inner_w = rect.width.saturating_sub(2) as usize;
    let inner_h = rect.height.saturating_sub(2) as usize;
    if inner_w == 0 || inner_h == 0 {
        return None;
    }

    let total_lines = buf.line_count().max(1);
    let scroll_line = buf.scroll_line.min(total_lines.saturating_sub(1));
    let scroll_col = buf.scroll_col;

    let primary = buf.cursors.primary();
    let sel_range = if focused && primary.anchor != primary.head {
        let (a, b) = primary.range();
        Some((a, b))
    } else {
        None
    };

    let highlights = &buf.highlights;
    let first_vis_byte = buf.rope.line_to_byte(scroll_line);
    let mut span_idx = highlights.partition_point(|s| s.end_byte <= first_vis_byte);
    let has_diff_lines = !buf.diff_lines.is_empty();
    let diff_emphasis = &buf.diff_emphasis;
    let mut diff_emph_idx = diff_emphasis.partition_point(|s| s.end_byte <= first_vis_byte);

    let mut cursor_screen = None;
    let (cur_line, cur_col) = buf.cursor_line_col(primary.head);

    for row in 0..inner_h {
        let line_idx = scroll_line + row;
        if line_idx >= total_lines {
            break;
        }
        let y = inner_y + row as u16;
        let line_char_start = buf.rope.line_to_char(line_idx);
        let line_slice = buf.rope.line(line_idx);
        let mut byte_offset = buf.rope.line_to_byte(line_idx);

        let line_diff_bg = if has_diff_lines {
            buf.diff_lines
                .get(&line_idx)
                .map(|&k| diff_line_bg_for(k, theme))
        } else {
            None
        };
        if let Some(bg) = line_diff_bg {
            let fill_st = Style {
                bg,
                ..theme.float_bg
            };
            for fx in inner_x..(inner_x + inner_w as u16) {
                surface.set(fx, y, ' ', fill_st);
            }
        }

        let mut drawn_x = 0usize;
        for (col, ch) in line_slice.chars().enumerate() {
            if ch == '\n' || ch == '\r' {
                break;
            }
            let ch_len = ch.len_utf8();
            while span_idx < highlights.len() && highlights[span_idx].end_byte <= byte_offset {
                span_idx += 1;
            }
            if !diff_emphasis.is_empty() {
                while diff_emph_idx < diff_emphasis.len()
                    && diff_emphasis[diff_emph_idx].end_byte <= byte_offset
                {
                    diff_emph_idx += 1;
                }
            }

            if col >= scroll_col && drawn_x < inner_w {
                let abs_char = line_char_start + col;
                let cell_bg = if let Some(base_diff_bg) = line_diff_bg {
                    if diff_emph_idx < diff_emphasis.len()
                        && byte_offset >= diff_emphasis[diff_emph_idx].start_byte
                        && byte_offset < diff_emphasis[diff_emph_idx].end_byte
                    {
                        diff_emphasis_bg_for(diff_emphasis[diff_emph_idx].kind, theme)
                    } else {
                        base_diff_bg
                    }
                } else {
                    theme.float_bg.bg
                };
                let mut st = if span_idx < highlights.len()
                    && byte_offset >= highlights[span_idx].start_byte
                    && byte_offset < highlights[span_idx].end_byte
                {
                    let hl = theme.style_for_capture(&highlights[span_idx].capture);
                    Style { bg: cell_bg, ..hl }
                } else {
                    Style {
                        bg: cell_bg,
                        ..theme.float_bg
                    }
                };

                if let Some((sa, sb)) = sel_range
                    && abs_char >= sa
                    && abs_char <= sb
                {
                    st = theme.selection;
                }
                if focused && line_idx == cur_line && col == cur_col {
                    cursor_screen = Some((inner_x + drawn_x as u16, y));
                }

                let display_ch = if ch == '\t' { ' ' } else { ch };
                surface.set(inner_x + drawn_x as u16, y, display_ch, st);
                drawn_x += 1;
            }

            byte_offset += ch_len;
        }

        // Cursor on empty line or at end of line
        if focused && line_idx == cur_line && cursor_screen.is_none() && cur_col >= scroll_col {
            let rel = (cur_col - scroll_col).min(inner_w.saturating_sub(1));
            let cx = inner_x + rel as u16;
            cursor_screen = Some((cx, y));
        }
    }

    // Show scroll indicator on bottom border when content overflows
    if total_lines > inner_h && rect.width >= 14 {
        let ind = format!(" {}/{} ", (scroll_line + 1).min(total_lines), total_lines);
        let ind_w = ind.chars().count() as u16;
        let ix = rect.x + rect.width.saturating_sub(ind_w + 1);
        let iy = rect.y + rect.height - 1;
        surface.put_str(ix, iy, &ind, border_style, rect.x + rect.width - 1);
    }

    cursor_screen
}

/// Severity/status level for floating editor toast notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotificationLevel {
    Info,
    Progress,
    Success,
    Error,
}

/// Data model for a single floating bottom-right notification toast.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationToast {
    pub title: String,
    pub message: String,
    pub level: NotificationLevel,
}

/// Renders stacked floating notification toasts in the bottom-right corner above `bottom_chrome`.
pub fn render_notifications(
    surface: &mut Surface,
    toasts: &[NotificationToast],
    theme: &Theme,
    bottom_chrome: u16,
    border: BorderStyle,
) {
    if toasts.is_empty() {
        return;
    }
    let w = surface.width;
    let h = surface.height;
    let avail_h = h.saturating_sub(bottom_chrome);
    if w < 20 || avail_h < 3 {
        return;
    }

    let max_toasts = 4usize;
    let max_box_w = w.saturating_sub(2).min(56);
    let mut next_bottom = avail_h;

    for toast in toasts.iter().rev().take(max_toasts) {
        let (icon, accent_fg) = match toast.level {
            NotificationLevel::Info => ("ℹ ", theme.diag_info.fg),
            NotificationLevel::Progress => ("⟳ ", theme.diag_warn.fg),
            NotificationLevel::Success => ("✓ ", theme.git_add.fg),
            NotificationLevel::Error => ("✗ ", theme.diag_error.fg),
        };
        let accent_style = Style {
            fg: accent_fg,
            bg: theme.float_bg.bg,
            bold: true,
            ..Style::default()
        };
        let border_style = Style {
            fg: accent_fg,
            bg: theme.float_bg.bg,
            ..Style::default()
        };
        let body_lines: Vec<&str> = if toast.message.is_empty() {
            vec![""]
        } else {
            toast.message.lines().take(3).collect()
        };
        let box_h = (body_lines.len() as u16) + 2;
        if next_bottom < box_h {
            break;
        }
        let y0 = next_bottom - box_h;

        let title_str = format!("{icon}{}", toast.title);
        let max_line_w = body_lines
            .iter()
            .map(|l| l.width())
            .max()
            .unwrap_or(0)
            .max(title_str.width() + 2);
        let box_w = ((max_line_w as u16) + 4).clamp(24, max_box_w);
        let x0 = w.saturating_sub(box_w + 1);

        surface.draw_box_styled(
            x0,
            y0,
            box_w,
            box_h,
            &title_str,
            theme.float_bg,
            border_style,
            accent_style,
            border,
        );
        let right_limit = x0 + box_w.saturating_sub(2);
        for (idx, line) in body_lines.iter().enumerate() {
            surface.put_str(
                x0 + 2,
                y0 + 1 + idx as u16,
                line,
                theme.float_bg,
                right_limit,
            );
        }

        next_bottom = y0;
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;
    use crossterm::style::Color;

    #[test]
    fn render_notifications_stacks_toasts_bottom_right() {
        let mut surface = Surface::new(80, 24);
        let theme = Theme::gruvbox();
        let toasts = vec![
            NotificationToast {
                title: "Tree-sitter".into(),
                message: "Compiling rust...".into(),
                level: NotificationLevel::Progress,
            },
            NotificationToast {
                title: "Tree-sitter".into(),
                message: "json installed & parsed".into(),
                level: NotificationLevel::Success,
            },
        ];
        render_notifications(&mut surface, &toasts, &theme, 2, BorderStyle::Rounded);
        let rendered: String = (0..24)
            .map(|y| {
                (0..80)
                    .map(|x| surface.cell_at(x, y).map(|c| c.ch).unwrap_or(' '))
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(rendered.contains("json installed & parsed"));
        assert!(rendered.contains("Compiling rust..."));
    }

    #[test]
    fn finder_default_layout_has_black_bg_bottom_prompt_and_right_preview() {
        let mut surface = Surface::new(120, 30);
        let theme = Theme::gruvbox();
        let overlay = Overlay::Finder {
            title: "Files".into(),
            prompt: "main".into(),
            prompt_cursor: 4,
            prompt_hint: None,
            results: vec![
                FinderResultItem {
                    display: "src/main.rs".into(),
                    path: Some("src/main.rs".into()),
                    git_status: Some("modified".into()),
                    frecency: Some(('🔥', 25)),
                    grep: None,
                    buffer_number: None,
                },
                FinderResultItem {
                    display: "Cargo.toml".into(),
                    path: Some("Cargo.toml".into()),
                    git_status: Some("untracked".into()),
                    frecency: Some(('⭐', 16)),
                    grep: None,
                    buffer_number: None,
                },
            ],
            selected: 0,
            preview_title: "src/main.rs".into(),
            preview_lines: vec!["fn main() {}".into()],
            preview_start_line: Some(0),
            preview_highlight_line: None,
            preview_highlights: vec![],
            layout: FinderLayout::default(),
        };
        let cursor = render_overlay(&mut surface, &overlay, &theme);
        // Bottom prompt at y=28, prefix "> " at x=2..4, prompt "main" at x=4..8 -> cursor at (8, 28)
        assert_eq!(cursor, Some((8, 28)));

        // Full-screen (1.0 x 1.0): top-left corner at (0, 0) has rounded border on pure black bg
        let tl = surface.cell_at(0, 0).unwrap();
        assert_eq!(tl.ch, '╭');
        assert_eq!(tl.style.bg, Color::Rgb { r: 0, g: 0, b: 0 });

        // Bottom-to-top default: results box is y=0..27 (inner y=1..=25).
        // Index 0 ("src/main.rs") is at bottom row y=25:
        // x=1 is 1-cell black margin, x=2 is git sign '┃', x=3 is ' ', x=4 is Rust devicon, x=5 is ' ', x=6 is 'm' ("main.rs")
        let rs_icon = icons::file_icon("src/main.rs");
        assert_eq!(surface.cell_at(1, 25).unwrap().style.bg, theme.finder_bg.bg);
        let mod_sign = surface.cell_at(2, 25).unwrap();
        assert_eq!(mod_sign.ch, '┃');
        assert_eq!(mod_sign.style.fg, theme.diag_warn.fg);
        assert_eq!(mod_sign.style.bg, theme.finder_selected.bg);
        let icon_cell = surface.cell_at(4, 25).unwrap();
        let icon_pad = surface.cell_at(5, 25).unwrap();
        assert_eq!(icon_cell.ch, rs_icon.glyph);
        assert_eq!(icon_cell.style.fg, rs_icon.color);
        assert_eq!(icon_cell.style.bg, theme.finder_selected.bg);
        assert_eq!(icon_pad.ch, ' ');
        assert_eq!(icon_pad.style, icon_cell.style);
        assert_eq!(surface.cell_at(6, 25).unwrap().ch, 'm');

        // Index 1 ("Cargo.toml") at y=24: untracked sign '┆' + TOML devicon + "Cargo.toml"
        let untracked_sign = surface.cell_at(2, 24).unwrap();
        assert_eq!(untracked_sign.ch, '┆');
        assert_eq!(untracked_sign.style.fg, theme.git_change.fg);
        let toml_icon = icons::file_icon("Cargo.toml");
        assert_eq!(surface.cell_at(4, 24).unwrap().ch, toml_icon.glyph);
        assert_eq!(surface.cell_at(6, 24).unwrap().ch, 'C');

        // Prompt is at bottom (y = 27..30, text on y = 28)
        let prompt_ch = surface.cell_at(2, 28).unwrap();
        assert_eq!(prompt_ch.ch, '>');
        assert_eq!(prompt_ch.style.bg, Color::Rgb { r: 0, g: 0, b: 0 });

        // Preview is on right 40% (pw = 48, starts at x = 72)
        let prev_tl = surface.cell_at(72, 0).unwrap();
        assert_eq!(prev_tl.ch, '╭');
        assert_eq!(prev_tl.style.bg, Color::Rgb { r: 0, g: 0, b: 0 });
        // Default show_line_numbers = false: preview line starts directly with "fn main() {}" at x = 74
        assert_eq!(surface.cell_at(74, 1).unwrap().ch, 'f');
        assert_eq!(surface.cell_at(75, 1).unwrap().ch, 'n');
    }

    #[test]
    fn finder_custom_layout_top_prompt_double_border_no_preview() {
        let mut surface = Surface::new(100, 30);
        let theme = Theme::gruvbox();
        let layout = FinderLayout {
            width: 0.8,
            height: 0.6,
            prompt_prefix: "? ".into(),
            pointer: "● ".into(),
            nerd_font: true,
            show_line_numbers: false,
            prompt_position: PromptPosition::Top,
            results_order: ResultsOrder::TopToBottom,
            preview_position: PreviewPosition::None,
            preview_size: 0.0,
            flex_size: 0,
            border: BorderStyle::Double,
        };
        let overlay = Overlay::Finder {
            title: "Search".into(),
            prompt: "abc".into(),
            prompt_cursor: 3,
            prompt_hint: None,
            results: vec!["one".into()],
            selected: 0,
            preview_title: String::new(),
            preview_lines: vec![],
            preview_start_line: None,
            preview_highlight_line: None,
            preview_highlights: vec![],
            layout,
        };
        let cursor = render_overlay(&mut surface, &overlay, &theme);
        // 80x18 centered in 100x30 -> x0 = 10, y0 = 6; prompt at y = 7, prefix "? " at x = 12..14, "abc" -> cursor (17, 7)
        assert_eq!(cursor, Some((17, 7)));

        // 80x18 centered in 100x30 -> x0 = 10, y0 = 6
        assert_eq!(surface.cell_at(10, 6).unwrap().ch, '╔');
        // Prompt at top -> y = 7, prefix '?' at x = 12
        assert_eq!(surface.cell_at(12, 7).unwrap().ch, '?');
    }

    #[test]
    fn finder_prompt_cursor_handles_midline_wide_chars_and_overflow_scroll() {
        let theme = Theme::gruvbox();
        let mut layout = FinderLayout::default();
        layout.preview_position = PreviewPosition::None;
        layout.prompt_prefix = "> ".into();

        // Surface width = 20 -> box x=0..20, border at 0 & 19, prefix "> " at x=2..4,
        // writable prompt cols x=4..19 (avail_w = 15).
        let mut surface = Surface::new(20, 10);
        let mk_overlay = |prompt: &str, prompt_cursor: usize, hint: Option<&str>| Overlay::Finder {
            title: "Files".into(),
            prompt: prompt.into(),
            prompt_cursor,
            prompt_hint: hint.map(str::to_string),
            results: vec![],
            selected: 0,
            preview_title: String::new(),
            preview_lines: vec![],
            preview_start_line: None,
            preview_highlight_line: None,
            preview_highlights: vec![],
            layout: layout.clone(),
        };

        // 1. Mid-line cursor on wide CJK characters ("你好ab", cursor=2 -> width 4 -> x=4+4=8, y=8)
        let cur_wide = render_overlay(&mut surface, &mk_overlay("你好ab", 2, None), &theme);
        assert_eq!(cur_wide, Some((8, 8)));

        // 2. Overflowing prompt ("0123456789abcdefghij", len=20 > avail_w=15) scrolls horizontally
        //    so cursor stays strictly inside x=4..19 (max x=18) and tail chars are visible.
        let long_q = "0123456789abcdefghij";
        let cur_end = render_overlay(
            &mut surface,
            &mk_overlay(long_q, long_q.len(), None),
            &theme,
        );
        assert_eq!(cur_end, Some((18, 8)));
        assert_eq!(surface.cell_at(17, 8).unwrap().ch, 'j');

        // 3. Moving cursor back to start (0) scrolls back so leading '0' is visible at x=4.
        let cur_home = render_overlay(&mut surface, &mk_overlay(long_q, 0, None), &theme);
        assert_eq!(cur_home, Some((4, 8)));
        assert_eq!(surface.cell_at(4, 8).unwrap().ch, '0');

        // 4. With a right-aligned hint ("<S-Tab>", len=7 -> hint_x=11, limit=10 -> avail_w=6),
        //    cursor never overlaps the hint column.
        let cur_hint = render_overlay(
            &mut surface,
            &mk_overlay("abcdefghijkl", 12, Some("<S-Tab>")),
            &theme,
        );
        assert!(
            cur_hint.is_some_and(|(cx, cy)| cx < 10 && cy == 8),
            "cursor must stay left of prompt hint, got {cur_hint:?}"
        );
    }

    #[test]
    fn finder_grouped_live_grep_renders_headers_line_col_and_match_highlight() {
        let mut surface = Surface::new(120, 24);
        let theme = Theme::gruvbox();
        let line0 = "show_line_numbers = false";
        let line1 = "    ed.config.show_line_numbers = false;";
        let overlay = Overlay::Finder {
            title: "Grep".into(),
            prompt: "show_line_numbers".into(),
            prompt_cursor: 17,
            prompt_hint: Some("<S-Tab> plain".into()),
            results: vec![
                FinderResultItem {
                    display: "runtime/config.toml:17: show_line_numbers = false".into(),
                    path: Some("/repo/runtime/config.toml".into()),
                    git_status: None,
                    frecency: Some(('⭐', 12)),
                    grep: Some(GrepResultInfo {
                        relative_path: "runtime/config.toml".into(),
                        line_number: 17,
                        col_number: 1,
                        line_content: line0.into(),
                        match_ranges: vec![(0, 17)],
                        highlights: vec![HighlightSpan {
                            start_byte: 20,
                            end_byte: 25,
                            capture: "boolean".into(),
                        }],
                    }),
                    buffer_number: None,
                },
                FinderResultItem {
                    display: "runtime/config.toml:54: show_line_numbers = false".into(),
                    path: Some("/repo/runtime/config.toml".into()),
                    git_status: None,
                    frecency: Some(('⭐', 12)),
                    grep: Some(GrepResultInfo {
                        relative_path: "runtime/config.toml".into(),
                        line_number: 54,
                        col_number: 1,
                        line_content: line0.into(),
                        match_ranges: vec![(0, 17)],
                        highlights: vec![],
                    }),
                    buffer_number: None,
                },
                FinderResultItem {
                    display: "src/editor.rs:11488: ed.config.show_line_numbers = false;".into(),
                    path: Some("/repo/src/editor.rs".into()),
                    git_status: None,
                    frecency: None,
                    grep: Some(GrepResultInfo {
                        relative_path: "src/editor.rs".into(),
                        line_number: 11488,
                        col_number: 19,
                        line_content: line1.into(),
                        match_ranges: vec![(14, 31)],
                        highlights: vec![],
                    }),
                    buffer_number: None,
                },
            ],
            selected: 0,
            preview_title: "runtime/config.toml:17".into(),
            preview_lines: vec![line0.into()],
            preview_start_line: Some(16),
            preview_highlight_line: Some(0),
            preview_highlights: vec![],
            layout: FinderLayout::default(),
        };
        let _ = render_overlay(&mut surface, &overlay, &theme);

        let row_text = |y: u16, x_end: u16| -> String {
            (0..x_end)
                .filter_map(|x| surface.cell_at(x, y).map(|c| c.ch))
                .filter(|&c| c != '\0')
                .collect()
        };

        // Results box is y=0..21 (inner y=1..=19), BottomToTop:
        // y=19 -> :17:1  show_line_numbers = false (selected)
        // y=18 -> :54:1  show_line_numbers = false
        // y=17 -> <icon> config.toml runtime ⭐12 (file header ABOVE its matches!)
        // y=16 -> :11488:19  ed.config.show_line_numbers = false;
        // y=15 -> <icon> editor.rs src
        let r19 = row_text(19, 72);
        let r18 = row_text(18, 72);
        let r17 = row_text(17, 72);
        let r16 = row_text(16, 72);
        let r15 = row_text(15, 72);
        assert!(r19.contains(":17:1"), "row 19: {r19}");
        assert!(r19.contains("show_line_numbers = false"), "row 19: {r19}");
        assert!(r18.contains(":54:1"), "row 18: {r18}");
        assert!(
            r17.contains("config.toml") && r17.contains("runtime") && r17.contains("12"),
            "row 17 header: {r17}"
        );
        assert!(r16.contains(":11488:19"), "row 16: {r16}");
        assert!(
            r15.contains("editor.rs") && r15.contains("src"),
            "row 15 header: {r15}"
        );

        // Matched text on selected row y=19 has finder_match orange bg,
        // while syntax-highlighted `false` keeps finder_selected bg + boolean fg.
        let s_col = (0..72u16)
            .find(|&x| surface.cell_at(x, 19).unwrap().ch == 's')
            .expect("expected 's' of show_line_numbers on y=19");
        assert_eq!(
            surface.cell_at(s_col, 19).unwrap().style.bg,
            theme.finder_match.bg
        );
        assert_eq!(
            surface.cell_at(s_col, 19).unwrap().style.fg,
            theme.finder_match.fg
        );

        let f_col = (s_col + 17..72u16)
            .find(|&x| surface.cell_at(x, 19).unwrap().ch == 'f')
            .expect("expected 'f' of false on y=19");
        assert_eq!(
            surface.cell_at(f_col, 19).unwrap().style.bg,
            theme.finder_selected.bg
        );
        assert_eq!(
            surface.cell_at(f_col, 19).unwrap().style.fg,
            theme.style_for_capture("boolean").fg
        );

        // Prompt box at y=21..24, text on y=22 includes right-aligned `<S-Tab> plain`
        let prompt_row = row_text(22, 72);
        assert!(
            prompt_row.contains("> show_line_numbers"),
            "prompt: {prompt_row}"
        );
        assert!(prompt_row.contains("<S-Tab> plain"), "prompt: {prompt_row}");
    }

    #[test]
    fn finder_buffers_aligns_numbers_icons_and_filenames() {
        let mut surface = Surface::new(100, 16);
        let theme = Theme::gruvbox();
        let mut layout = FinderLayout::default();
        layout.results_order = ResultsOrder::TopToBottom;
        layout.nerd_font = true;
        let overlay = Overlay::Finder {
            title: "Buffers".into(),
            prompt: String::new(),
            prompt_cursor: 0,
            prompt_hint: None,
            results: vec![
                FinderResultItem {
                    display: "src/main.rs".into(),
                    path: Some("/repo/src/main.rs".into()),
                    git_status: None,
                    frecency: None,
                    grep: None,
                    buffer_number: Some(1),
                },
                FinderResultItem {
                    display: "Cargo.toml".into(),
                    path: Some("/repo/Cargo.toml".into()),
                    git_status: None,
                    frecency: None,
                    grep: None,
                    buffer_number: Some(12),
                },
                FinderResultItem {
                    display: "oil:///repo/src".into(),
                    path: None,
                    git_status: None,
                    frecency: None,
                    grep: None,
                    buffer_number: Some(105),
                },
                FinderResultItem {
                    display: "[No Name]".into(),
                    path: None,
                    git_status: None,
                    frecency: None,
                    grep: None,
                    buffer_number: Some(2),
                },
            ],
            selected: 0,
            preview_title: String::new(),
            preview_lines: vec![],
            preview_start_line: None,
            preview_highlight_line: None,
            preview_highlights: vec![],
            layout,
        };
        let _ = render_overlay(&mut surface, &overlay, &theme);

        // TopToBottom results start at y=1..=4 with `bar_start_x = 2`.
        // Numbers have max width 3 (`105`), so:
        // x=2..3: git sign + space
        // x=4..6: right-aligned number (`  1`, ` 12`, `105`, `  2`)
        // x=7: space
        // x=8: devicon glyph, x=9: space
        // x=10: first char of filename (`m`, `C`, `o`, `[`)
        let row_num = |y: u16| -> String {
            (4..7u16)
                .filter_map(|x| surface.cell_at(x, y).map(|c| c.ch))
                .collect()
        };
        assert_eq!(row_num(1), "  1");
        assert_eq!(row_num(2), " 12");
        assert_eq!(row_num(3), "105");
        assert_eq!(row_num(4), "  2");

        // All 4 rows have a non-space devicon at x=8 and their filename starts at x=10!
        for y in 1..=4u16 {
            assert_ne!(
                surface.cell_at(8, y).unwrap().ch,
                ' ',
                "row {y} must render an aligned devicon at x=8"
            );
            assert_eq!(surface.cell_at(9, y).unwrap().ch, ' ');
        }
        assert_eq!(surface.cell_at(10, 1).unwrap().ch, 'm'); // main.rs (basename)
        assert_eq!(surface.cell_at(10, 2).unwrap().ch, 'C'); // Cargo.toml
        assert_eq!(surface.cell_at(10, 3).unwrap().ch, 'o'); // oil:///repo/src
        assert_eq!(surface.cell_at(10, 4).unwrap().ch, '['); // [No Name]
    }

    #[test]
    fn render_buffer_wraps_long_lines_when_wrap_enabled() {
        use vee_core::{Buffer, BufferId, BufferKind, Cursor, CursorSet};
        let mut buf = Buffer::new(
            BufferId(1),
            BufferKind::Scratch("wrap".into()),
            "0123456789abcdefghij\nnext\n",
        );
        // Place cursor on 'c' (col 12)
        buf.cursors = CursorSet::single(Cursor::point(12));

        let mut surface = Surface::new(12, 8);
        let theme = Theme::gruvbox();
        let mut opts = ViewportOptions::default();
        opts.show_line_numbers = false;
        opts.show_signcolumn = true; // gutter_w = 2, text_w = 10
        opts.wrap = true;
        opts.list_chars.enabled = false;

        let cursor_pos = render_buffer(&mut surface, &buf, &theme, &opts);
        // Row 0: "0123456789" at x=2..12
        assert_eq!(surface.cell_at(2, 0).unwrap().ch, '0');
        assert_eq!(surface.cell_at(11, 0).unwrap().ch, '9');
        // Row 1 (wrapped continuation): "abcdefghij" at x=2..12
        assert_eq!(surface.cell_at(2, 1).unwrap().ch, 'a');
        assert_eq!(surface.cell_at(4, 1).unwrap().ch, 'c');
        // Row 2: "next"
        assert_eq!(surface.cell_at(2, 2).unwrap().ch, 'n');
        // Row 3: past EOF -> '~' (no phantom blank line from trailing '\n')
        assert_eq!(surface.cell_at(0, 3).unwrap().ch, '~');
        // Cursor on 'c' is at (x=4, y=1)
        assert_eq!(cursor_pos, Some((4, 1)));
    }

    #[test]
    fn oil_buffer_renders_nerdfont_directory_and_file_icons_without_trailing_blank_line() {
        use std::path::PathBuf;
        use vee_core::BufferId;

        let mut surface = Surface::new(80, 12);
        let theme = Theme::gruvbox();
        let text = "../\n/001 src/\n/002 main.rs\n/003 Cargo.toml";
        let buf = Buffer::new(BufferId(1), BufferKind::Oil(PathBuf::from("/tmp")), text);

        // sign_w(2) + linenr(3 + 1 = 4) = 6 -> icon at x = 6, padding spaces at x = 7..=8, text starts at x = 9
        let opts = ViewportOptions::default();
        assert!(opts.nerd_font);
        let cursor_pos = render_buffer(&mut surface, &buf, &theme, &opts);
        assert_eq!(cursor_pos, Some((9, 0)));

        // Row 0: ../ -> folder icon + spaces + text
        let dir0 = surface.cell_at(6, 0).unwrap();
        assert_eq!(dir0.ch, icons::DIRECTORY_ICON.glyph);
        assert_eq!(dir0.style.fg, theme.directory.fg);
        assert_eq!(
            theme.directory.fg,
            crossterm::style::Color::Rgb {
                r: 0xb8,
                g: 0xbb,
                b: 0x26
            }
        );
        assert_eq!(surface.cell_at(7, 0).unwrap().ch, ' ');
        assert_eq!(surface.cell_at(8, 0).unwrap().ch, ' ');

        // Row 1: /001 src/ -> folder icon + spaces + concealed ID, so `src/` starts at x = 9
        let dir1 = surface.cell_at(6, 1).unwrap();
        assert_eq!(dir1.ch, icons::DIRECTORY_ICON.glyph);
        assert_eq!(dir1.style.fg, theme.directory.fg);
        assert_eq!(surface.cell_at(7, 1).unwrap().ch, ' ');
        assert_eq!(surface.cell_at(8, 1).unwrap().ch, ' ');
        let dir1_name_ch = surface.cell_at(9, 1).unwrap();
        assert_eq!(dir1_name_ch.ch, 's');
        assert_eq!(dir1_name_ch.style.fg, theme.directory.fg);
        assert!(dir1_name_ch.style.bold);

        // Row 2: /002 main.rs -> Rust devicon + spaces + concealed ID, `main.rs` starts at x = 9
        let rs_icon = icons::file_icon("main.rs");
        let cell2 = surface.cell_at(6, 2).unwrap();
        assert_eq!(cell2.ch, rs_icon.glyph);
        assert_eq!(cell2.style.fg, rs_icon.color);
        assert_eq!(surface.cell_at(9, 2).unwrap().ch, 'm');

        // Row 3: /003 Cargo.toml -> TOML devicon + spaces + concealed ID, `Cargo.toml` starts at x = 9
        let toml_icon = icons::file_icon("Cargo.toml");
        let cell3 = surface.cell_at(6, 3).unwrap();
        assert_eq!(cell3.ch, toml_icon.glyph);
        assert_eq!(cell3.style.fg, toml_icon.color);
        assert_eq!(surface.cell_at(9, 3).unwrap().ch, 'C');

        // Row 4: past end of buffer -> '~' (no trailing empty line!)
        assert_eq!(surface.cell_at(0, 4).unwrap().ch, '~');

        // With nerd_font disabled, text starts right after line numbers at x = 6
        let mut surface_plain = Surface::new(80, 12);
        let opts_plain = ViewportOptions {
            nerd_font: false,
            ..ViewportOptions::default()
        };
        let cursor_plain = render_buffer(&mut surface_plain, &buf, &theme, &opts_plain);
        assert_eq!(cursor_plain, Some((6, 0)));
        assert_eq!(surface_plain.cell_at(6, 0).unwrap().ch, '.');
    }

    #[test]
    fn oil_buffer_renders_hidden_files_and_dirs_in_grey() {
        use std::path::PathBuf;
        use vee_core::BufferId;

        let mut surface = Surface::new(80, 12);
        let theme = Theme::gruvbox();
        let text = "../\n/001 .git/\n/002 src/\n/003 .gitignore\n/004 main.rs";
        let mut buf = Buffer::new(BufferId(1), BufferKind::Oil(PathBuf::from("/tmp")), text);
        // Move cursor off row 0 so row 0's first char isn't covered by the block cursor
        buf.cursors.primary_mut().head = buf.rope.line_to_char(4);

        let opts = ViewportOptions::default();
        render_buffer(&mut surface, &buf, &theme, &opts);

        let expected_grey = crossterm::style::Color::Rgb {
            r: 0x92,
            g: 0x83,
            b: 0x74,
        };
        assert_eq!(theme.hidden.fg, expected_grey);
        assert!(!theme.hidden.bold);

        // Row 0: ../ -> folder icon stays directory color, name is grey (OilDirHidden)
        assert_eq!(surface.cell_at(6, 0).unwrap().style.fg, theme.directory.fg);
        let dotdot = surface.cell_at(9, 0).unwrap();
        assert_eq!(dotdot.ch, '.');
        assert_eq!(dotdot.style.fg, expected_grey);
        assert!(!dotdot.style.bold);

        // Row 1: /001 .git/ -> folder icon stays directory color, name is grey (OilDirHidden)
        assert_eq!(surface.cell_at(6, 1).unwrap().style.fg, theme.directory.fg);
        let hidden_dir = surface.cell_at(9, 1).unwrap();
        assert_eq!(hidden_dir.ch, '.');
        assert_eq!(hidden_dir.style.fg, expected_grey);
        assert!(!hidden_dir.style.bold);

        // Row 2: /002 src/ -> normal directory stays bold directory color
        let normal_dir = surface.cell_at(9, 2).unwrap();
        assert_eq!(normal_dir.ch, 's');
        assert_eq!(normal_dir.style.fg, theme.directory.fg);
        assert!(normal_dir.style.bold);

        // Row 3: /003 .gitignore -> file icon keeps devicon color, name is grey (OilFileHidden)
        let gitignore_icon = icons::file_icon(".gitignore");
        assert_eq!(
            surface.cell_at(6, 3).unwrap().style.fg,
            gitignore_icon.color
        );
        let hidden_file = surface.cell_at(9, 3).unwrap();
        assert_eq!(hidden_file.ch, '.');
        assert_eq!(hidden_file.style.fg, expected_grey);
        assert!(!hidden_file.style.bold);

        // Row 4: /004 main.rs -> normal file stays normal fg
        let normal_file = surface.cell_at(10, 4).unwrap();
        assert_eq!(normal_file.ch, 'a');
        assert_eq!(normal_file.style.fg, theme.normal.fg);
    }

    #[test]
    fn oil_buffer_renders_symlinks_with_target_icon_and_highlight() {
        use std::path::PathBuf;
        use vee_core::BufferId;

        let mut surface = Surface::new(80, 10);
        let theme = Theme::gruvbox();
        let text = "../\n/001 dir_link/ -> ../src/\n/002 rs_link -> target.rs";
        let mut buf = Buffer::new(BufferId(1), BufferKind::Oil(PathBuf::from("/tmp")), text);
        // Keep cursor on row 0 so rows 1-2 aren't covered by block cursor
        buf.cursors.primary_mut().head = 0;

        let opts = ViewportOptions::default();
        render_buffer(&mut surface, &buf, &theme, &opts);

        // Row 1: /001 dir_link/ -> ../src/
        // Folder icon in directory color, name in directory color, `-> ../src/` in hidden/comment color
        assert_eq!(
            surface.cell_at(6, 1).unwrap().ch,
            icons::DIRECTORY_ICON.glyph
        );
        assert_eq!(surface.cell_at(6, 1).unwrap().style.fg, theme.directory.fg);
        let dir_link_name = surface.cell_at(9, 1).unwrap();
        assert_eq!(dir_link_name.ch, 'd');
        assert_eq!(dir_link_name.style.fg, theme.directory.fg);
        // `dir_link/` is 9 chars (x=9..18), ` -> ` starts at x=18
        let arrow = surface.cell_at(19, 1).unwrap();
        assert_eq!(arrow.ch, '-');
        assert_eq!(arrow.style.fg, theme.hidden.fg);

        // Row 2: /002 rs_link -> target.rs
        // Devicon resolved from target (`target.rs` -> Rust icon), name in diag_info, `-> target.rs` in hidden
        let rs_icon = icons::file_icon("target.rs");
        assert_eq!(surface.cell_at(6, 2).unwrap().ch, rs_icon.glyph);
        assert_eq!(surface.cell_at(6, 2).unwrap().style.fg, rs_icon.color);
        let file_link_name = surface.cell_at(9, 2).unwrap();
        assert_eq!(file_link_name.ch, 'r');
        assert_eq!(file_link_name.style.fg, theme.diag_info.fg);
        // `rs_link` is 7 chars (x=9..16), ` -> ` starts at x=16
        let file_arrow = surface.cell_at(17, 2).unwrap();
        assert_eq!(file_arrow.ch, '-');
        assert_eq!(file_arrow.style.fg, theme.hidden.fg);
    }

    #[test]
    fn oil_buffer_highlights_broken_symlinks_in_red() {
        use std::path::PathBuf;
        use vee_core::BufferId;

        let mut surface = Surface::new(80, 10);
        let theme = Theme::gruvbox();
        let text = "../\n/001 good_link -> target.rs\n/002 broken_link -> missing.rs\n/003 .hidden_broken -> nope.txt\nnew_broken -> ghost.txt";
        let mut buf = Buffer::new(BufferId(1), BufferKind::Oil(PathBuf::from("/tmp")), text);
        buf.cursors.primary_mut().head = 0;

        let mut opts = ViewportOptions::default();
        opts.oil_broken_symlink_lines = Some(std::collections::HashSet::from([2, 3, 4]));
        render_buffer(&mut surface, &buf, &theme, &opts);

        // Row 1: valid symlink keeps diag_info name and hidden arrow
        let good_name = surface.cell_at(9, 1).unwrap();
        assert_eq!(good_name.ch, 'g');
        assert_eq!(good_name.style.fg, theme.diag_info.fg);

        // Row 2: broken symlink has red icon, red name, and red `-> target`
        let broken_icon = surface.cell_at(6, 2).unwrap();
        assert_eq!(broken_icon.style.fg, theme.diag_error.fg);
        let broken_name = surface.cell_at(9, 2).unwrap();
        assert_eq!(broken_name.ch, 'b');
        assert_eq!(broken_name.style.fg, theme.diag_error.fg);
        // `broken_link` is 11 chars (x=9..20), ` -> missing.rs` starts at x=20
        let broken_arrow = surface.cell_at(21, 2).unwrap();
        assert_eq!(broken_arrow.ch, '-');
        assert_eq!(broken_arrow.style.fg, theme.diag_error.fg);
        let broken_target = surface.cell_at(24, 2).unwrap();
        assert_eq!(broken_target.ch, 'm');
        assert_eq!(broken_target.style.fg, theme.diag_error.fg);

        // Row 3: hidden broken symlink is still red (broken takes priority over hidden grey)
        let hidden_broken = surface.cell_at(9, 3).unwrap();
        assert_eq!(hidden_broken.ch, '.');
        assert_eq!(hidden_broken.style.fg, theme.diag_error.fg);

        // Row 4: unsaved new broken symlink shows `+` signcolumn and bold italic red text + red icon
        let sign = surface.cell_at(0, 4).unwrap();
        assert_eq!(sign.ch, '+');
        assert_eq!(sign.style.fg, theme.git_add.fg);
        let new_broken_icon = surface.cell_at(6, 4).unwrap();
        assert_eq!(new_broken_icon.style.fg, theme.diag_error.fg);
        assert!(new_broken_icon.style.bold);
        let new_broken_name = surface.cell_at(9, 4).unwrap();
        assert_eq!(new_broken_name.ch, 'n');
        assert_eq!(new_broken_name.style.fg, theme.diag_error.fg);
        assert!(new_broken_name.style.bold);
        assert!(new_broken_name.style.italic);
    }

    #[test]
    fn oil_buffer_highlights_unsaved_new_entries_with_signcolumn_icon() {
        use std::path::PathBuf;
        use vee_core::BufferId;

        let mut surface = Surface::new(80, 12);
        let theme = Theme::gruvbox();
        let text = "../\n/001 existing.rs\nfresh.rs\nnewdir/\nnewlink -> existing.rs";
        let mut buf = Buffer::new(BufferId(1), BufferKind::Oil(PathBuf::from("/tmp")), text);
        buf.cursors.primary_mut().head = 0;

        let opts = ViewportOptions::default();
        render_buffer(&mut surface, &buf, &theme, &opts);

        // Row 0 (`../`) and Row 1 (`/001 existing.rs`): NO `+` signcolumn icon
        assert_ne!(surface.cell_at(0, 0).unwrap().ch, '+');
        assert_ne!(surface.cell_at(0, 1).unwrap().ch, '+');
        let existing_cell = surface.cell_at(9, 1).unwrap();
        assert_eq!(existing_cell.ch, 'e');
        assert_eq!(existing_cell.style.fg, theme.normal.fg);
        assert!(!existing_cell.style.italic);

        // Row 2 (`fresh.rs`): signcolumn `+` in git_add, bold green icon, bold italic git_add text
        let sign_file = surface.cell_at(0, 2).unwrap();
        assert_eq!(sign_file.ch, '+');
        assert_eq!(sign_file.style.fg, theme.git_add.fg);
        assert!(sign_file.style.bold);
        let icon_file = surface.cell_at(6, 2).unwrap();
        assert_eq!(icon_file.style.fg, theme.git_add.fg);
        assert!(icon_file.style.bold);
        let fresh_cell = surface.cell_at(9, 2).unwrap();
        assert_eq!(fresh_cell.ch, 'f');
        assert_eq!(fresh_cell.style.fg, theme.git_add.fg);
        assert!(fresh_cell.style.bold);
        assert!(fresh_cell.style.italic);

        // Row 3 (`newdir/`): signcolumn `+` in git_add, text bold + italic git_add
        let sign_dir = surface.cell_at(0, 3).unwrap();
        assert_eq!(sign_dir.ch, '+');
        assert_eq!(sign_dir.style.fg, theme.git_add.fg);
        let dir_cell = surface.cell_at(9, 3).unwrap();
        assert_eq!(dir_cell.ch, 'n');
        assert_eq!(dir_cell.style.fg, theme.git_add.fg);
        assert!(dir_cell.style.bold);
        assert!(dir_cell.style.italic);

        // Row 4 (`newlink -> existing.rs`): signcolumn `+`, name in bold italic git_add, arrow in hidden
        let sign_link = surface.cell_at(0, 4).unwrap();
        assert_eq!(sign_link.ch, '+');
        assert_eq!(sign_link.style.fg, theme.git_add.fg);
        let link_cell = surface.cell_at(9, 4).unwrap();
        assert_eq!(link_cell.ch, 'n');
        assert_eq!(link_cell.style.fg, theme.git_add.fg);
        assert!(link_cell.style.bold);
        assert!(link_cell.style.italic);

        // With `oil_new_lines` marking Row 1 (`/001 existing.rs` as a copy/move/rename target):
        let mut opts_copy = ViewportOptions::default();
        opts_copy.oil_new_lines = Some(std::collections::HashSet::from([1]));
        surface.clear(theme.normal);
        render_buffer(&mut surface, &buf, &theme, &opts_copy);
        let sign_copy = surface.cell_at(0, 1).unwrap();
        assert_eq!(sign_copy.ch, '+');
        assert_eq!(sign_copy.style.fg, theme.git_add.fg);
        assert!(sign_copy.style.bold);
        let icon_copy = surface.cell_at(6, 1).unwrap();
        assert_eq!(icon_copy.style.fg, theme.git_add.fg);
        assert!(icon_copy.style.bold);
        let copy_cell = surface.cell_at(9, 1).unwrap();
        assert_eq!(copy_cell.ch, 'e');
        assert_eq!(copy_cell.style.fg, theme.git_add.fg);
        assert!(copy_cell.style.bold);
        assert!(copy_cell.style.italic);
    }

    #[test]
    fn render_buffer_shows_invisible_whitespace_symbols_when_listchars_enabled() {
        use vee_core::{Buffer, BufferId, BufferKind};
        let buf = Buffer::new(
            BufferId(1),
            BufferKind::Scratch("invis".into()),
            "a b\tc\u{00a0}d \n",
        );
        let mut surface = Surface::new(20, 5);
        let theme = Theme::gruvbox();
        let mut opts = ViewportOptions::default();
        opts.show_line_numbers = false;
        opts.show_signcolumn = false;
        opts.list_chars = ListCharsOptions {
            enabled: true,
            space: '·',
            tab: '→',
            trail: '•',
            nbsp: '+',
        };

        render_buffer(&mut surface, &buf, &theme, &opts);
        assert_eq!(surface.cell_at(0, 0).unwrap().ch, 'a');
        assert_eq!(surface.cell_at(1, 0).unwrap().ch, '·');
        assert_eq!(surface.cell_at(1, 0).unwrap().style.fg, theme.line_nr.fg);
        assert_eq!(surface.cell_at(3, 0).unwrap().ch, '→');
        assert_eq!(surface.cell_at(5, 0).unwrap().ch, '+');
        assert_eq!(surface.cell_at(7, 0).unwrap().ch, '•');

        // Disabled -> spaces render as plain ' '
        opts.list_chars.enabled = false;
        let mut surface_off = Surface::new(20, 5);
        render_buffer(&mut surface_off, &buf, &theme, &opts);
        assert_eq!(surface_off.cell_at(1, 0).unwrap().ch, ' ');
        assert_eq!(surface_off.cell_at(7, 0).unwrap().ch, ' ');
    }

    #[test]
    fn signcolumn_prioritizes_diagnostics_over_git_and_leaves_padding_column() {
        use vee_core::{Buffer, BufferId, BufferKind, Diagnostic, DiagnosticSeverity, GitSignKind};
        let mut buf = Buffer::new(
            BufferId(1),
            BufferKind::Scratch("signs".into()),
            "line0\nline1\nline2\n",
        );
        // Line 0: both git Added and Error + Warning -> Error wins at col 0
        buf.git_signs.insert(0, GitSignKind::Added);
        buf.diagnostics.push(Diagnostic {
            line: 0,
            col: 0,
            end_line: 0,
            end_col: 4,
            severity: DiagnosticSeverity::Warning,
            message: "warn".into(),
            source: None,
            code: None,
        });
        buf.diagnostics.push(Diagnostic {
            line: 0,
            col: 0,
            end_line: 0,
            end_col: 4,
            severity: DiagnosticSeverity::Error,
            message: "err".into(),
            source: None,
            code: None,
        });
        // Line 1: git Modified only -> git sign at col 0
        buf.git_signs.insert(1, GitSignKind::Modified);

        let mut surface = Surface::new(30, 6);
        let theme = Theme::gruvbox();
        let mut opts = ViewportOptions::default();
        opts.show_line_numbers = false;
        opts.show_signcolumn = true;

        render_buffer(&mut surface, &buf, &theme, &opts);

        // Line 0: Nerd Font error icon at col 0, empty padding at col 1, code 'l' at col 2
        assert_eq!(surface.cell_at(0, 0).unwrap().ch, '\u{f015a}');
        assert_eq!(surface.cell_at(0, 0).unwrap().style.fg, theme.diag_error.fg);
        assert_eq!(surface.cell_at(1, 0).unwrap().ch, ' ');
        assert_eq!(surface.cell_at(2, 0).unwrap().ch, 'l');

        // Line 1: git sign '~' at col 0, empty padding at col 1, code 'l' at col 2
        assert_eq!(surface.cell_at(0, 1).unwrap().ch, '~');
        assert_eq!(surface.cell_at(0, 1).unwrap().style.fg, theme.git_change.fg);
        assert_eq!(surface.cell_at(1, 1).unwrap().ch, ' ');
        assert_eq!(surface.cell_at(2, 1).unwrap().ch, 'l');

        // Line 2: no sign -> cols 0 and 1 empty, code 'l' at col 2
        assert_eq!(surface.cell_at(0, 2).unwrap().ch, ' ');
        assert_eq!(surface.cell_at(1, 2).unwrap().ch, ' ');
        assert_eq!(surface.cell_at(2, 2).unwrap().ch, 'l');
    }

    #[test]
    fn signcolumn_renders_diagnostic_devicons_and_ascii_fallback() {
        use vee_core::{Buffer, BufferId, BufferKind, Diagnostic, DiagnosticSeverity};
        let mut buf = Buffer::new(
            BufferId(1),
            BufferKind::File("diag.rs".into()),
            "l0\nl1\nl2\nl3\n",
        );
        for (line, severity) in [
            (0, DiagnosticSeverity::Error),
            (1, DiagnosticSeverity::Warning),
            (2, DiagnosticSeverity::Info),
            (3, DiagnosticSeverity::Hint),
        ] {
            buf.diagnostics.push(Diagnostic {
                line,
                col: 0,
                end_line: line,
                end_col: 2,
                severity,
                message: "msg".into(),
                source: None,
                code: None,
            });
        }

        let theme = Theme::gruvbox();
        let mut opts = ViewportOptions::default();
        opts.show_line_numbers = false;
        opts.show_signcolumn = true;
        opts.nerd_font = true;

        let mut surface = Surface::new(24, 8);
        render_buffer(&mut surface, &buf, &theme, &opts);
        assert_eq!(surface.cell_at(0, 0).unwrap().ch, '\u{f015a}'); // Error 󰅚
        assert_eq!(surface.cell_at(0, 0).unwrap().style.fg, theme.diag_error.fg);
        assert_eq!(surface.cell_at(0, 1).unwrap().ch, '\u{f002a}'); // Warning 󰀪
        assert_eq!(surface.cell_at(0, 1).unwrap().style.fg, theme.diag_warn.fg);
        assert_eq!(surface.cell_at(0, 2).unwrap().ch, '\u{f02fd}'); // Info 󰋽
        assert_eq!(surface.cell_at(0, 2).unwrap().style.fg, theme.diag_info.fg);
        assert_eq!(surface.cell_at(0, 3).unwrap().ch, '\u{f0336}'); // Hint 󰌶
        assert_eq!(surface.cell_at(0, 3).unwrap().style.fg, theme.diag_hint.fg);
        for row in 0..4 {
            assert_eq!(surface.cell_at(1, row).unwrap().ch, ' ');
        }

        // ASCII fallback when nerd_font = false
        opts.nerd_font = false;
        let mut ascii_surface = Surface::new(24, 8);
        render_buffer(&mut ascii_surface, &buf, &theme, &opts);
        assert_eq!(ascii_surface.cell_at(0, 0).unwrap().ch, 'E');
        assert_eq!(ascii_surface.cell_at(0, 1).unwrap().ch, 'W');
        assert_eq!(ascii_surface.cell_at(0, 2).unwrap().ch, 'I');
        assert_eq!(ascii_surface.cell_at(0, 3).unwrap().ch, 'H');
    }

    #[test]
    fn signcolumn_renders_nvim_git_sign_symbols() {
        use vee_core::{Buffer, BufferId, BufferKind, GitSignKind};
        let mut buf = Buffer::new(
            BufferId(1),
            BufferKind::File("test.rs".into()),
            "l0\nl1\nl2\nl3\nl4\n",
        );
        buf.git_signs.insert(0, GitSignKind::TopDeleted);
        buf.git_signs.insert(1, GitSignKind::Added);
        buf.git_signs.insert(2, GitSignKind::Modified);
        buf.git_signs.insert(3, GitSignKind::Deleted);
        buf.git_signs.insert(4, GitSignKind::ChangeDelete);

        let mut surface = Surface::new(24, 9);
        let theme = Theme::gruvbox();
        let mut opts = ViewportOptions::default();
        opts.show_line_numbers = false;
        opts.show_signcolumn = true;

        render_buffer(&mut surface, &buf, &theme, &opts);

        // Matches gitsigns.nvim signcolumn symbols
        assert_eq!(surface.cell_at(0, 0).unwrap().ch, '‾');
        assert_eq!(surface.cell_at(0, 0).unwrap().style.fg, theme.git_delete.fg);
        assert_eq!(surface.cell_at(0, 1).unwrap().ch, '+');
        assert_eq!(surface.cell_at(0, 1).unwrap().style.fg, theme.git_add.fg);
        assert_eq!(surface.cell_at(0, 2).unwrap().ch, '~');
        assert_eq!(surface.cell_at(0, 2).unwrap().style.fg, theme.git_change.fg);
        assert_eq!(surface.cell_at(0, 3).unwrap().ch, '_');
        assert_eq!(surface.cell_at(0, 3).unwrap().style.fg, theme.git_delete.fg);
        assert_eq!(surface.cell_at(0, 4).unwrap().ch, '~');
        assert_eq!(surface.cell_at(0, 4).unwrap().style.fg, theme.git_change.fg);
        // Row past EOF shows '~' in non-git line_nr style
        assert_eq!(surface.cell_at(0, 5).unwrap().ch, '~');
        assert_eq!(surface.cell_at(0, 5).unwrap().style.fg, theme.line_nr.fg);
    }

    #[test]
    fn render_buffer_word_wraps_without_splitting_words() {
        use vee_core::{Buffer, BufferId, BufferKind};
        // "hello world foo" (15 chars) with text_w = 10 should wrap as:
        //   row 0: "hello "
        //   row 1: "world foo"
        // (keeping "world" intact instead of splitting "worl" / "d foo").
        let buf = Buffer::new(
            BufferId(1),
            BufferKind::Scratch("wordwrap".into()),
            "hello world foo\nsupercalifragilistic\n",
        );
        let mut surface = Surface::new(12, 8);
        let theme = Theme::gruvbox();
        let mut opts = ViewportOptions::default();
        opts.show_line_numbers = false;
        opts.show_signcolumn = true; // gutter_w = 2, text_w = 10
        opts.wrap = true;
        opts.list_chars.enabled = false;

        render_buffer(&mut surface, &buf, &theme, &opts);

        let row_str = |y: u16| -> String {
            (2..12)
                .map(|x| surface.cell_at(x, y).unwrap().ch)
                .collect::<String>()
        };
        assert_eq!(row_str(0).trim_end(), "hello");
        assert_eq!(row_str(1).trim_end(), "world foo");
        // Single 20-char word falls back to hard-wrap at width 10
        assert_eq!(row_str(2), "supercalif");
        assert_eq!(row_str(3), "ragilistic");
    }

    #[test]
    fn render_buffer_supports_scroll_sub_row_and_wide_char_wrapping() {
        use vee_core::{Buffer, BufferId, BufferKind, Cursor, CursorSet};
        // Line 0 wraps into 5 rows of 10 ASCII chars each; line 1 is "END"
        let mut buf = Buffer::new(
            BufferId(1),
            BufferKind::Scratch("subrow".into()),
            "00000000001111111111222222222233333333334444444444\nEND\n",
        );
        buf.scroll_line = 0;
        buf.scroll_sub_row = 3; // start on "3333333333"
        // Place cursor at '4' on sub-row 4 (char 42)
        buf.cursors = CursorSet::single(Cursor::point(42));

        let mut surface = Surface::new(12, 5); // text_height = 3 (with cmdline), gutter_w = 2, text_w = 10
        let theme = Theme::gruvbox();
        let mut opts = ViewportOptions::default();
        opts.show_line_numbers = false;
        opts.show_signcolumn = true;
        opts.wrap = true;
        opts.list_chars.enabled = false;

        let cursor_pos = render_buffer(&mut surface, &buf, &theme, &opts);
        let row_str = |y: u16| -> String {
            (2..12)
                .map(|x| surface.cell_at(x, y).unwrap().ch)
                .collect::<String>()
        };
        assert_eq!(row_str(0), "3333333333");
        assert_eq!(row_str(1), "4444444444");
        assert_eq!(row_str(2).trim_end(), "END");
        // Cursor at char 42 is on sub-row 4 -> screen row 1, x = gutter_w (2) + 2 = 4
        assert_eq!(cursor_pos, Some((4, 1)));

        // Wide-char line (6 emojis = 12 cols > text_w 10) wraps cleanly at 5 emojis
        let mut wide_buf = Buffer::new(
            BufferId(2),
            BufferKind::Scratch("wide".into()),
            "🔥🔥🔥🔥🔥🔥\nOK\n",
        );
        // Cursor on 'O' of line 1 (char index 7)
        wide_buf.cursors = CursorSet::single(Cursor::point(7));
        let mut surface2 = Surface::new(12, 5);
        let pos2 = render_buffer(&mut surface2, &wide_buf, &theme, &opts);
        // Row 0: 5 emojis, Row 1: 1 emoji, Row 2: "OK" -> cursor at (2, 2)
        assert_eq!(pos2, Some((2, 2)));
        assert_eq!(surface2.cell_at(2, 1).unwrap().ch, '🔥');
        assert_eq!(surface2.cell_at(2, 2).unwrap().ch, 'O');
    }

    #[test]
    fn indent_guides_render_vertical_bars_and_highlight_focused_scope() {
        use vee_core::{Buffer, BufferId, BufferKind, Cursor, CursorSet};

        let src = concat!(
            "return {\n",            // 0 (indent 0)
            "  'nvim-lualine',\n",   // 1 (indent 2)
            "  opts = function()\n", // 2 (indent 2)
            "    local file = 1\n",  // 3 (indent 4)
            "\n",                    // 4 (blank, bridged to 4)
            "    return {\n",        // 5 (indent 4)
            "      options = {\n",   // 6 (indent 6) <- cursor on 'o'
            "        icons = 1,\n",  // 7 (indent 8)
            "        disabl = {\n",  // 8 (indent 8)
            "          stat = 1,\n", // 9 (indent 10)
            "        },\n",          // 10 (indent 8)
            "        always = 1,\n", // 11 (indent 8)
            "      },\n",            // 12 (indent 6)
            "    }\n",               // 13 (indent 4)
            "  end,\n",              // 14 (indent 2)
            "}\n",                   // 15 (indent 0)
        );

        let mut buf = Buffer::new(BufferId(1), BufferKind::Scratch("lualine.lua".into()), src);
        // Place cursor on 'o' of `options = {` (line 6, col 6)
        let options_pos = buf.rope.line_to_char(6) + 6;
        buf.cursors = CursorSet::single(Cursor::point(options_pos));

        let theme = Theme::gruvbox();
        let mut opts = ViewportOptions::default();
        opts.show_line_numbers = false;
        opts.show_signcolumn = false; // gutter_w = 0, screen x == visual col
        opts.list_chars.enabled = false;
        opts.indent_guides.indent_width = 2;

        let mut surface = Surface::new(40, 20);
        render_buffer(&mut surface, &buf, &theme, &opts);

        // Regular indent guides at cols 0, 2, 4 on line 6 (`      options = {`)
        for col in [0u16, 2, 4] {
            let cell = surface.cell_at(col, 6).unwrap();
            assert_eq!(cell.ch, '│', "expected guide at line 6 col {col}");
            assert_eq!(cell.style.fg, theme.indent_guide.fg);
        }
        // 'o' at line 6 col 6 is NOT overwritten by scope guide
        assert_eq!(surface.cell_at(6, 6).unwrap().ch, 'o');

        // Blank line 4 bridges guides at cols 0 and 2 in regular color
        for col in [0u16, 2] {
            let cell = surface.cell_at(col, 4).unwrap();
            assert_eq!(
                cell.ch, '│',
                "expected bridged guide on blank line 4 col {col}"
            );
            assert_eq!(cell.style.fg, theme.indent_guide.fg);
        }

        // Focused scope guide at col 6 is highlighted in `theme.indent_guide_scope.fg`
        // across all child lines of `options` (lines 7..=11)
        for row in 7u16..=11 {
            let scope_cell = surface.cell_at(6, row).unwrap();
            assert_eq!(
                scope_cell.ch, '│',
                "expected scope guide at row {row} col 6"
            );
            assert_eq!(
                scope_cell.style.fg, theme.indent_guide_scope.fg,
                "row {row} col 6 should use focused scope color"
            );
            // Outer guides stay in regular indent_guide color
            for outer in [0u16, 2, 4] {
                assert_eq!(
                    surface.cell_at(outer, row).unwrap().style.fg,
                    theme.indent_guide.fg
                );
            }
        }
        // Inner nested guide at col 8 on line 9 (`          stat = 1,`) stays regular color
        assert_eq!(surface.cell_at(8, 9).unwrap().ch, '│');
        assert_eq!(
            surface.cell_at(8, 9).unwrap().style.fg,
            theme.indent_guide.fg
        );

        // Move cursor into `disabl` (`stat = 1,` at line 9, col 10):
        // focused scope shifts to col 8 (line 9 only), and col 6 reverts to regular guide color.
        let stat_pos = buf.rope.line_to_char(9) + 10;
        buf.cursors = CursorSet::single(Cursor::point(stat_pos));
        surface.clear(theme.normal);
        render_buffer(&mut surface, &buf, &theme, &opts);
        assert_eq!(
            surface.cell_at(8, 9).unwrap().style.fg,
            theme.indent_guide_scope.fg
        );
        assert_eq!(
            surface.cell_at(6, 9).unwrap().style.fg,
            theme.indent_guide.fg
        );

        // Unfocused pane with scope_only_current = true: no scope guide highlighted
        surface.clear(theme.normal);
        render_buffer_in_rect(
            &mut surface,
            Rect::new(0, 0, 40, 18),
            &buf,
            &theme,
            &opts,
            false,
        );
        assert_eq!(surface.cell_at(8, 9).unwrap().ch, '│');
        assert_eq!(
            surface.cell_at(8, 9).unwrap().style.fg,
            theme.indent_guide.fg
        );

        // Oil buffer does NOT render indent guides
        let oil_buf = Buffer::new(
            BufferId(2),
            BufferKind::Oil(std::path::PathBuf::from("/tmp")),
            "/001     indented.txt\n",
        );
        surface.clear(theme.normal);
        render_buffer(&mut surface, &oil_buf, &theme, &opts);
        assert_ne!(surface.cell_at(0, 0).unwrap().ch, '│');
    }

    #[test]
    fn focused_rename_popup_fits_full_title_without_truncation() {
        let theme = Theme::gruvbox();
        for initial in ["", "x", "foo", "very_long_symbol_name_for_rename"] {
            let buf = Buffer::new(
                vee_core::BufferId(1),
                BufferKind::Scratch("Rename".into()),
                initial,
            );
            for surface_w in [22u16, 40, 80] {
                let mut surface = Surface::new(surface_w, 12);
                surface.clear(theme.normal);
                render_cursor_popup(
                    &mut surface,
                    &buf,
                    "Rename",
                    4,
                    2,
                    true,
                    BorderStyle::Rounded,
                    &theme,
                    2,
                );
                let top_row: String = (0..surface_w)
                    .map(|x| surface.cell_at(x, 3).unwrap().ch)
                    .collect();
                assert!(
                    top_row.contains(" Rename [focused] "),
                    "surface_w={surface_w} initial={initial:?}: top_row={top_row:?} truncated [focused]"
                );
            }
        }
    }

    #[test]
    fn cmp_overlay_renders_colored_icon_and_type_before_suggestion() {
        let theme = Theme::gruvbox();
        let mut surface = Surface::new(80, 16);
        surface.clear(theme.normal);

        let overlay = Overlay::Completion {
            items: vec![
                CompletionOverlayItem {
                    label: "my_func".into(),
                    detail: "fn() -> usize".into(),
                    kind: CompletionKind::Function,
                },
                CompletionOverlayItem {
                    label: "MyStruct".into(),
                    detail: String::new(),
                    kind: CompletionKind::Struct,
                },
                CompletionOverlayItem {
                    label: "my_buf_word".into(),
                    detail: String::new(),
                    kind: CompletionKind::Buffer,
                },
                CompletionOverlayItem {
                    label: "main.rs".into(),
                    detail: String::new(),
                    kind: CompletionKind::PathFile,
                },
            ],
            selected: 1,
            prefix: "my".into(),
            anchor_x: 2,
            anchor_y: 1,
        };
        assert_eq!(render_overlay(&mut surface, &overlay, &theme), None);

        // Box top at y=2 (rounded border), rows at y=3..=6
        assert_eq!(surface.cell_at(2, 2).unwrap().ch, '╭');

        let row_text =
            |y: u16| -> String { (0..80).map(|x| surface.cell_at(x, y).unwrap().ch).collect() };
        let row0 = row_text(3);
        let row1 = row_text(4);
        let row2 = row_text(5);
        let row3 = row_text(6);

        // Type & icon MUST appear BEFORE the suggestion label
        let fn_pos = row0.find("Fn").expect("row0 should contain Fn kind");
        let label0_pos = row0.find("my_func").expect("row0 should contain my_func");
        assert!(
            fn_pos < label0_pos,
            "type must precede suggestion: {row0:?}"
        );
        assert!(row0.contains("󰊕"), "Function icon missing: {row0:?}");

        let struct_pos = row1
            .find("Struct")
            .expect("row1 should contain Struct kind");
        let label1_pos = row1.find("MyStruct").expect("row1 should contain MyStruct");
        assert!(
            struct_pos < label1_pos,
            "type must precede suggestion: {row1:?}"
        );
        assert!(row1.contains("󰙅"), "Struct icon missing: {row1:?}");

        let buf_pos = row2.find("Buf").expect("row2 should contain Buf kind");
        let label2_pos = row2
            .find("my_buf_word")
            .expect("row2 should contain my_buf_word");
        assert!(
            buf_pos < label2_pos,
            "type must precede suggestion: {row2:?}"
        );
        assert!(row2.contains("󰦪"), "Buffer icon missing: {row2:?}");

        let path_pos = row3.find("Path").expect("row3 should contain Path kind");
        let label3_pos = row3.find("main.rs").expect("row3 should contain main.rs");
        assert!(
            path_pos < label3_pos,
            "type must precede suggestion: {row3:?}"
        );

        // Distinct foreground colorization per kind (Function=blue, Struct=yellow, Buffer=aqua)
        let fn_cell = surface.cell_at(4, 3).unwrap();
        let struct_cell = surface.cell_at(4, 4).unwrap();
        let buf_cell = surface.cell_at(4, 5).unwrap();
        assert_eq!(fn_cell.style.fg, theme.diag_info.fg);
        assert_eq!(struct_cell.style.fg, theme.style_for_capture("type").fg);
        assert_eq!(buf_cell.style.fg, theme.diag_hint.fg);
        assert_ne!(fn_cell.style.fg, struct_cell.style.fg);
        assert_ne!(struct_cell.style.fg, buf_cell.style.fg);

        // Selected row (row 1, y=4) uses float_selected.bg while preserving kind fg
        assert_eq!(struct_cell.style.bg, theme.float_selected.bg);
        assert_eq!(fn_cell.style.bg, theme.float_bg.bg);

        // Matched prefix characters in suggestion are bold + highlighted
        let match_x = (0..80u16)
            .find(|&x| {
                surface.cell_at(x, 3).unwrap().ch == 'm'
                    && surface.cell_at(x + 1, 3).unwrap().ch == 'y'
            })
            .expect("should find matched 'my' prefix");
        assert!(surface.cell_at(match_x, 3).unwrap().style.bold);
        assert_eq!(
            surface.cell_at(match_x, 3).unwrap().style.fg,
            theme.diag_info.fg
        );
    }

    #[test]
    fn primary_cursor_preserves_cell_style_while_secondary_cursors_paint_highlight() {
        let theme = Theme::gruvbox();
        let mut buf = Buffer::new(
            vee_core::BufferId(1),
            BufferKind::Scratch("test".into()),
            "hello world\n\n",
        );
        // Primary cursor on 'h' (col 0), secondary cursors on ' ' (col 5) and 'w' (col 6)
        buf.cursors = vee_core::CursorSet::from_cursors(
            vec![
                vee_core::Cursor::point(0),
                vee_core::Cursor::point(5),
                vee_core::Cursor::point(6),
            ],
            0,
        );

        let mut opts = ViewportOptions::default();
        opts.show_line_numbers = false;
        opts.show_signcolumn = false;
        opts.list_chars.enabled = true;

        let mut surface = Surface::new(30, 6);
        surface.clear(theme.normal);
        let pos = render_buffer(&mut surface, &buf, &theme, &opts)
            .expect("primary cursor position must be reported");
        assert_eq!(pos, (0, 0));

        // Primary cursor cell MUST keep its underlying style (never theme.cursor_primary)
        // so cell-inverting terminals like foot do not double-invert it to invisible.
        assert_eq!(surface.cell_at(0, 0).unwrap().style, theme.normal);
        assert_ne!(surface.cell_at(0, 0).unwrap().style, theme.cursor_primary);

        // Secondary multicursors remain software-highlighted with cursor_secondary
        assert_eq!(surface.cell_at(5, 0).unwrap().style, theme.cursor_secondary);
        assert_eq!(surface.cell_at(6, 0).unwrap().style, theme.cursor_secondary);

        // Empty-line primary cursor also preserves normal bg/fg
        buf.cursors =
            vee_core::CursorSet::single(vee_core::Cursor::point(buf.rope.line_to_char(1)));
        surface.clear(theme.normal);
        let eol_pos = render_buffer(&mut surface, &buf, &theme, &opts)
            .expect("empty-line cursor position must be reported");
        assert_eq!(eol_pos, (0, 1));
        assert_eq!(surface.cell_at(0, 1).unwrap().style, theme.normal);

        // Focused cursor popup also preserves float cell style instead of double-painting cursor_primary
        let popup_buf = Buffer::new(
            vee_core::BufferId(2),
            BufferKind::Scratch("Hover".into()),
            "fn demo()\n",
        );
        surface.clear(theme.normal);
        let popup_pos = render_cursor_popup(
            &mut surface,
            &popup_buf,
            "Hover",
            2,
            0,
            true,
            BorderStyle::Rounded,
            &theme,
            1,
        )
        .expect("focused popup must report cursor position");
        assert_eq!(
            surface.cell_at(popup_pos.0, popup_pos.1).unwrap().style,
            theme.float_bg
        );
        assert_ne!(
            surface.cell_at(popup_pos.0, popup_pos.1).unwrap().style,
            theme.cursor_primary
        );
    }

    #[test]
    fn diagnostic_ranges_render_colored_squiggly_undercurl() {
        let mut buf = Buffer::new(
            vee_core::BufferId(9),
            BufferKind::Scratch("diag.rs".into()),
            "let x = foo + bar;\n",
        );
        buf.diagnostics.push(vee_core::Diagnostic {
            line: 0,
            col: 4,
            end_line: 0,
            end_col: 5,
            severity: DiagnosticSeverity::Warning,
            message: "unused x".into(),
            source: None,
            code: None,
        });
        buf.diagnostics.push(vee_core::Diagnostic {
            line: 0,
            col: 8,
            end_line: 0,
            end_col: 11,
            severity: DiagnosticSeverity::Error,
            message: "undefined foo".into(),
            source: None,
            code: None,
        });
        buf.diagnostics.push(vee_core::Diagnostic {
            line: 0,
            col: 14,
            end_line: 0,
            end_col: 17,
            severity: DiagnosticSeverity::Hint,
            message: "suggestion".into(),
            source: None,
            code: None,
        });

        let theme = Theme::gruvbox();
        let mut opts = ViewportOptions::default();
        opts.show_line_numbers = false;
        opts.show_signcolumn = false;
        let mut surface = Surface::new(40, 4);
        surface.clear(theme.normal);
        render_buffer_in_rect(
            &mut surface,
            Rect {
                x: 0,
                y: 0,
                width: 40,
                height: 3,
            },
            &buf,
            &theme,
            &opts,
            true,
        );

        // `let ` (cols 0..4): no undercurl
        assert_eq!(surface.cell_at(0, 0).unwrap().style.undercurl_color, None);
        // `x` (col 4): warning undercurl
        assert_eq!(
            surface.cell_at(4, 0).unwrap().style.undercurl_color,
            Some(theme.diag_warn.fg)
        );
        // `foo` (cols 8..11): error undercurl
        for col in 8..11 {
            assert_eq!(
                surface.cell_at(col, 0).unwrap().style.undercurl_color,
                Some(theme.diag_error.fg)
            );
        }
        // `bar` (cols 14..17): hint/suggestion undercurl
        for col in 14..17 {
            assert_eq!(
                surface.cell_at(col, 0).unwrap().style.undercurl_color,
                Some(theme.diag_hint.fg)
            );
        }
    }

    #[test]
    fn cmp_overlay_shows_highlighted_thick_scrollbar_only_when_overflowing() {
        let theme = Theme::gruvbox();

        // 1. Few items (fits in popup): no thick scrollbar symbol `┃`
        let few_items: Vec<CompletionOverlayItem> = (0..4)
            .map(|i| CompletionOverlayItem {
                label: format!("item_{i}"),
                detail: String::new(),
                kind: CompletionKind::Variable,
            })
            .collect();
        let mut surface = Surface::new(80, 24);
        surface.clear(theme.normal);
        render_overlay(
            &mut surface,
            &Overlay::Completion {
                items: few_items,
                selected: 0,
                prefix: String::new(),
                anchor_x: 2,
                anchor_y: 2,
            },
            &theme,
        );
        let has_thumb_when_fits = (0..24)
            .flat_map(|y| (0..80).map(move |x| (x, y)))
            .any(|(x, y)| surface.cell_at(x, y).is_some_and(|c| c.ch == '┃'));
        assert!(
            !has_thumb_when_fits,
            "scrollbar must not appear when all items fit"
        );

        // 2. Many items (overflows 10 visible rows): thick `┃` thumb with distinct highlight color
        let many_items: Vec<CompletionOverlayItem> = (0..30)
            .map(|i| CompletionOverlayItem {
                label: format!("completion_entry_{i:02}"),
                detail: String::new(),
                kind: CompletionKind::Function,
            })
            .collect();

        // Selected at top (0)
        let mut s_top = Surface::new(80, 24);
        s_top.clear(theme.normal);
        render_overlay(
            &mut s_top,
            &Overlay::Completion {
                items: many_items.clone(),
                selected: 0,
                prefix: String::new(),
                anchor_x: 2,
                anchor_y: 2,
            },
            &theme,
        );
        let top_thumbs: Vec<(u16, u16, Style)> = (0..24)
            .flat_map(|y| (0..80).map(move |x| (x, y)))
            .filter_map(|(x, y)| {
                let c = s_top.cell_at(x, y)?;
                (c.ch == '┃').then_some((x, y, c.style))
            })
            .collect();
        assert!(
            !top_thumbs.is_empty(),
            "expected scrollbar thumb when overflowing"
        );
        assert_ne!(
            top_thumbs[0].2.fg, theme.float_border.fg,
            "scrollbar thumb color must differ from border color"
        );
        assert_eq!(top_thumbs[0].2.fg, theme.finder_title.fg);

        // Selected at bottom (29): thumb moves downward
        let mut s_bot = Surface::new(80, 24);
        s_bot.clear(theme.normal);
        render_overlay(
            &mut s_bot,
            &Overlay::Completion {
                items: many_items,
                selected: 29,
                prefix: String::new(),
                anchor_x: 2,
                anchor_y: 2,
            },
            &theme,
        );
        let bot_thumbs: Vec<u16> = (0..24)
            .flat_map(|y| (0..80).map(move |x| (x, y)))
            .filter_map(|(x, y)| (s_bot.cell_at(x, y)?.ch == '┃').then_some(y))
            .collect();
        assert!(!bot_thumbs.is_empty());
        assert!(
            bot_thumbs[0] > top_thumbs[0].1,
            "scrollbar thumb must move down when scrolling to bottom: top={}, bot={}",
            top_thumbs[0].1,
            bot_thumbs[0]
        );
    }

    #[test]
    fn virtual_text_respects_enabled_current_line_severity_and_source() {
        use vee_core::{Buffer, BufferId, BufferKind, Diagnostic, DiagnosticSeverity};

        let mut buf = Buffer::new(
            BufferId(1),
            BufferKind::Scratch("test".into()),
            "line zero\nline one\nline two\n",
        );
        buf.diagnostics = vec![
            Diagnostic {
                line: 0,
                col: 0,
                end_line: 0,
                end_col: 4,
                severity: DiagnosticSeverity::Info,
                message: "spell issue".into(),
                source: Some("vee-spell".into()),
                code: None,
            },
            Diagnostic {
                line: 1,
                col: 0,
                end_line: 1,
                end_col: 4,
                severity: DiagnosticSeverity::Error,
                message: "type error".into(),
                source: Some("rust-analyzer".into()),
                code: None,
            },
        ];
        // Cursor is on line 0.
        let theme = Theme::gruvbox();
        let row_text = |surface: &Surface, y: u16| -> String {
            (0..surface.width)
                .map(|x| surface.cell_at(x, y).map_or(' ', |c| c.ch))
                .collect()
        };

        // 1. Default: both lines show virtual text.
        let mut s = Surface::new(80, 6);
        let opts = ViewportOptions::default();
        render_buffer(&mut s, &buf, &theme, &opts);
        assert!(row_text(&s, 0).contains("■ spell issue"));
        assert!(row_text(&s, 1).contains("■ type error"));

        // 2. `current_line = true`: only cursor line (line 0) shows virtual text.
        let mut s_cur = Surface::new(80, 6);
        let mut opts_cur = ViewportOptions::default();
        opts_cur.virtual_text.current_line = true;
        render_buffer(&mut s_cur, &buf, &theme, &opts_cur);
        assert!(row_text(&s_cur, 0).contains("■ spell issue"));
        assert!(!row_text(&s_cur, 1).contains("type error"));

        // 3. `enabled = false`: no virtual text on either line.
        let mut s_off = Surface::new(80, 6);
        let mut opts_off = ViewportOptions::default();
        opts_off.virtual_text.enabled = false;
        render_buffer(&mut s_off, &buf, &theme, &opts_off);
        assert!(!row_text(&s_off, 0).contains("spell issue"));
        assert!(!row_text(&s_off, 1).contains("type error"));

        // 4. `min_severity = Warning` + `source = IfMany` + custom prefix:
        //    hides Info on line 0, shows Error with source on line 1.
        let mut s_sev = Surface::new(80, 6);
        let mut opts_sev = ViewportOptions::default();
        opts_sev.virtual_text.min_severity = Some(DiagnosticSeverity::Warning);
        opts_sev.virtual_text.source = VirtualTextSource::IfMany;
        opts_sev.virtual_text.prefix = "●".into();
        render_buffer(&mut s_sev, &buf, &theme, &opts_sev);
        assert!(!row_text(&s_sev, 0).contains("spell issue"));
        assert!(row_text(&s_sev, 1).contains("● rust-analyzer: type error"));
    }

    #[test]
    fn document_color_renders_virtual_background_foreground_and_preserves_cursor() {
        use vee_core::{Buffer, BufferId, BufferKind, Cursor, CursorSet, DocumentColor};

        let mut buf = Buffer::new(
            BufferId(1),
            BufferKind::Scratch("style.css".into()),
            "color: #ff0000;\nbg: #00ff00;\n",
        );
        buf.document_colors = vec![
            DocumentColor {
                line: 0,
                col: 7,
                end_line: 0,
                end_col: 14,
                r: 255,
                g: 0,
                b: 0,
                a: 255,
            },
            DocumentColor {
                line: 1,
                col: 4,
                end_line: 1,
                end_col: 11,
                r: 0,
                g: 255,
                b: 0,
                a: 255,
            },
        ];
        // Put primary cursor on '#' of `#ff0000` (col 7)
        buf.cursors = CursorSet::single(Cursor::point(7));

        let theme = Theme::default();
        let row_text = |s: &Surface, y: u16| -> String {
            (0..s.width)
                .map(|x| s.cell_at(x, y).unwrap().ch)
                .collect::<String>()
        };

        // 1. Default Virtual style renders `\u{f0c8} ` (` `, rounded Nerd Font square) right
        //    before `#ff0000` and shifts cursor onto `#`
        let mut s_virt = Surface::new(60, 5);
        let mut opts_virt = ViewportOptions::default();
        opts_virt.list_chars.enabled = false;
        let cursor_pos = render_buffer(&mut s_virt, &buf, &theme, &opts_virt)
            .expect("primary cursor should be visible");
        let r0 = row_text(&s_virt, 0);
        let r1 = row_text(&s_virt, 1);
        assert!(r0.contains("color: \u{f0c8} #ff0000;"), "row0: {r0:?}");
        assert!(r1.contains("bg: \u{f0c8} #00ff00;"), "row1: {r1:?}");

        let swatch_x = r0.chars().position(|c| c == '\u{f0c8}').unwrap() as u16;
        assert_eq!(
            s_virt.cell_at(swatch_x, 0).unwrap().style.fg,
            Color::Rgb { r: 255, g: 0, b: 0 }
        );
        // Hardware cursor lands directly on '#' (2 cells after swatch)
        assert_eq!(cursor_pos, (swatch_x + 2, 0));
        assert_eq!(s_virt.cell_at(cursor_pos.0, 0).unwrap().ch, '#');

        // 1b. Non-Nerd-Font fallback uses `■ `
        let mut s_fb = Surface::new(60, 5);
        let mut opts_fb = ViewportOptions::default();
        opts_fb.list_chars.enabled = false;
        opts_fb.nerd_font = false;
        render_buffer(&mut s_fb, &buf, &theme, &opts_fb);
        assert!(row_text(&s_fb, 0).contains("color: ■ #ff0000;"));

        // 2. Background style paints `#ff0000` cells without shifting text
        let mut s_bg = Surface::new(60, 5);
        let mut opts_bg = ViewportOptions::default();
        opts_bg.list_chars.enabled = false;
        opts_bg.document_color.style = DocumentColorStyle::Background;
        let bg_cursor = render_buffer(&mut s_bg, &buf, &theme, &opts_bg).unwrap();
        let bg_r0 = row_text(&s_bg, 0);
        assert!(bg_r0.contains("color: #ff0000;"), "row0: {bg_r0:?}");
        assert!(!bg_r0.contains('\u{f0c8}'));
        assert_eq!(
            s_bg.cell_at(bg_cursor.0, 0).unwrap().style.bg,
            Color::Rgb { r: 255, g: 0, b: 0 }
        );

        // 3. Foreground style paints `#00ff00` foreground
        let mut s_fg = Surface::new(60, 5);
        let mut opts_fg = ViewportOptions::default();
        opts_fg.document_color.style = DocumentColorStyle::Foreground;
        render_buffer(&mut s_fg, &buf, &theme, &opts_fg);
        let fg_r1 = row_text(&s_fg, 1);
        let hash1_x = fg_r1.chars().position(|c| c == '#').unwrap() as u16;
        assert_eq!(
            s_fg.cell_at(hash1_x, 1).unwrap().style.fg,
            Color::Rgb { r: 0, g: 255, b: 0 }
        );

        // 4. Disabled hides swatch completely
        let mut s_off = Surface::new(60, 5);
        let mut opts_off = ViewportOptions::default();
        opts_off.document_color.enabled = false;
        render_buffer(&mut s_off, &buf, &theme, &opts_off);
        assert!(!row_text(&s_off, 0).contains('\u{f0c8}'));

        // Buffer rope text is never mutated by virtual swatches
        assert_eq!(buf.text(), "color: #ff0000;\nbg: #00ff00;\n");
    }

    #[test]
    fn linked_gutter_supports_local_linked_and_relative_line_numbers_and_fallback_statusline() {
        use vee_core::{Buffer, BufferId, BufferKind, Cursor, CursorSet};

        let doc = "\u{1e}1\na1\na2\na3\n\u{1e}2\nb1\nb2";
        let mut buf = Buffer::new(BufferId(1), BufferKind::Linked, doc);
        // Place cursor on rope line 5 (`b1`, local line 1 of beta.py, col 1 -> 6:1:2).
        let pos = buf.rope.line_to_char(5) + 1;
        buf.cursors = CursorSet::single(Cursor::point(pos));

        let mut headers = HashMap::new();
        headers.insert(
            1,
            LinkedHeaderRow {
                id: 1,
                display_path: "alpha.rs".into(),
                line_count: 3,
                dirty: false,
                readonly: false,
            },
        );
        headers.insert(
            2,
            LinkedHeaderRow {
                id: 2,
                display_path: "beta.py".into(),
                line_count: 2,
                dirty: false,
                readonly: false,
            },
        );
        let ld = LinkedViewportData {
            headers,
            section_starts: vec![(0, 1), (4, 2)],
        };

        let theme = Theme::gruvbox();
        let gutter_nums = |opts: &ViewportOptions| -> Vec<String> {
            let mut s = Surface::new(60, 10);
            render_buffer(&mut s, &buf, &theme, opts);
            // Content rows are 1, 2, 3 (alpha) and 5, 6 (beta).
            [1u16, 2, 3, 5, 6]
                .into_iter()
                .map(|y| {
                    let row: String = (0..10)
                        .map(|x| s.cell_at(x, y).map_or(' ', |c| c.ch))
                        .collect();
                    row.split_whitespace().next().unwrap_or("").to_string()
                })
                .collect()
        };

        // 1. Default (`nu=true, rnu=false, lnu=false, lrnu=false`): per-file local numbers.
        let mut opts = ViewportOptions::default();
        opts.show_signcolumn = false;
        opts.show_line_numbers = true;
        opts.relative_line_numbers = false;
        opts.linked_line_numbers = false;
        opts.linked_relative_line_numbers = false;
        opts.linked = Some(ld.clone());
        assert_eq!(gutter_nums(&opts), vec!["1", "2", "3", "1", "2"]);

        // 2. `:set lnu`: whole-buffer 1-based line numbers (headers included).
        opts.linked_line_numbers = true;
        assert_eq!(gutter_nums(&opts), vec!["2", "3", "4", "6", "7"]);

        // 3. `:set lnu lrnu`: hybrid whole-buffer relative + whole-buffer line on cursor line.
        opts.linked_relative_line_numbers = true;
        assert_eq!(gutter_nums(&opts), vec!["4", "3", "2", "6", "1"]);

        // 4. `:set nolnu lrnu` with `nu=true`: whole-buffer relative + local line on cursor line.
        opts.linked_line_numbers = false;
        assert_eq!(gutter_nums(&opts), vec!["4", "3", "2", "1", "1"]);

        // 5. `:set nonu nolnu lrnu`: gutter still shown, `0` on cursor line, relative elsewhere.
        opts.show_line_numbers = false;
        assert_eq!(gutter_nums(&opts), vec!["4", "3", "2", "0", "1"]);

        // 6. `:set nonu lnu nolrnu`: gutter still shown, whole-buffer absolute numbers.
        opts.linked_relative_line_numbers = false;
        opts.linked_line_numbers = true;
        assert_eq!(gutter_nums(&opts), vec!["2", "3", "4", "6", "7"]);

        // 7. Non-linked buffer ignores `linked_line_numbers` & `linked_relative_line_numbers`.
        let normal_buf = Buffer::new(
            BufferId(2),
            BufferKind::Scratch("plain.txt".into()),
            "one\ntwo\nthree\n",
        );
        let mut normal_opts = ViewportOptions::default();
        normal_opts.show_signcolumn = false;
        normal_opts.show_line_numbers = false;
        normal_opts.relative_line_numbers = false;
        normal_opts.linked_line_numbers = true;
        normal_opts.linked_relative_line_numbers = true;
        let mut s_norm = Surface::new(40, 6);
        render_buffer(&mut s_norm, &normal_buf, &theme, &normal_opts);
        let first_row: String = (0..10)
            .map(|x| s_norm.cell_at(x, 0).map_or(' ', |c| c.ch))
            .collect();
        assert!(
            first_row.starts_with("one"),
            "non-linked buffer must stay unnumbered when show_line_numbers=false, got: {first_row:?}"
        );

        // 8. Fallback statusline (lualine disabled) also renders `<linked>:<current>:<position>`.
        let mut fb_opts = ViewportOptions::default();
        fb_opts.lualine.enabled = false;
        fb_opts.linked = Some(ld);
        let mut s_fb = Surface::new(80, 10);
        render_buffer(&mut s_fb, &buf, &theme, &fb_opts);
        let status_y = s_fb.height - 2;
        let status_row: String = (0..s_fb.width)
            .map(|x| s_fb.cell_at(x, status_y).map_or(' ', |c| c.ch))
            .collect();
        assert!(
            status_row.contains("6:1:2"),
            "expected fallback statusline to show 6:1:2, got: {status_row:?}"
        );
    }

    #[test]
    fn visual_selections_override_highlights_charwise_and_linewise() {
        let theme = Theme::gruvbox();
        let buf = Buffer::new(
            vee_core::BufferId(1),
            BufferKind::Scratch("sel.txt".into()),
            "alpha\nbeta\ngamma\n",
        );

        let mut opts = ViewportOptions::default();
        opts.show_signcolumn = false;
        opts.show_line_numbers = false;
        opts.list_chars.enabled = false;
        opts.is_visual = true;
        opts.visual_selections = Some(vec![(2, 7)]); // "pha\nbe"

        let mut s = Surface::new(20, 6);
        render_buffer(&mut s, &buf, &theme, &opts);

        let sel_bg = theme.selection.bg;
        // Row 0 ("alpha"): cols 0..2 unselected, cols 2..5 selected
        assert_ne!(s.cell_at(0, 0).unwrap().style.bg, sel_bg);
        assert_ne!(s.cell_at(1, 0).unwrap().style.bg, sel_bg);
        assert_eq!(s.cell_at(2, 0).unwrap().style.bg, sel_bg);
        assert_eq!(s.cell_at(4, 0).unwrap().style.bg, sel_bg);
        // Row 1 ("beta"): cols 0..2 ("be") selected, cols 2..4 ("ta") unselected
        assert_eq!(s.cell_at(0, 1).unwrap().style.bg, sel_bg);
        assert_eq!(s.cell_at(1, 1).unwrap().style.bg, sel_bg);
        assert_ne!(s.cell_at(2, 1).unwrap().style.bg, sel_bg);
        // Row 2 ("gamma"): unselected
        assert_ne!(s.cell_at(0, 2).unwrap().style.bg, sel_bg);

        // Linewise override highlights entire lines 1..=2
        opts.is_visual = false;
        opts.is_visual_line = true;
        opts.visual_selections = Some(vec![(6, 11)]);
        let mut s_line = Surface::new(20, 6);
        render_buffer(&mut s_line, &buf, &theme, &opts);
        assert_ne!(s_line.cell_at(0, 0).unwrap().style.bg, sel_bg);
        assert_eq!(s_line.cell_at(0, 1).unwrap().style.bg, sel_bg);
        assert_eq!(s_line.cell_at(3, 1).unwrap().style.bg, sel_bg);
        assert_eq!(s_line.cell_at(0, 2).unwrap().style.bg, sel_bg);
        assert_eq!(s_line.cell_at(4, 2).unwrap().style.bg, sel_bg);
    }

    #[test]
    fn substitute_previews_render_inline_replacements_highlighted() {
        let theme = Theme::gruvbox();
        let buf = Buffer::new(
            vee_core::BufferId(1),
            BufferKind::Scratch("sub.txt".into()),
            "let foo = foo + 1;\n",
        );

        let mut opts = ViewportOptions::default();
        opts.show_signcolumn = false;
        opts.show_line_numbers = false;
        opts.list_chars.enabled = false;
        // Replace both `foo` (4..7 and 10..13) with longer `barbaz`
        opts.substitute_previews = vec![
            SubstitutePreview {
                start_char: 4,
                end_char: 7,
                replacement: "barbaz".into(),
            },
            SubstitutePreview {
                start_char: 10,
                end_char: 13,
                replacement: "barbaz".into(),
            },
        ];

        let mut s = Surface::new(40, 5);
        render_buffer(&mut s, &buf, &theme, &opts);
        let row0: String = (0..24)
            .map(|x| s.cell_at(x, 0).map_or(' ', |c| c.ch))
            .collect();
        assert_eq!(row0, "let barbaz = barbaz + 1;");
        // Replacement cells use visual/incsearch highlight style; surrounding text does not
        assert_ne!(
            s.cell_at(0, 0).unwrap().style.bg,
            theme.statusline_mode_visual.bg
        );
        for x in 4..10 {
            assert_eq!(
                s.cell_at(x, 0).unwrap().style.bg,
                theme.statusline_mode_visual.bg,
                "first replacement cell at col {x} should be highlighted"
            );
        }
        assert_ne!(
            s.cell_at(11, 0).unwrap().style.bg,
            theme.statusline_mode_visual.bg
        );
        for x in 13..19 {
            assert_eq!(
                s.cell_at(x, 0).unwrap().style.bg,
                theme.statusline_mode_visual.bg,
                "second replacement cell at col {x} should be highlighted"
            );
        }

        // Empty replacement previews deletion in-place
        opts.substitute_previews = vec![SubstitutePreview {
            start_char: 4,
            end_char: 8,
            replacement: String::new(),
        }];
        let mut s_del = Surface::new(40, 5);
        render_buffer(&mut s_del, &buf, &theme, &opts);
        let row_del: String = (0..14)
            .map(|x| s_del.cell_at(x, 0).map_or(' ', |c| c.ch))
            .collect();
        assert_eq!(row_del, "let = foo + 1;");

        // Unfocused pane does not render substitute previews
        let mut s_unfocused = Surface::new(40, 5);
        s_unfocused.clear(theme.normal);
        render_buffer_in_rect(
            &mut s_unfocused,
            Rect::new(0, 0, 40, 3),
            &buf,
            &theme,
            &opts,
            false,
        );
        let row_unf: String = (0..18)
            .map(|x| s_unfocused.cell_at(x, 0).map_or(' ', |c| c.ch))
            .collect();
        assert_eq!(row_unf, "let foo = foo + 1;");
    }

    #[test]
    fn giant_single_line_renders_virtual_wrapped_and_unwrapped_windows() {
        let theme = Theme::gruvbox();
        let mut text = String::with_capacity(20_000);
        for i in 0..2_000 {
            text.push_str(&format!("{i:09} "));
        }
        let mut buf = Buffer::new(
            vee_core::BufferId(1),
            BufferKind::Scratch("huge.json".into()),
            &text,
        );
        // 1. Virtual wrapped window starting at virtual row 100 (char offset 100 * 40 = 4000)
        buf.scroll_line = 0;
        buf.scroll_sub_row = 100;
        let mut opts = ViewportOptions::default();
        opts.show_signcolumn = false;
        opts.show_line_numbers = false;
        opts.list_chars.enabled = false;
        opts.wrap = true;

        let mut s_wrap = Surface::new(40, 6);
        render_buffer(&mut s_wrap, &buf, &theme, &opts);
        let row0: String = (0..40)
            .map(|x| s_wrap.cell_at(x, 0).map_or(' ', |c| c.ch))
            .collect();
        assert_eq!(row0, &text[4000..4040]);
        let row1: String = (0..40)
            .map(|x| s_wrap.cell_at(x, 1).map_or(' ', |c| c.ch))
            .collect();
        assert_eq!(row1, &text[4040..4080]);

        // 2. Unwrapped horizontal scroll window starting at col 5000
        opts.wrap = false;
        buf.scroll_sub_row = 0;
        buf.scroll_col = 5000;
        let mut s_nowrap = Surface::new(40, 6);
        render_buffer(&mut s_nowrap, &buf, &theme, &opts);
        let row_nw: String = (0..40)
            .map(|x| s_nowrap.cell_at(x, 0).map_or(' ', |c| c.ch))
            .collect();
        assert_eq!(row_nw, &text[5000..5040]);
    }

    #[test]
    fn diff_lines_render_full_width_alpha_bg_with_syntax_fg_emphasis_and_selection() {
        let theme = Theme::gruvbox();
        let text = "@@ -1,2 +1,2 @@ fn main()\n-let x = \"old\";\n+let x = \"new\";\n context\n";
        let mut buf = Buffer::new(
            vee_core::BufferId(1),
            BufferKind::Scratch("diff".into()),
            text,
        );
        let l1 = buf.rope.line_to_byte(1);
        let l2 = buf.rope.line_to_byte(2);
        buf.diff_lines.insert(0, DiffLineKind::HunkHeader);
        buf.diff_lines.insert(1, DiffLineKind::Deleted);
        buf.diff_lines.insert(2, DiffLineKind::Added);
        buf.highlights = vec![
            HighlightSpan {
                start_byte: 0,
                end_byte: 15,
                capture: Cow::Borrowed("diff.hunk"),
            },
            HighlightSpan {
                start_byte: l1,
                end_byte: l1 + 1,
                capture: Cow::Borrowed("diff.minus"),
            },
            HighlightSpan {
                start_byte: l1 + 1,
                end_byte: l1 + 4,
                capture: Cow::Borrowed("keyword"),
            },
            HighlightSpan {
                start_byte: l1 + 9,
                end_byte: l1 + 14,
                capture: Cow::Borrowed("string"),
            },
            HighlightSpan {
                start_byte: l2,
                end_byte: l2 + 1,
                capture: Cow::Borrowed("diff.plus"),
            },
            HighlightSpan {
                start_byte: l2 + 1,
                end_byte: l2 + 4,
                capture: Cow::Borrowed("keyword"),
            },
            HighlightSpan {
                start_byte: l2 + 9,
                end_byte: l2 + 14,
                capture: Cow::Borrowed("string"),
            },
        ];
        buf.diff_emphasis = vec![
            vee_core::DiffEmphasisSpan {
                start_byte: l1 + 10,
                end_byte: l1 + 13,
                kind: DiffLineKind::Deleted,
            },
            vee_core::DiffEmphasisSpan {
                start_byte: l2 + 10,
                end_byte: l2 + 13,
                kind: DiffLineKind::Added,
            },
        ];

        let mut opts = ViewportOptions::default();
        opts.show_signcolumn = false;
        opts.show_line_numbers = false;
        opts.list_chars.enabled = false;

        let mut s = Surface::new(40, 8);
        render_buffer(&mut s, &buf, &theme, &opts);

        // Row 0 (`@@ ... @@`): hunk header alpha bg across full width (including trailing cells)
        assert_eq!(s.cell_at(0, 0).unwrap().style.bg, theme.diff_hunk_bg);
        assert_eq!(s.cell_at(39, 0).unwrap().style.bg, theme.diff_hunk_bg);

        // Row 1 (`-let x = "old";`): `-` has diff.minus fg on diff_delete_bg, `let` keeps keyword fg
        // on diff_delete_bg, `old` gets diff_delete_emphasis_bg + string fg, trailing cols get diff_delete_bg
        let c_minus = s.cell_at(0, 1).unwrap();
        assert_eq!(c_minus.ch, '-');
        assert_eq!(c_minus.style.fg, theme.style_for_capture("diff.minus").fg);
        assert_eq!(c_minus.style.bg, theme.diff_delete_bg);

        let c_del_kw = s.cell_at(1, 1).unwrap();
        assert_eq!(c_del_kw.ch, 'l');
        assert_eq!(c_del_kw.style.fg, theme.style_for_capture("keyword").fg);
        assert_eq!(c_del_kw.style.bg, theme.diff_delete_bg);

        let c_del_emph = s.cell_at(10, 1).unwrap();
        assert_eq!(c_del_emph.ch, 'o');
        assert_eq!(c_del_emph.style.fg, theme.style_for_capture("string").fg);
        assert_eq!(c_del_emph.style.bg, theme.diff_delete_emphasis_bg);
        assert_eq!(s.cell_at(39, 1).unwrap().style.bg, theme.diff_delete_bg);

        // Row 2 (`+let x = "new";`): `+` has diff.plus fg on diff_add_bg, `let` keeps keyword fg,
        // `new` gets diff_add_emphasis_bg + string fg, trailing cols get diff_add_bg
        let c_plus = s.cell_at(0, 2).unwrap();
        assert_eq!(c_plus.ch, '+');
        assert_eq!(c_plus.style.fg, theme.style_for_capture("diff.plus").fg);
        assert_eq!(c_plus.style.bg, theme.diff_add_bg);

        let c_add_kw = s.cell_at(1, 2).unwrap();
        assert_eq!(c_add_kw.style.fg, theme.style_for_capture("keyword").fg);
        assert_eq!(c_add_kw.style.bg, theme.diff_add_bg);

        let c_add_emph = s.cell_at(10, 2).unwrap();
        assert_eq!(c_add_emph.ch, 'n');
        assert_eq!(c_add_emph.style.fg, theme.style_for_capture("string").fg);
        assert_eq!(c_add_emph.style.bg, theme.diff_add_emphasis_bg);
        assert_eq!(s.cell_at(39, 2).unwrap().style.bg, theme.diff_add_bg);

        // Row 3 (context line): keeps normal background
        assert_eq!(s.cell_at(0, 3).unwrap().style.bg, theme.normal.bg);
        assert_eq!(s.cell_at(39, 3).unwrap().style.bg, theme.normal.bg);

        // Visual-Line selection overrides diff alpha background (including trailing fill)
        opts.is_visual_line = true;
        opts.visual_selections = Some(vec![(
            buf.rope.line_to_char(2),
            buf.rope.line_to_char(2) + 5,
        )]);
        let mut s_sel = Surface::new(40, 8);
        render_buffer(&mut s_sel, &buf, &theme, &opts);
        assert_eq!(s_sel.cell_at(0, 2).unwrap().style.bg, theme.selection.bg);
        assert_eq!(s_sel.cell_at(10, 2).unwrap().style.bg, theme.selection.bg);
        assert_eq!(s_sel.cell_at(39, 2).unwrap().style.bg, theme.selection.bg);

        // Cursor popup (GitHunkPreview) also renders full-width diff alpha bg + emphasis + syntax fg
        let mut s_pop = Surface::new(44, 12);
        let _ = render_cursor_popup(
            &mut s_pop,
            &buf,
            "Git Hunk Preview",
            2,
            0,
            false,
            BorderStyle::Rounded,
            &theme,
            2,
        );
        // Popup anchors below y=0 -> box starts at y=1, inner text starts at y=2 (row 0=hunk, 1=del, 2=add)
        let inner_y = 2u16;
        let inner_x = 3u16;
        assert_eq!(
            s_pop.cell_at(inner_x, inner_y).unwrap().style.bg,
            theme.diff_hunk_bg
        );
        assert_eq!(
            s_pop.cell_at(inner_x + 1, inner_y + 1).unwrap().style.bg,
            theme.diff_delete_bg
        );
        assert_eq!(
            s_pop.cell_at(inner_x + 1, inner_y + 1).unwrap().style.fg,
            theme.style_for_capture("keyword").fg
        );
        assert_eq!(
            s_pop.cell_at(inner_x + 10, inner_y + 1).unwrap().style.bg,
            theme.diff_delete_emphasis_bg
        );
        assert_eq!(
            s_pop.cell_at(inner_x + 10, inner_y + 2).unwrap().style.bg,
            theme.diff_add_emphasis_bg
        );
    }

    #[test]
    fn wrapped_diff_line_paints_alpha_bg_across_all_continuation_rows() {
        let theme = Theme::gruvbox();
        let text = "+alpha beta gamma delta epsilon\n";
        let mut buf = Buffer::new(
            vee_core::BufferId(1),
            BufferKind::Scratch("wrap_diff".into()),
            text,
        );
        buf.diff_lines.insert(0, DiffLineKind::Added);

        let mut opts = ViewportOptions::default();
        opts.show_signcolumn = false;
        opts.show_line_numbers = false;
        opts.list_chars.enabled = false;
        opts.wrap = true;

        let mut s = Surface::new(15, 6);
        render_buffer(&mut s, &buf, &theme, &opts);
        // Line wraps across multiple rows; both row 0 and wrapped continuation rows are fully tinted
        for row in 0..3 {
            assert_eq!(s.cell_at(0, row).unwrap().style.bg, theme.diff_add_bg);
            assert_eq!(s.cell_at(14, row).unwrap().style.bg, theme.diff_add_bg);
        }
    }
}
