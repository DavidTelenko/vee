use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;

use similar::{ChangeTag, TextDiff};
use vee_core::{DiffEmphasisSpan, DiffLineKind, HighlightSpan, detect_language_from_path};

/// Maximum single diff line byte length eligible for Tree-sitter syntax injection.
const MAX_DIFF_SYNTAX_LINE_BYTES: usize = 4_096;
/// Maximum reconstructed hunk byte length eligible for Tree-sitter syntax injection.
const MAX_DIFF_SYNTAX_HUNK_BYTES: usize = 128 * 1024;
/// Total syntax-highlighting byte budget per diff buffer to keep huge diffs instantaneous.
const MAX_DIFF_SYNTAX_TOTAL_BYTES: usize = 512 * 1024;
/// Maximum single line byte length eligible for intraline word-diff emphasis.
const MAX_EMPHASIS_LINE_BYTES: usize = 1_024;
/// Maximum lines in a paired delete/add block eligible for multi-line word-diff emphasis.
const MAX_EMPHASIS_BLOCK_LINES: usize = 64;
/// Maximum bytes in a paired delete/add block eligible for multi-line word-diff emphasis.
const MAX_EMPHASIS_BLOCK_BYTES: usize = 8 * 1024;
/// Minimum similarity ratio (`0.0..=1.0`) required before painting intraline word emphasis.
const MIN_EMPHASIS_SIMILARITY: f32 = 0.25;

/// Complete highlighting output for a git buffer containing unified diff sections.
#[derive(Debug, Clone, Default)]
pub struct DiffHighlightResult {
    /// Sorted, strictly non-overlapping foreground/syntax highlight spans (including `+`/`-`
    /// markers, hunk/file headers, fugitive status captures, and injected language tokens).
    pub spans: Vec<HighlightSpan>,
    /// 0-based line index -> full-width diff background tint (`Added`, `Deleted`, `HunkHeader`).
    pub diff_lines: HashMap<usize, DiffLineKind>,
    /// Sorted, non-overlapping byte ranges for stronger intraline word-diff emphasis.
    pub diff_emphasis: Vec<DiffEmphasisSpan>,
}

impl DiffHighlightResult {
    fn finalize(mut self) -> Self {
        normalize_highlight_spans(&mut self.spans);
        normalize_emphasis_spans(&mut self.diff_emphasis);
        self
    }
}

#[inline]
fn push_span(spans: &mut Vec<HighlightSpan>, start: usize, end: usize, capture: &'static str) {
    if start < end {
        spans.push(HighlightSpan {
            start_byte: start,
            end_byte: end,
            capture: Cow::Borrowed(capture),
        });
    }
}

fn normalize_highlight_spans(spans: &mut Vec<HighlightSpan>) {
    if spans.len() <= 1 {
        return;
    }
    spans.sort_by_key(|s| (s.start_byte, s.end_byte));
    let mut out: Vec<HighlightSpan> = Vec::with_capacity(spans.len());
    for mut sp in spans.drain(..) {
        if sp.start_byte >= sp.end_byte {
            continue;
        }
        if let Some(prev) = out.last()
            && sp.start_byte < prev.end_byte
        {
            sp.start_byte = prev.end_byte;
            if sp.start_byte >= sp.end_byte {
                continue;
            }
        }
        out.push(sp);
    }
    *spans = out;
}

fn normalize_emphasis_spans(spans: &mut Vec<DiffEmphasisSpan>) {
    if spans.len() <= 1 {
        return;
    }
    spans.sort_by_key(|s| (s.start_byte, s.end_byte));
    let mut out: Vec<DiffEmphasisSpan> = Vec::with_capacity(spans.len());
    for mut sp in spans.drain(..) {
        if sp.start_byte >= sp.end_byte {
            continue;
        }
        if let Some(prev) = out.last_mut() {
            if sp.kind == prev.kind && sp.start_byte <= prev.end_byte {
                prev.end_byte = prev.end_byte.max(sp.end_byte);
                continue;
            }
            if sp.start_byte < prev.end_byte {
                sp.start_byte = prev.end_byte;
                if sp.start_byte >= sp.end_byte {
                    continue;
                }
            }
        }
        out.push(sp);
    }
    *spans = out;
}

fn is_hex_hash(s: &str) -> bool {
    s.len() >= 4 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_status_modifier(line: &str) -> Option<usize> {
    let b = line.as_bytes();
    if b.len() >= 2
        && b[1] == b' '
        && matches!(b[0], b'M' | b'A' | b'D' | b'R' | b'C' | b'U' | b'?' | b'T')
    {
        return Some(1);
    }
    if b.len() >= 3
        && b[2] == b' '
        && matches!(b[0], b'M' | b'A' | b'D' | b'R' | b'C' | b'U' | b'?' | b'T')
        && matches!(b[1], b'M' | b'A' | b'D' | b'R' | b'C' | b'U' | b'?' | b'T')
    {
        return Some(2);
    }
    None
}

/// Unquotes a git C-quoted path (e.g. `"b/my file.rs"`).
fn unquote_diff_path(raw: &str) -> Cow<'_, str> {
    let trimmed = raw.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        let inner = &trimmed[1..trimmed.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some('t') => out.push('\t'),
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some(other) => out.push(other),
                    None => break,
                }
            } else {
                out.push(ch);
            }
        }
        Cow::Owned(out)
    } else {
        Cow::Borrowed(trimmed)
    }
}

/// Strips standard git diff path prefixes (`a/`, `b/`, `i/`, `w/`, `c/`, `o/`).
fn strip_git_diff_prefix(path: &str) -> &str {
    let b = path.as_bytes();
    if b.len() >= 2 && b[1] == b'/' && matches!(b[0], b'a' | b'b' | b'i' | b'w' | b'c' | b'o') {
        &path[2..]
    } else {
        path
    }
}

/// Detects a canonical Tree-sitter language ID from a git diff header path token
/// (e.g. `b/crates/vee-ui/src/theme.rs`, `"a/my file.ts"`, `/dev/null`).
fn detect_lang_from_diff_path(raw: &str) -> Option<&'static str> {
    let before_tab = raw.split('\t').next().unwrap_or(raw).trim();
    if before_tab.is_empty() || before_tab == "/dev/null" {
        return None;
    }
    let unquoted = unquote_diff_path(before_tab);
    if unquoted.is_empty() || unquoted == "/dev/null" {
        return None;
    }
    let clean = strip_git_diff_prefix(&unquoted);
    detect_language_from_path(Path::new(clean))
}

/// Extracts the target file's language from a `diff --git`, `diff --cc`, or `diff --combined` line.
fn detect_lang_from_diff_git_header(line: &str) -> Option<&'static str> {
    if let Some(rest) = line
        .strip_prefix("diff --cc ")
        .or_else(|| line.strip_prefix("diff --combined "))
    {
        return detect_lang_from_diff_path(rest);
    }
    let rest = line.strip_prefix("diff --git ")?.trim();
    if rest.ends_with('"') {
        // Find the opening quote of the second path token (`... "b/path with spaces.rs"`).
        let bytes = rest.as_bytes();
        let mut i = bytes.len().saturating_sub(2);
        while i > 0 {
            if bytes[i] == b'"' && bytes[i - 1] != b'\\' {
                return detect_lang_from_diff_path(&rest[i..]);
            }
            i -= 1;
        }
    }
    if let Some(pos) = rest.rfind(" b/") {
        return detect_lang_from_diff_path(&rest[pos + 1..]);
    }
    let last_tok = rest.rsplit_once(' ').map_or(rest, |(_, rhs)| rhs);
    detect_lang_from_diff_path(last_tok)
}

/// Extracts the file's language from a fugitive status row (`M path`, `R old -> new`, `? .env`).
fn detect_lang_from_status_line(line: &str, mod_len: usize) -> Option<&'static str> {
    let rest = line[mod_len..].trim();
    let target = rest
        .split_once(" -> ")
        .map_or(rest, |(_, new_path)| new_path.trim());
    detect_lang_from_diff_path(target)
}

/// Returns the diff marker prefix width for a hunk header (`@@ ` -> 1, `@@@ ` -> 2).
fn hunk_prefix_len(line: &str) -> Option<usize> {
    if !line.starts_with("@@") {
        return None;
    }
    let ats = line.bytes().take_while(|&b| b == b'@').count();
    if ats >= 2 && line.as_bytes().get(ats) == Some(&b' ') {
        Some((ats - 1).clamp(1, 4))
    } else {
        None
    }
}

/// Highlights a hunk header line (`@@ -a,b +c,d @@ optional context`) and records `HunkHeader` bg.
fn emit_hunk_header(
    line: &str,
    line_start: usize,
    line_idx: usize,
    result: &mut DiffHighlightResult,
) {
    result.diff_lines.insert(line_idx, DiffLineKind::HunkHeader);
    let ats = line.bytes().take_while(|&b| b == b'@').count();
    let close_pat = if ats >= 3 { " @@@" } else { " @@" };
    if ats < line.len()
        && let Some(end_markers) = line[ats..].find(close_pat)
    {
        let hunk_end = ats + end_markers + close_pat.len();
        push_span(
            &mut result.spans,
            line_start,
            line_start + hunk_end,
            "diff.hunk",
        );
        if hunk_end < line.len() {
            push_span(
                &mut result.spans,
                line_start + hunk_end,
                line_start + line.len(),
                "comment",
            );
        }
    } else {
        push_span(
            &mut result.spans,
            line_start,
            line_start + line.len(),
            "diff.hunk",
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HunkLineKind {
    Context,
    Added,
    Deleted,
}

struct HunkLine<'a> {
    kind: HunkLineKind,
    content_start_byte: usize,
    content: &'a str,
}

struct VirtualLineMap {
    v_start: usize,
    v_end: usize,
    real_start: usize,
    include: bool,
}

/// Collects lines belonging to a single diff hunk so we can:
/// 1. Reconstruct syntactically valid old-side (`Context + Deleted`) and new-side (`Context + Added`)
///    source snippets and project Tree-sitter syntax highlights back onto the diff buffer bytes.
/// 2. Compute GitHub-style intraline word-diff emphasis spans on paired `-` / `+` runs.
struct DiffHunkCollector<'a> {
    active: bool,
    prefix_len: usize,
    lines: Vec<HunkLine<'a>>,
    syntax_bytes_used: usize,
}

impl<'a> DiffHunkCollector<'a> {
    fn new() -> Self {
        Self {
            active: false,
            prefix_len: 1,
            lines: Vec::new(),
            syntax_bytes_used: 0,
        }
    }

    fn begin_hunk(&mut self, prefix_len: usize) {
        self.active = true;
        self.prefix_len = prefix_len;
        self.lines.clear();
    }

    /// Attempts to consume `line` as a hunk body line.
    /// Returns `true` if the line was consumed, or `false` if it does not belong to the hunk.
    fn try_push_line(
        &mut self,
        line: &'a str,
        line_start: usize,
        line_idx: usize,
        allow_bare_empty_context: bool,
        result: &mut DiffHighlightResult,
    ) -> bool {
        if line.starts_with("\\ No newline") {
            push_span(
                &mut result.spans,
                line_start,
                line_start + line.len(),
                "comment",
            );
            return true;
        }
        if self.prefix_len == 1 {
            if let Some(first) = line.as_bytes().first().copied() {
                match first {
                    b'+' => {
                        result.diff_lines.insert(line_idx, DiffLineKind::Added);
                        push_span(&mut result.spans, line_start, line_start + 1, "diff.plus");
                        self.lines.push(HunkLine {
                            kind: HunkLineKind::Added,
                            content_start_byte: line_start + 1,
                            content: &line[1..],
                        });
                        return true;
                    }
                    b'-' => {
                        result.diff_lines.insert(line_idx, DiffLineKind::Deleted);
                        push_span(&mut result.spans, line_start, line_start + 1, "diff.minus");
                        self.lines.push(HunkLine {
                            kind: HunkLineKind::Deleted,
                            content_start_byte: line_start + 1,
                            content: &line[1..],
                        });
                        return true;
                    }
                    b' ' => {
                        self.lines.push(HunkLine {
                            kind: HunkLineKind::Context,
                            content_start_byte: line_start + 1,
                            content: &line[1..],
                        });
                        return true;
                    }
                    _ => return false,
                }
            } else if allow_bare_empty_context {
                self.lines.push(HunkLine {
                    kind: HunkLineKind::Context,
                    content_start_byte: line_start,
                    content: "",
                });
                return true;
            }
            return false;
        }

        // Combined diff hunk (`prefix_len >= 2`, e.g. `++`, `--`, ` +`, `+ `, `  `).
        let bytes = line.as_bytes();
        if bytes.len() < self.prefix_len {
            if line.is_empty() && allow_bare_empty_context {
                self.lines.push(HunkLine {
                    kind: HunkLineKind::Context,
                    content_start_byte: line_start,
                    content: "",
                });
                return true;
            }
            return false;
        }
        let prefix = &bytes[..self.prefix_len];
        if !prefix.iter().all(|b| matches!(b, b'+' | b'-' | b' ')) {
            return false;
        }
        let has_plus = prefix.contains(&b'+');
        let has_minus = prefix.contains(&b'-');
        let (kind, marker_cap) = match (has_plus, has_minus) {
            (true, false) => {
                result.diff_lines.insert(line_idx, DiffLineKind::Added);
                (HunkLineKind::Added, Some("diff.plus"))
            }
            (false, true) => {
                result.diff_lines.insert(line_idx, DiffLineKind::Deleted);
                (HunkLineKind::Deleted, Some("diff.minus"))
            }
            (true, true) => {
                result.diff_lines.insert(line_idx, DiffLineKind::Added);
                (HunkLineKind::Added, Some("diff.delta"))
            }
            (false, false) => (HunkLineKind::Context, None),
        };
        if let Some(cap) = marker_cap {
            push_span(
                &mut result.spans,
                line_start,
                line_start + self.prefix_len,
                cap,
            );
        }
        self.lines.push(HunkLine {
            kind,
            content_start_byte: line_start + self.prefix_len,
            content: &line[self.prefix_len..],
        });
        true
    }

    fn flush<F>(
        &mut self,
        lang: Option<&str>,
        highlight_lang: &mut F,
        result: &mut DiffHighlightResult,
    ) where
        F: FnMut(&str, &str) -> Vec<HighlightSpan>,
    {
        if self.lines.is_empty() {
            self.active = false;
            return;
        }

        // 1. Target-language Tree-sitter syntax highlighting for old/new reconstructed sides.
        if let Some(lang_name) = lang
            && self.syntax_bytes_used < MAX_DIFF_SYNTAX_TOTAL_BYTES
        {
            self.highlight_hunk_syntax(lang_name, highlight_lang, &mut result.spans);
        }

        // 2. GitHub-style intraline word-diff emphasis on paired `-` / `+` runs.
        compute_hunk_intraline_emphasis(&self.lines, &mut result.diff_emphasis);

        self.lines.clear();
        self.active = false;
    }

    fn highlight_hunk_syntax<F>(
        &mut self,
        lang: &str,
        highlight_lang: &mut F,
        out_spans: &mut Vec<HighlightSpan>,
    ) where
        F: FnMut(&str, &str) -> Vec<HighlightSpan>,
    {
        let total_content_bytes: usize = self.lines.iter().map(|l| l.content.len() + 1).sum();
        if total_content_bytes == 0
            || total_content_bytes > MAX_DIFF_SYNTAX_HUNK_BYTES
            || self
                .lines
                .iter()
                .any(|l| l.content.len() > MAX_DIFF_SYNTAX_LINE_BYTES)
        {
            return;
        }

        let has_added = self.lines.iter().any(|l| l.kind == HunkLineKind::Added);
        let has_deleted = self.lines.iter().any(|l| l.kind == HunkLineKind::Deleted);

        // Optimize pure-addition and pure-deletion hunks to a single parse.
        if !has_deleted {
            self.syntax_bytes_used += total_content_bytes;
            self.parse_and_project_side(
                lang,
                |k| k != HunkLineKind::Deleted,
                |_| true,
                highlight_lang,
                out_spans,
            );
        } else if !has_added {
            self.syntax_bytes_used += total_content_bytes;
            self.parse_and_project_side(
                lang,
                |k| k != HunkLineKind::Added,
                |_| true,
                highlight_lang,
                out_spans,
            );
        } else {
            self.syntax_bytes_used += total_content_bytes;
            // New side: Context + Added (emit spans for both Context and Added)
            self.parse_and_project_side(
                lang,
                |k| k != HunkLineKind::Deleted,
                |_| true,
                highlight_lang,
                out_spans,
            );
            // Old side: Context + Deleted (emit spans only for Deleted; Context already highlighted)
            self.parse_and_project_side(
                lang,
                |k| k != HunkLineKind::Added,
                |k| k == HunkLineKind::Deleted,
                highlight_lang,
                out_spans,
            );
        }
    }

    fn parse_and_project_side<F, P, I>(
        &self,
        lang: &str,
        keep_line: P,
        emit_line: I,
        highlight_lang: &mut F,
        out_spans: &mut Vec<HighlightSpan>,
    ) where
        F: FnMut(&str, &str) -> Vec<HighlightSpan>,
        P: Fn(HunkLineKind) -> bool,
        I: Fn(HunkLineKind) -> bool,
    {
        let mut src = String::new();
        let mut map: Vec<VirtualLineMap> = Vec::with_capacity(self.lines.len());
        let mut any_emitted = false;

        for l in &self.lines {
            if !keep_line(l.kind) {
                continue;
            }
            let v_start = src.len();
            src.push_str(l.content);
            let v_end = src.len();
            src.push('\n');
            let include = emit_line(l.kind) && v_start < v_end;
            if include {
                any_emitted = true;
            }
            map.push(VirtualLineMap {
                v_start,
                v_end,
                real_start: l.content_start_byte,
                include,
            });
        }

        if !any_emitted || src.is_empty() {
            return;
        }

        let raw_spans = highlight_lang(lang, &src);
        for sp in raw_spans {
            if sp.start_byte >= sp.end_byte {
                continue;
            }
            let mut idx = map.partition_point(|m| m.v_end <= sp.start_byte);
            while idx < map.len() && map[idx].v_start < sp.end_byte {
                let m = &map[idx];
                if m.include {
                    let seg_s = sp.start_byte.max(m.v_start);
                    let seg_e = sp.end_byte.min(m.v_end);
                    if seg_s < seg_e {
                        out_spans.push(HighlightSpan {
                            start_byte: m.real_start + (seg_s - m.v_start),
                            end_byte: m.real_start + (seg_e - m.v_start),
                            capture: sp.capture.clone(),
                        });
                    }
                }
                idx += 1;
            }
        }
    }
}

/// Splits a source string into word/identifier, whitespace, and punctuation slices so
/// intraline diff emphasis highlights exact changed tokens (e.g. `hello` -> `world` inside
/// `"hello";` -> `"world";` or `bar` -> `baz` inside `foo(bar)` -> `foo(baz)`).
fn tokenize_diff_words(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut chars = s.char_indices().peekable();
    while let Some((start, ch)) = chars.next() {
        let end = if ch == '\n' {
            start + 1
        } else if ch.is_alphanumeric() || ch == '_' {
            let mut e = start + ch.len_utf8();
            while let Some(&(i, next)) = chars.peek() {
                if next.is_alphanumeric() || next == '_' {
                    e = i + next.len_utf8();
                    chars.next();
                } else {
                    break;
                }
            }
            e
        } else if ch.is_whitespace() {
            let mut e = start + ch.len_utf8();
            while let Some(&(i, next)) = chars.peek() {
                if next.is_whitespace() && next != '\n' {
                    e = i + next.len_utf8();
                    chars.next();
                } else {
                    break;
                }
            }
            e
        } else {
            start + ch.len_utf8()
        };
        out.push(&s[start..end]);
    }
    out
}

/// Computes GitHub-style intraline word-diff emphasis spans for paired consecutive
/// deleted (`-`) and added (`+`) line runs inside a hunk.
fn compute_hunk_intraline_emphasis(lines: &[HunkLine<'_>], out: &mut Vec<DiffEmphasisSpan>) {
    let mut i = 0usize;
    while i < lines.len() {
        if lines[i].kind != HunkLineKind::Deleted {
            i += 1;
            continue;
        }
        let del_start = i;
        while i < lines.len() && lines[i].kind == HunkLineKind::Deleted {
            i += 1;
        }
        let del_end = i;
        let add_start = i;
        while i < lines.len() && lines[i].kind == HunkLineKind::Added {
            i += 1;
        }
        let add_end = i;

        let del_slice = &lines[del_start..del_end];
        let add_slice = &lines[add_start..add_end];
        if del_slice.is_empty() || add_slice.is_empty() {
            continue;
        }

        if del_slice.len() == add_slice.len() {
            // 1-to-1 paired lines: evaluate each pair independently so an unrelated rewritten line
            // does not suppress crisp word-level emphasis on neighboring modified lines.
            for (d, a) in del_slice.iter().zip(add_slice.iter()) {
                if d.content.len() > MAX_EMPHASIS_LINE_BYTES
                    || a.content.len() > MAX_EMPHASIS_LINE_BYTES
                {
                    continue;
                }
                let old_toks = tokenize_diff_words(d.content);
                let new_toks = tokenize_diff_words(a.content);
                let diff = TextDiff::from_slices(&old_toks, &new_toks);
                if diff.ratio() < MIN_EMPHASIS_SIMILARITY {
                    continue;
                }
                let mut old_off = 0usize;
                let mut new_off = 0usize;
                for change in diff.iter_all_changes() {
                    let len = change.value().len();
                    match change.tag() {
                        ChangeTag::Equal => {
                            old_off += len;
                            new_off += len;
                        }
                        ChangeTag::Delete => {
                            if len > 0 {
                                out.push(DiffEmphasisSpan {
                                    start_byte: d.content_start_byte + old_off,
                                    end_byte: d.content_start_byte + old_off + len,
                                    kind: DiffLineKind::Deleted,
                                });
                            }
                            old_off += len;
                        }
                        ChangeTag::Insert => {
                            if len > 0 {
                                out.push(DiffEmphasisSpan {
                                    start_byte: a.content_start_byte + new_off,
                                    end_byte: a.content_start_byte + new_off + len,
                                    kind: DiffLineKind::Added,
                                });
                            }
                            new_off += len;
                        }
                    }
                }
            }
        } else if del_slice.len() + add_slice.len() <= MAX_EMPHASIS_BLOCK_LINES {
            // Unbalanced block (e.g. 1 line split into 2, or 2 merged into 1): block token-diff.
            let old_bytes: usize = del_slice.iter().map(|l| l.content.len() + 1).sum();
            let new_bytes: usize = add_slice.iter().map(|l| l.content.len() + 1).sum();
            if old_bytes + new_bytes > MAX_EMPHASIS_BLOCK_BYTES
                || del_slice
                    .iter()
                    .chain(add_slice.iter())
                    .any(|l| l.content.len() > MAX_EMPHASIS_LINE_BYTES)
            {
                continue;
            }
            let (old_src, old_map) = join_lines_with_map(del_slice);
            let (new_src, new_map) = join_lines_with_map(add_slice);
            let old_toks = tokenize_diff_words(&old_src);
            let new_toks = tokenize_diff_words(&new_src);
            let diff = TextDiff::from_slices(&old_toks, &new_toks);
            if diff.ratio() < MIN_EMPHASIS_SIMILARITY {
                continue;
            }
            let mut old_off = 0usize;
            let mut new_off = 0usize;
            for change in diff.iter_all_changes() {
                let len = change.value().len();
                match change.tag() {
                    ChangeTag::Equal => {
                        old_off += len;
                        new_off += len;
                    }
                    ChangeTag::Delete => {
                        project_emphasis_range(
                            old_off,
                            old_off + len,
                            &old_map,
                            DiffLineKind::Deleted,
                            out,
                        );
                        old_off += len;
                    }
                    ChangeTag::Insert => {
                        project_emphasis_range(
                            new_off,
                            new_off + len,
                            &new_map,
                            DiffLineKind::Added,
                            out,
                        );
                        new_off += len;
                    }
                }
            }
        }
    }
}

fn join_lines_with_map(lines: &[HunkLine<'_>]) -> (String, Vec<VirtualLineMap>) {
    let mut src = String::new();
    let mut map = Vec::with_capacity(lines.len());
    for (idx, l) in lines.iter().enumerate() {
        if idx > 0 {
            src.push('\n');
        }
        let v_start = src.len();
        src.push_str(l.content);
        let v_end = src.len();
        map.push(VirtualLineMap {
            v_start,
            v_end,
            real_start: l.content_start_byte,
            include: true,
        });
    }
    (src, map)
}

fn project_emphasis_range(
    start: usize,
    end: usize,
    map: &[VirtualLineMap],
    kind: DiffLineKind,
    out: &mut Vec<DiffEmphasisSpan>,
) {
    if start >= end {
        return;
    }
    let mut idx = map.partition_point(|m| m.v_end <= start);
    while idx < map.len() && map[idx].v_start < end {
        let m = &map[idx];
        let seg_s = start.max(m.v_start);
        let seg_e = end.min(m.v_end);
        if seg_s < seg_e {
            out.push(DiffEmphasisSpan {
                start_byte: m.real_start + (seg_s - m.v_start),
                end_byte: m.real_start + (seg_e - m.v_start),
                kind,
            });
        }
        idx += 1;
    }
}

/// Parses a fugitive section heading like `Unstaged (3)` or `Unpushed to origin/main (2+)`.
/// Returns `(title_end, count_start, count_end)` relative to the line.
fn parse_section_heading(line: &str) -> Option<(usize, usize, usize)> {
    if !line.ends_with(')') {
        return None;
    }
    let open = line.rfind(" (")?;
    let inside = &line[open + 2..line.len() - 1];
    if inside.is_empty() {
        return None;
    }
    let digits = inside.strip_suffix('+').unwrap_or(inside);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let first = line.as_bytes().first().copied()?;
    if !first.is_ascii_uppercase() {
        return None;
    }
    Some((open, open + 2, line.len() - 1))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActiveSection {
    None,
    Untracked,
    Unstaged,
    Staged,
    Other,
}

/// Highlights a `vim-fugitive` status buffer following `syntax/fugitive.vim`.
pub fn highlight_fugitive_status(text: &str) -> Vec<HighlightSpan> {
    highlight_fugitive_status_with_syntax(text, |_, _| Vec::new()).spans
}

/// Highlights a `vim-fugitive` status buffer with GitHub-style syntax highlighting,
/// alpha-tinted diff line backgrounds, and intraline word emphasis on expanded inline hunks.
pub fn highlight_fugitive_status_with_syntax<F>(
    text: &str,
    mut highlight_lang: F,
) -> DiffHighlightResult
where
    F: FnMut(&str, &str) -> Vec<HighlightSpan>,
{
    let mut result = DiffHighlightResult::default();
    let mut offset = 0usize;
    let mut section = ActiveSection::None;
    let mut current_lang: Option<&'static str> = None;
    let mut hunk = DiffHunkCollector::new();

    for (line_idx, raw_line) in text.split_inclusive('\n').enumerate() {
        let line = raw_line.trim_end_matches(['\n', '\r']);
        let line_start = offset;
        offset += raw_line.len();

        if line.is_empty() {
            hunk.flush(current_lang, &mut highlight_lang, &mut result);
            section = ActiveSection::None;
            current_lang = None;
            continue;
        }

        // Inline diff hunk headers (`@@ ... @@` / `@@@ ... @@@`)
        if let Some(plen) = hunk_prefix_len(line) {
            hunk.flush(current_lang, &mut highlight_lang, &mut result);
            emit_hunk_header(line, line_start, line_idx, &mut result);
            hunk.begin_hunk(plen);
            continue;
        }

        // Diff file metadata lines (rare in status, but supported if present)
        if line.starts_with("diff --git ")
            || line.starts_with("diff --cc ")
            || line.starts_with("diff --combined ")
        {
            hunk.flush(current_lang, &mut highlight_lang, &mut result);
            current_lang = detect_lang_from_diff_git_header(line);
            push_span(
                &mut result.spans,
                line_start,
                line_start + line.len(),
                "diff.header",
            );
            continue;
        }
        if line.starts_with("+++ ") || line.starts_with("--- ") || line.starts_with("index ") {
            hunk.flush(current_lang, &mut highlight_lang, &mut result);
            if let Some(path_part) = line
                .strip_prefix("+++ ")
                .or_else(|| line.strip_prefix("--- "))
                && let Some(lang) = detect_lang_from_diff_path(path_part)
            {
                current_lang = Some(lang);
            }
            push_span(
                &mut result.spans,
                line_start,
                line_start + line.len(),
                "diff.header",
            );
            continue;
        }

        // Inside an expanded inline hunk: consume `+`, `-`, ` `, `\ No newline` lines.
        if hunk.active && hunk.try_push_line(line, line_start, line_idx, false, &mut result) {
            continue;
        }
        if hunk.active {
            hunk.flush(current_lang, &mut highlight_lang, &mut result);
        }

        // 1. Top-level headers (`Head:`, `Pull:`, `Rebase:`, `Merge:`, `Push:`, `Help:`, etc.)
        if section == ActiveSection::None
            && let Some(colon) = line.find(':')
        {
            let key = &line[..colon];
            let first_upper = key
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_uppercase());
            let valid_key = first_upper
                && key
                    .bytes()
                    .skip(1)
                    .all(|b| b.is_ascii_alphabetic() || b == b' ');
            if valid_key {
                let hdr_cap = if key == "Help" {
                    "fugitive.help_header"
                } else {
                    "fugitive.header"
                };
                push_span(
                    &mut result.spans,
                    line_start,
                    line_start + colon + 1,
                    hdr_cap,
                );

                let rest = &line[colon + 1..];
                let trimmed_start = rest.len() - rest.trim_start().len();
                let val_start = line_start + colon + 1 + trimmed_start;
                let val = rest.trim();
                if !val.is_empty() {
                    let val_cap = if key == "Help" {
                        "fugitive.help_tag"
                    } else if key == "Head" && is_hex_hash(val) {
                        "fugitive.hash"
                    } else if matches!(key, "Head" | "Pull" | "Rebase" | "Merge" | "Push") {
                        "fugitive.symbolic_ref"
                    } else {
                        "string"
                    };
                    push_span(&mut result.spans, val_start, val_start + val.len(), val_cap);
                }
                continue;
            }
        }

        // 2. Section headings (`Untracked (N)`, `Unstaged (N)`, `Staged (N)`, `Unpushed to ... (N)`, etc.)
        if let Some((title_end, count_start, count_end)) = parse_section_heading(line) {
            let title = &line[..title_end];
            let (new_sec, heading_cap) = if title.starts_with("Untracked") {
                (ActiveSection::Untracked, "fugitive.heading.untracked")
            } else if title.starts_with("Unstaged") {
                (ActiveSection::Unstaged, "fugitive.heading.unstaged")
            } else if title.starts_with("Staged") {
                (ActiveSection::Staged, "fugitive.heading.staged")
            } else {
                (ActiveSection::Other, "fugitive.heading")
            };
            section = new_sec;
            current_lang = None;

            // Highlight preposition + symbolic ref inside heading (e.g. `Unpushed to origin/main`)
            let mut highlighted_title = false;
            for prep in [
                " into ",
                " onto ",
                " from ",
                " to ",
                "Rebasing detached ",
                "Rebasing ",
            ] {
                if let Some(pos) = title.find(prep) {
                    let ref_start = pos + prep.len();
                    push_span(
                        &mut result.spans,
                        line_start,
                        line_start + ref_start,
                        heading_cap,
                    );
                    let ref_str = &title[ref_start..];
                    let ref_cap = if is_hex_hash(ref_str) {
                        "fugitive.hash"
                    } else {
                        "fugitive.symbolic_ref"
                    };
                    push_span(
                        &mut result.spans,
                        line_start + ref_start,
                        line_start + title_end,
                        ref_cap,
                    );
                    highlighted_title = true;
                    break;
                }
            }
            if !highlighted_title {
                push_span(
                    &mut result.spans,
                    line_start,
                    line_start + title_end,
                    heading_cap,
                );
            }
            // Count number inside `(...)`
            push_span(
                &mut result.spans,
                line_start + count_start,
                line_start + count_end,
                "fugitive.count",
            );
            continue;
        }

        // 3. Status modifiers (`? file`, `M file`, `A file`, `D file`, `R a -> b`, `UU file`)
        if let Some(mod_len) = is_status_modifier(line) {
            let mod_cap = match section {
                ActiveSection::Untracked => "fugitive.modifier.untracked",
                ActiveSection::Unstaged => "fugitive.modifier.unstaged",
                ActiveSection::Staged => "fugitive.modifier.staged",
                _ => "fugitive.modifier",
            };
            push_span(&mut result.spans, line_start, line_start + mod_len, mod_cap);
            current_lang = detect_lang_from_status_line(line, mod_len);
            continue;
        }

        // 4. Stash entries (`stash@{0} WIP on main: ...`)
        if line.starts_with("stash@{")
            && let Some(end) = line.find('}')
        {
            push_span(
                &mut result.spans,
                line_start,
                line_start + end + 1,
                "fugitive.symbolic_ref",
            );
            continue;
        }

        // 5. Rebase / sequencer lines (`done <hash> <msg>`, `stop <hash> <msg>`, `pick <hash> <msg>`)
        if let Some(sp1) = line.find(' ') {
            let first = &line[..sp1];
            let rest = &line[sp1 + 1..];
            if is_hex_hash(first) {
                push_span(
                    &mut result.spans,
                    line_start,
                    line_start + sp1,
                    "fugitive.hash",
                );
                continue;
            }
            if first.len() >= 2 && first.bytes().all(|b| b.is_ascii_lowercase()) {
                let instr_cap = match first {
                    "done" => "fugitive.done",
                    "stop" => "fugitive.stop",
                    _ => "fugitive.instruction",
                };
                push_span(&mut result.spans, line_start, line_start + sp1, instr_cap);
                let hash_tok = rest.split_whitespace().next().unwrap_or("");
                if is_hex_hash(hash_tok) {
                    let h_start = line_start + sp1 + 1 + (rest.len() - rest.trim_start().len());
                    push_span(
                        &mut result.spans,
                        h_start,
                        h_start + hash_tok.len(),
                        "fugitive.hash",
                    );
                }
                continue;
            }
        }
    }

    hunk.flush(current_lang, &mut highlight_lang, &mut result);
    result.finalize()
}

fn is_diff_file_metadata_line(line: &str) -> bool {
    line.starts_with("diff --git ")
        || line.starts_with("diff --cc ")
        || line.starts_with("diff --combined ")
        || line.starts_with("index ")
        || line.starts_with("--- ")
        || line.starts_with("+++ ")
        || line.starts_with("new file mode ")
        || line.starts_with("deleted file mode ")
        || line.starts_with("old mode ")
        || line.starts_with("new mode ")
        || line.starts_with("rename from ")
        || line.starts_with("rename to ")
        || line.starts_with("copy from ")
        || line.starts_with("copy to ")
        || line.starts_with("similarity index ")
        || line.starts_with("dissimilarity index ")
        || line.starts_with("Binary files ")
}

fn update_lang_from_file_header(line: &str, current_lang: &mut Option<String>) {
    if line.starts_with("diff --git ")
        || line.starts_with("diff --cc ")
        || line.starts_with("diff --combined ")
    {
        *current_lang = detect_lang_from_diff_git_header(line).map(String::from);
    } else if let Some(path_part) = line
        .strip_prefix("+++ ")
        .or_else(|| line.strip_prefix("--- "))
        && let Some(lang) = detect_lang_from_diff_path(path_part)
    {
        *current_lang = Some(lang.to_string());
    }
}

/// Highlights unified diffs (`:git diff`, `:git show`, hunk preview).
pub fn highlight_git_diff(text: &str) -> Vec<HighlightSpan> {
    highlight_git_diff_with_syntax(text, None, |_, _| Vec::new()).spans
}

/// Highlights unified diffs (`:git diff`, `:git show`, `.diff`/`.patch`, hunk preview) with
/// target-language Tree-sitter syntax highlighting, full-line alpha diff backgrounds,
/// and intraline word-diff emphasis.
pub fn highlight_git_diff_with_syntax<F>(
    text: &str,
    default_lang: Option<&str>,
    mut highlight_lang: F,
) -> DiffHighlightResult
where
    F: FnMut(&str, &str) -> Vec<HighlightSpan>,
{
    let mut result = DiffHighlightResult::default();
    let mut offset = 0usize;
    let mut current_lang: Option<String> = default_lang.map(String::from);
    let mut hunk = DiffHunkCollector::new();

    for (line_idx, raw_line) in text.split_inclusive('\n').enumerate() {
        let line = raw_line.trim_end_matches(['\n', '\r']);
        let line_start = offset;
        offset += raw_line.len();

        if is_diff_file_metadata_line(line) {
            hunk.flush(current_lang.as_deref(), &mut highlight_lang, &mut result);
            update_lang_from_file_header(line, &mut current_lang);
            push_span(
                &mut result.spans,
                line_start,
                line_start + line.len(),
                "diff.header",
            );
            continue;
        }

        if let Some(plen) = hunk_prefix_len(line) {
            hunk.flush(current_lang.as_deref(), &mut highlight_lang, &mut result);
            emit_hunk_header(line, line_start, line_idx, &mut result);
            hunk.begin_hunk(plen);
            continue;
        }

        if hunk.active && hunk.try_push_line(line, line_start, line_idx, true, &mut result) {
            continue;
        }
        if hunk.active {
            hunk.flush(current_lang.as_deref(), &mut highlight_lang, &mut result);
        }

        if line.is_empty() {
            continue;
        }

        if let Some(rest) = line.strip_prefix("commit ") {
            push_span(
                &mut result.spans,
                line_start,
                line_start + 6,
                "fugitive.header",
            );
            let hash_end = rest.find(' ').unwrap_or(rest.len());
            push_span(
                &mut result.spans,
                line_start + 7,
                line_start + 7 + hash_end,
                "fugitive.hash",
            );
            if hash_end < rest.len() {
                push_span(
                    &mut result.spans,
                    line_start + 7 + hash_end,
                    line_start + line.len(),
                    "fugitive.symbolic_ref",
                );
            }
        } else if line.starts_with("Author:")
            || line.starts_with("Date:")
            || line.starts_with("Merge:")
            || line.starts_with("AuthorDate:")
            || line.starts_with("Commit:")
            || line.starts_with("CommitDate:")
            || line.starts_with("Tagger:")
            || line.starts_with("tag ")
            || line.starts_with("tree ")
            || line.starts_with("parent ")
        {
            if let Some(colon) = line.find(':') {
                push_span(
                    &mut result.spans,
                    line_start,
                    line_start + colon + 1,
                    "fugitive.header",
                );
                if line.starts_with("Date:")
                    || line.starts_with("AuthorDate:")
                    || line.starts_with("CommitDate:")
                {
                    push_span(
                        &mut result.spans,
                        line_start + colon + 1,
                        line_start + line.len(),
                        "attribute",
                    );
                } else {
                    push_span(
                        &mut result.spans,
                        line_start + colon + 1,
                        line_start + line.len(),
                        "string",
                    );
                }
            } else if let Some(sp) = line.find(' ') {
                push_span(
                    &mut result.spans,
                    line_start,
                    line_start + sp,
                    "fugitive.header",
                );
                push_span(
                    &mut result.spans,
                    line_start + sp + 1,
                    line_start + line.len(),
                    "fugitive.hash",
                );
            }
        } else if line.starts_with('+') || line.starts_with('-') {
            // Standalone diff lines without a preceding `@@` header (e.g. synthetic diff snippets)
            hunk.begin_hunk(1);
            let _ = hunk.try_push_line(line, line_start, line_idx, false, &mut result);
        } else if line.starts_with("\\ No newline") {
            push_span(
                &mut result.spans,
                line_start,
                line_start + line.len(),
                "comment",
            );
        }
    }

    hunk.flush(current_lang.as_deref(), &mut highlight_lang, &mut result);
    result.finalize()
}

/// Highlights `:git commit` message buffers (including `#` comments and `-v` verbose diffs).
pub fn highlight_git_commit(text: &str) -> Vec<HighlightSpan> {
    highlight_git_commit_with_syntax(text, |_, _| Vec::new()).spans
}

/// Highlights `:git commit` message buffers with GitHub-style syntax highlighting and alpha
/// backgrounds for `-v` verbose diffs.
pub fn highlight_git_commit_with_syntax<F>(text: &str, mut highlight_lang: F) -> DiffHighlightResult
where
    F: FnMut(&str, &str) -> Vec<HighlightSpan>,
{
    let mut result = DiffHighlightResult::default();
    let mut offset = 0usize;
    let mut in_diff = false;
    let mut line_no = 0usize;
    let mut current_lang: Option<String> = None;
    let mut hunk = DiffHunkCollector::new();

    for (line_idx, raw_line) in text.split_inclusive('\n').enumerate() {
        let line = raw_line.trim_end_matches(['\n', '\r']);
        let line_start = offset;
        offset += raw_line.len();
        line_no += 1;

        if !in_diff && line.starts_with("# ------------------------ >8 ------------------------") {
            in_diff = true;
            push_span(
                &mut result.spans,
                line_start,
                line_start + line.len(),
                "comment",
            );
            continue;
        }
        if !in_diff && line.starts_with("diff --git ") {
            in_diff = true;
        }

        if in_diff {
            if is_diff_file_metadata_line(line) {
                hunk.flush(current_lang.as_deref(), &mut highlight_lang, &mut result);
                update_lang_from_file_header(line, &mut current_lang);
                push_span(
                    &mut result.spans,
                    line_start,
                    line_start + line.len(),
                    "diff.header",
                );
            } else if let Some(plen) = hunk_prefix_len(line) {
                hunk.flush(current_lang.as_deref(), &mut highlight_lang, &mut result);
                emit_hunk_header(line, line_start, line_idx, &mut result);
                hunk.begin_hunk(plen);
            } else if hunk.active
                && hunk.try_push_line(line, line_start, line_idx, true, &mut result)
            {
                // Consumed by hunk collector
            } else {
                hunk.flush(current_lang.as_deref(), &mut highlight_lang, &mut result);
                if line.starts_with('#') {
                    push_span(
                        &mut result.spans,
                        line_start,
                        line_start + line.len(),
                        "comment",
                    );
                }
            }
            continue;
        }

        if line.starts_with('#') {
            push_span(
                &mut result.spans,
                line_start,
                line_start + line.len(),
                "comment",
            );
        } else if line_no == 1 && !line.is_empty() {
            let summary_len = line.len().min(72);
            push_span(
                &mut result.spans,
                line_start,
                line_start + summary_len,
                "fugitive.heading",
            );
            if line.len() > 72 {
                push_span(
                    &mut result.spans,
                    line_start + 72,
                    line_start + line.len(),
                    "diagnostic.warning",
                );
            }
        }
    }

    hunk.flush(current_lang.as_deref(), &mut highlight_lang, &mut result);
    result.finalize()
}

/// Highlights `:git log` buffers.
pub fn highlight_git_log(text: &str) -> Vec<HighlightSpan> {
    highlight_git_log_with_syntax(text, |_, _| Vec::new()).spans
}

/// Highlights `:git log` buffers (including `:git log -p` patches with GitHub-style syntax
/// highlighting, alpha backgrounds, and intraline word emphasis).
pub fn highlight_git_log_with_syntax<F>(text: &str, mut highlight_lang: F) -> DiffHighlightResult
where
    F: FnMut(&str, &str) -> Vec<HighlightSpan>,
{
    let mut result = DiffHighlightResult::default();
    let mut offset = 0usize;
    let mut current_lang: Option<String> = None;
    let mut hunk = DiffHunkCollector::new();

    for (line_idx, raw_line) in text.split_inclusive('\n').enumerate() {
        let line = raw_line.trim_end_matches(['\n', '\r']);
        let line_start = offset;
        offset += raw_line.len();

        if is_diff_file_metadata_line(line) {
            hunk.flush(current_lang.as_deref(), &mut highlight_lang, &mut result);
            update_lang_from_file_header(line, &mut current_lang);
            push_span(
                &mut result.spans,
                line_start,
                line_start + line.len(),
                "diff.header",
            );
            continue;
        }

        if let Some(plen) = hunk_prefix_len(line) {
            hunk.flush(current_lang.as_deref(), &mut highlight_lang, &mut result);
            emit_hunk_header(line, line_start, line_idx, &mut result);
            hunk.begin_hunk(plen);
            continue;
        }

        if hunk.active && hunk.try_push_line(line, line_start, line_idx, false, &mut result) {
            continue;
        }
        if hunk.active {
            hunk.flush(current_lang.as_deref(), &mut highlight_lang, &mut result);
        }

        if line.is_empty() {
            continue;
        }

        if let Some(rest) = line.strip_prefix("commit ") {
            current_lang = None;
            push_span(
                &mut result.spans,
                line_start,
                line_start + 6,
                "fugitive.header",
            );
            let hash_end = rest.find(' ').unwrap_or(rest.len());
            push_span(
                &mut result.spans,
                line_start + 7,
                line_start + 7 + hash_end,
                "fugitive.hash",
            );
            if hash_end < rest.len() {
                push_span(
                    &mut result.spans,
                    line_start + 7 + hash_end,
                    line_start + line.len(),
                    "fugitive.symbolic_ref",
                );
            }
        } else if line.starts_with("Author:")
            || line.starts_with("Date:")
            || line.starts_with("Merge:")
        {
            if let Some(colon) = line.find(':') {
                push_span(
                    &mut result.spans,
                    line_start,
                    line_start + colon + 1,
                    "fugitive.header",
                );
                let cap = if line.starts_with("Date:") {
                    "attribute"
                } else {
                    "string"
                };
                push_span(
                    &mut result.spans,
                    line_start + colon + 1,
                    line_start + line.len(),
                    cap,
                );
            }
        } else if let Some(sp) = line.find(' ') {
            // `--oneline` format: `<hash> <subject>`
            let tok = &line[..sp];
            if is_hex_hash(tok) {
                push_span(
                    &mut result.spans,
                    line_start,
                    line_start + sp,
                    "fugitive.hash",
                );
            } else if line.starts_with(' ') && line.contains(" | ") {
                // `--stat` line: ` path/to/file | 10 +++---`
                if let Some(bar) = line.find(" | ") {
                    let graph = &line[bar + 3..];
                    for (i, ch) in graph.char_indices() {
                        if ch == '+' {
                            push_span(
                                &mut result.spans,
                                line_start + bar + 3 + i,
                                line_start + bar + 3 + i + 1,
                                "diff.plus",
                            );
                        } else if ch == '-' {
                            push_span(
                                &mut result.spans,
                                line_start + bar + 3 + i,
                                line_start + bar + 3 + i + 1,
                                "diff.minus",
                            );
                        }
                    }
                }
            }
        }
    }

    hunk.flush(current_lang.as_deref(), &mut highlight_lang, &mut result);
    result.finalize()
}

const BLAME_HASH_SCOPES: [&str; 6] = [
    "fugitive.blame.hash.0",
    "fugitive.blame.hash.1",
    "fugitive.blame.hash.2",
    "fugitive.blame.hash.3",
    "fugitive.blame.hash.4",
    "fugitive.blame.hash.5",
];

fn blame_hash_scope(hash: &str) -> &'static str {
    if hash.bytes().all(|b| b == b'0') {
        return "comment";
    }
    let mut h: usize = 0;
    for b in hash.bytes().take(8) {
        h = h.wrapping_mul(31).wrapping_add(b as usize);
    }
    BLAME_HASH_SCOPES[h % BLAME_HASH_SCOPES.len()]
}

/// Highlights `:Git blame` buffers following `fugitive#BlameSyntax()`.
pub fn highlight_git_blame(text: &str) -> Vec<HighlightSpan> {
    let mut spans = Vec::new();
    let mut offset = 0usize;

    for raw_line in text.split_inclusive('\n') {
        let line = raw_line.trim_end_matches(['\n', '\r']);
        let line_start = offset;
        offset += raw_line.len();

        if line.is_empty() {
            continue;
        }

        let mut cursor = 0usize;
        if line.starts_with('^') {
            push_span(&mut spans, line_start, line_start + 1, "keyword");
            cursor = 1;
        }

        let rest = &line[cursor..];
        let hash_end = rest.find(|c: char| c.is_whitespace()).unwrap_or(rest.len());
        let hash = &rest[..hash_end];
        if is_hex_hash(hash) {
            push_span(
                &mut spans,
                line_start + cursor,
                line_start + cursor + hash_end,
                blame_hash_scope(hash),
            );
        }

        // Annotation `(<author> <date> <lineno>)`
        if let Some(open_rel) = line[cursor + hash_end..].find('(') {
            let open = cursor + hash_end + open_rel;
            if let Some(close_rel) = line[open..].find(')') {
                let close = open + close_rel;
                push_span(
                    &mut spans,
                    line_start + open,
                    line_start + open + 1,
                    "punctuation",
                );

                let inner = &line[open + 1..close];
                if inner.starts_with("Not Committed Yet") {
                    push_span(
                        &mut spans,
                        line_start + open + 1,
                        line_start + close,
                        "comment",
                    );
                } else {
                    // Find date pattern like YYYY-MM-DD
                    let mut date_pos = None;
                    let bytes = inner.as_bytes();
                    for i in 0..bytes.len().saturating_sub(9) {
                        if bytes[i].is_ascii_digit()
                            && bytes[i + 1].is_ascii_digit()
                            && bytes[i + 2].is_ascii_digit()
                            && bytes[i + 3].is_ascii_digit()
                            && bytes[i + 4] == b'-'
                            && bytes[i + 5].is_ascii_digit()
                            && bytes[i + 6].is_ascii_digit()
                            && bytes[i + 7] == b'-'
                        {
                            date_pos = Some(i);
                            break;
                        }
                    }

                    if let Some(dp) = date_pos {
                        let author_end = inner[..dp].trim_end().len();
                        push_span(
                            &mut spans,
                            line_start + open + 1,
                            line_start + open + 1 + author_end,
                            "string",
                        );
                        // Trailing line number at end of inner
                        let trimmed = inner.trim_end();
                        let lnum_start = trimmed
                            .rfind(|c: char| !c.is_ascii_digit())
                            .map(|p| p + 1)
                            .unwrap_or(trimmed.len());
                        if lnum_start > dp {
                            let date_end = inner[..lnum_start].trim_end().len();
                            push_span(
                                &mut spans,
                                line_start + open + 1 + dp,
                                line_start + open + 1 + date_end,
                                "attribute",
                            );
                            push_span(
                                &mut spans,
                                line_start + open + 1 + lnum_start,
                                line_start + open + 1 + trimmed.len(),
                                "constant.numeric",
                            );
                        } else {
                            push_span(
                                &mut spans,
                                line_start + open + 1 + dp,
                                line_start + close,
                                "attribute",
                            );
                        }
                    }
                }

                push_span(
                    &mut spans,
                    line_start + close,
                    line_start + close + 1,
                    "punctuation",
                );
            }
        }
    }

    spans
}

/// Highlights `:Ggrep` output (`path:line:text`).
pub fn highlight_git_grep(text: &str) -> Vec<HighlightSpan> {
    let mut spans = Vec::new();
    let mut offset = 0usize;

    for raw_line in text.split_inclusive('\n') {
        let line = raw_line.trim_end_matches(['\n', '\r']);
        let line_start = offset;
        offset += raw_line.len();

        if let Some(c1) = line.find(':') {
            push_span(
                &mut spans,
                line_start,
                line_start + c1,
                "fugitive.symbolic_ref",
            );
            let after1 = &line[c1 + 1..];
            if let Some(c2) = after1.find(':') {
                let lnum = &after1[..c2];
                if !lnum.is_empty() && lnum.bytes().all(|b| b.is_ascii_digit()) {
                    push_span(
                        &mut spans,
                        line_start + c1 + 1,
                        line_start + c1 + 1 + c2,
                        "constant.numeric",
                    );
                }
            }
        }
    }

    spans
}

/// Highlights interactive rebase todo files (`git-rebase-todo`).
pub fn highlight_git_rebase_todo(text: &str) -> Vec<HighlightSpan> {
    let mut spans = Vec::new();
    let mut offset = 0usize;

    for raw_line in text.split_inclusive('\n') {
        let line = raw_line.trim_end_matches(['\n', '\r']);
        let line_start = offset;
        offset += raw_line.len();

        if line.starts_with('#') {
            push_span(&mut spans, line_start, line_start + line.len(), "comment");
            continue;
        }
        if let Some(sp) = line.find(' ') {
            let cmd = &line[..sp];
            if matches!(
                cmd,
                "pick"
                    | "p"
                    | "reword"
                    | "r"
                    | "edit"
                    | "e"
                    | "squash"
                    | "s"
                    | "fixup"
                    | "f"
                    | "exec"
                    | "x"
                    | "break"
                    | "b"
                    | "drop"
                    | "d"
                    | "label"
                    | "l"
                    | "reset"
                    | "t"
                    | "merge"
                    | "m"
                    | "update-ref"
                    | "u"
            ) {
                let cap = if matches!(cmd, "drop" | "d") {
                    "diff.minus"
                } else {
                    "fugitive.instruction"
                };
                push_span(&mut spans, line_start, line_start + sp, cap);
                let rest = &line[sp + 1..];
                let tok = rest.split_whitespace().next().unwrap_or("");
                if is_hex_hash(tok) {
                    let h_start = line_start + sp + 1 + (rest.len() - rest.trim_start().len());
                    push_span(&mut spans, h_start, h_start + tok.len(), "fugitive.hash");
                }
            }
        }
    }

    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic fake syntax highlighter matching `fn`, `let`, `const`, and `"..."` literals
    /// so `vee-git` unit tests verify syntax projection without depending on compiled `.so` parsers.
    fn fake_highlight(lang: &str, src: &str) -> Vec<HighlightSpan> {
        let mut out = Vec::new();
        let bytes = src.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] == b'"' {
                let start = i;
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    i += 1;
                }
                if i < bytes.len() {
                    i += 1;
                }
                out.push(HighlightSpan {
                    start_byte: start,
                    end_byte: i,
                    capture: Cow::Borrowed("string"),
                });
                continue;
            }
            if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
                let start = i;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                let word = &src[start..i];
                if (lang == "rust" && matches!(word, "fn" | "let" | "pub"))
                    || (lang == "typescript" && matches!(word, "const" | "function" | "return"))
                {
                    out.push(HighlightSpan {
                        start_byte: start,
                        end_byte: i,
                        capture: Cow::Borrowed("keyword"),
                    });
                }
                continue;
            }
            i += 1;
        }
        out
    }

    fn assert_strictly_sorted_non_overlapping(spans: &[HighlightSpan]) {
        for w in spans.windows(2) {
            assert!(
                w[0].start_byte < w[0].end_byte && w[0].end_byte <= w[1].start_byte,
                "invalid or overlapping spans: {:?} vs {:?}",
                w[0],
                w[1]
            );
        }
    }

    #[test]
    fn git_diff_injects_language_syntax_line_bg_and_intraline_emphasis() {
        let diff = "\
diff --git a/src/main.rs b/src/main.rs
index 1111111..2222222 100644
--- a/src/main.rs
+++ b/src/main.rs
@@ -1,3 +1,3 @@ fn main()
 fn main() {
-    let msg = \"hello\";
+    let msg = \"world\";
 }
";
        let mut seen_langs = Vec::new();
        let res = highlight_git_diff_with_syntax(diff, None, |lang, src| {
            seen_langs.push(lang.to_string());
            fake_highlight(lang, src)
        });

        assert_strictly_sorted_non_overlapping(&res.spans);
        assert_eq!(seen_langs, vec!["rust", "rust"]);

        // Full-line diff background classification
        assert_eq!(res.diff_lines.get(&4), Some(&DiffLineKind::HunkHeader));
        assert_eq!(res.diff_lines.get(&5), None); // context line
        assert_eq!(res.diff_lines.get(&6), Some(&DiffLineKind::Deleted));
        assert_eq!(res.diff_lines.get(&7), Some(&DiffLineKind::Added));
        assert_eq!(res.diff_lines.get(&8), None); // context line

        // Leading `-` and `+` markers keep diff.minus / diff.plus on col 0 only
        let minus_spans: Vec<&str> = res
            .spans
            .iter()
            .filter(|s| s.capture == "diff.minus")
            .map(|s| &diff[s.start_byte..s.end_byte])
            .collect();
        let plus_spans: Vec<&str> = res
            .spans
            .iter()
            .filter(|s| s.capture == "diff.plus")
            .map(|s| &diff[s.start_byte..s.end_byte])
            .collect();
        assert_eq!(minus_spans, vec!["-"]);
        assert_eq!(plus_spans, vec!["+"]);

        // Syntax keywords and strings appear on context, deleted, AND added lines!
        let keywords: Vec<&str> = res
            .spans
            .iter()
            .filter(|s| s.capture == "keyword")
            .map(|s| &diff[s.start_byte..s.end_byte])
            .collect();
        assert_eq!(keywords, vec!["fn", "let", "let"]);

        let strings: Vec<&str> = res
            .spans
            .iter()
            .filter(|s| s.capture == "string")
            .map(|s| &diff[s.start_byte..s.end_byte])
            .collect();
        assert_eq!(strings, vec!["\"hello\"", "\"world\""]);

        // Intraline emphasis highlights only the changed word (`hello` and `world`)
        let emph: Vec<(DiffLineKind, &str)> = res
            .diff_emphasis
            .iter()
            .map(|e| (e.kind, &diff[e.start_byte..e.end_byte]))
            .collect();
        assert_eq!(
            emph,
            vec![
                (DiffLineKind::Deleted, "hello"),
                (DiffLineKind::Added, "world"),
            ]
        );
    }

    #[test]
    fn multi_file_diff_tracks_deleted_and_new_files_and_quoted_paths() {
        let diff = "\
diff --git a/old.rs b/old.rs
deleted file mode 100644
--- a/old.rs
+++ /dev/null
@@ -1 +0,0 @@
-pub fn bye() {}
diff --git \"a/dir with spaces/new file.ts\" \"b/dir with spaces/new file.ts\"
new file mode 100644
--- /dev/null
+++ \"b/dir with spaces/new file.ts\"
@@ -0,0 +1 @@
+const x = \"ok\";
";
        let mut langs = Vec::new();
        let res = highlight_git_diff_with_syntax(diff, None, |lang, src| {
            langs.push(lang.to_string());
            fake_highlight(lang, src)
        });

        assert_strictly_sorted_non_overlapping(&res.spans);
        // Each pure-deletion / pure-addition hunk triggers only 1 parse!
        assert_eq!(langs, vec!["rust", "typescript"]);
        let keywords: Vec<&str> = res
            .spans
            .iter()
            .filter(|s| s.capture == "keyword")
            .map(|s| &diff[s.start_byte..s.end_byte])
            .collect();
        assert_eq!(keywords, vec!["pub", "fn", "const"]);
    }

    #[test]
    fn fugitive_status_inline_diff_detects_language_from_status_entry_and_renames() {
        let status = "\
Head: main
Help: g?

Unstaged (2)
M src/lib.rs
@@ -1,2 +1,2 @@
-let a = \"old\";
+let a = \"new\";
R old.txt -> web/app.ts
@@ -1,1 +1,1 @@
-const v = \"1\";
+const v = \"2\";
";
        let mut langs = Vec::new();
        let res = highlight_fugitive_status_with_syntax(status, |lang, src| {
            langs.push(lang.to_string());
            fake_highlight(lang, src)
        });

        assert_strictly_sorted_non_overlapping(&res.spans);
        assert_eq!(langs, vec!["rust", "rust", "typescript", "typescript"]);
        assert_eq!(res.diff_lines.get(&5), Some(&DiffLineKind::HunkHeader));
        assert_eq!(res.diff_lines.get(&6), Some(&DiffLineKind::Deleted));
        assert_eq!(res.diff_lines.get(&7), Some(&DiffLineKind::Added));
        assert_eq!(res.diff_lines.get(&9), Some(&DiffLineKind::HunkHeader));
        assert_eq!(res.diff_lines.get(&10), Some(&DiffLineKind::Deleted));
        assert_eq!(res.diff_lines.get(&11), Some(&DiffLineKind::Added));

        let keywords: Vec<&str> = res
            .spans
            .iter()
            .filter(|s| s.capture == "keyword")
            .map(|s| &status[s.start_byte..s.end_byte])
            .collect();
        assert_eq!(keywords, vec!["let", "let", "const", "const"]);
    }

    #[test]
    fn hunk_preview_uses_default_lang_and_multiline_syntax_splits_across_diff_lines() {
        let preview = "@@ -1,2 +1,2 @@\n+let s = \"line1\n+line2\";\n";
        let res = highlight_git_diff_with_syntax(preview, Some("rust"), fake_highlight);

        assert_strictly_sorted_non_overlapping(&res.spans);
        assert_eq!(res.diff_lines.get(&0), Some(&DiffLineKind::HunkHeader));
        assert_eq!(res.diff_lines.get(&1), Some(&DiffLineKind::Added));
        assert_eq!(res.diff_lines.get(&2), Some(&DiffLineKind::Added));

        // Multiline string spanning two `+` lines splits cleanly around the second `+` marker
        let string_parts: Vec<&str> = res
            .spans
            .iter()
            .filter(|s| s.capture == "string")
            .map(|s| &preview[s.start_byte..s.end_byte])
            .collect();
        assert_eq!(string_parts, vec!["\"line1", "line2\""]);
    }

    #[test]
    fn combined_diff_preserves_two_char_prefix_and_injects_syntax() {
        let diff = "\
diff --cc src/lib.rs
@@@ -1,2 -1,2 +1,2 @@@
--let old = \"a\";
++let new = \"b\";
";
        let res = highlight_git_diff_with_syntax(diff, None, fake_highlight);
        assert_strictly_sorted_non_overlapping(&res.spans);
        assert_eq!(res.diff_lines.get(&1), Some(&DiffLineKind::HunkHeader));
        assert_eq!(res.diff_lines.get(&2), Some(&DiffLineKind::Deleted));
        assert_eq!(res.diff_lines.get(&3), Some(&DiffLineKind::Added));
        let keywords: Vec<&str> = res
            .spans
            .iter()
            .filter(|s| s.capture == "keyword")
            .map(|s| &diff[s.start_byte..s.end_byte])
            .collect();
        assert_eq!(keywords, vec!["let", "let"]);
    }

    #[test]
    fn git_log_patch_highlights_diffs_without_affecting_stat_graph() {
        let log = "\
commit 1234567890abcdef
Author: Dev <dev@example.com>
Date:   Mon Dec 30 12:00:00 2026 +0200

    fix: update greeting

 src/main.rs | 2 +-
 1 file changed, 1 insertion(+), 1 deletion(-)

diff --git a/src/main.rs b/src/main.rs
--- a/src/main.rs
+++ b/src/main.rs
@@ -1 +1 @@
-let g = \"hi\";
+let g = \"hey\";
";
        let res = highlight_git_log_with_syntax(log, fake_highlight);
        assert_strictly_sorted_non_overlapping(&res.spans);
        // Stat graph line must NOT get a full-line diff background
        assert_eq!(res.diff_lines.get(&6), None);
        // Patch lines DO get full-line diff backgrounds and syntax highlights
        assert_eq!(res.diff_lines.get(&12), Some(&DiffLineKind::HunkHeader));
        assert_eq!(res.diff_lines.get(&13), Some(&DiffLineKind::Deleted));
        assert_eq!(res.diff_lines.get(&14), Some(&DiffLineKind::Added));
        assert!(res.spans.iter().any(|s| s.capture == "keyword"));
    }
}
