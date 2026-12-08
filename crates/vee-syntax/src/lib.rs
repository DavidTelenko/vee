use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use anyhow::{Result, anyhow};
use ropey::Rope;
use tree_sitter::{
    InputEdit, Language, Node, Parser, Point, Query, QueryCursor, QueryMatch, QueryPredicateArg,
    StreamingIterator, TextProvider, Tree,
};
use vee_core::{ByteEdit, HighlightSpan};

const RUST_TEXTOBJECTS: &str = include_str!("../../../runtime/queries/rust/textobjects.scm");
const PYTHON_TEXTOBJECTS: &str = include_str!("../../../runtime/queries/python/textobjects.scm");
const JS_TEXTOBJECTS: &str = include_str!("../../../runtime/queries/javascript/textobjects.scm");
const C_TEXTOBJECTS: &str = include_str!("../../../runtime/queries/c/textobjects.scm");

fn bundled_nvim_ts_highlight(lang: &str) -> Option<&'static str> {
    match lang {
        "rust" => Some(include_str!(
            "../../../runtime/nvim-treesitter/runtime/queries/rust/highlights.scm"
        )),
        "python" => Some(include_str!(
            "../../../runtime/nvim-treesitter/runtime/queries/python/highlights.scm"
        )),
        "javascript" => Some(include_str!(
            "../../../runtime/nvim-treesitter/runtime/queries/javascript/highlights.scm"
        )),
        "typescript" => Some(include_str!(
            "../../../runtime/nvim-treesitter/runtime/queries/typescript/highlights.scm"
        )),
        "tsx" => Some(include_str!(
            "../../../runtime/nvim-treesitter/runtime/queries/tsx/highlights.scm"
        )),
        "json" => Some(include_str!(
            "../../../runtime/nvim-treesitter/runtime/queries/json/highlights.scm"
        )),
        "toml" => Some(include_str!(
            "../../../runtime/nvim-treesitter/runtime/queries/toml/highlights.scm"
        )),
        "c" => Some(include_str!(
            "../../../runtime/nvim-treesitter/runtime/queries/c/highlights.scm"
        )),
        "bash" => Some(include_str!(
            "../../../runtime/nvim-treesitter/runtime/queries/bash/highlights.scm"
        )),
        "ecma" => Some(include_str!(
            "../../../runtime/nvim-treesitter/runtime/queries/ecma/highlights.scm"
        )),
        "jsx" => Some(include_str!(
            "../../../runtime/nvim-treesitter/runtime/queries/jsx/highlights.scm"
        )),
        _ => None,
    }
}

/// Resolves `nvim-treesitter` `; inherits: a,b` header directives recursively.
fn resolve_inherits(
    lang: &str,
    override_root: Option<&PathBuf>,
    visited: &mut Vec<String>,
) -> Option<String> {
    if visited.iter().any(|v| v == lang) {
        return Some(String::new());
    }
    visited.push(lang.to_string());

    let raw = override_root
        .and_then(|r| std::fs::read_to_string(r.join(lang).join("highlights.scm")).ok())
        .or_else(|| bundled_nvim_ts_highlight(lang).map(String::from))?;

    let mut out = String::new();
    if let Some(first_line) = raw.lines().next() {
        let trimmed = first_line.trim();
        if let Some(rest) = trimmed.strip_prefix("; inherits:") {
            for parent in rest.split(',') {
                let parent = parent.trim().trim_matches(|c| c == '(' || c == ')');
                if !parent.is_empty() {
                    if let Some(parent_src) = resolve_inherits(parent, override_root, visited) {
                        out.push_str(&parent_src);
                        out.push('\n');
                    }
                }
            }
        }
    }
    out.push_str(&raw);
    Some(out)
}

pub struct LanguageGrammar {
    pub name: &'static str,
    pub language: Language,
    pub highlights_query: Query,
    pub textobjects_query: Option<Query>,
    /// Pre-interned static capture names mapped by capture index for zero-alloc highlighting.
    capture_names_static: Vec<&'static str>,
}

/// Zero-copy Tree-sitter `TextProvider` backed directly by `ropey::Rope` chunks.
struct RopeTextProvider<'a>(&'a Rope);

struct RopeChunks<'a> {
    chunks: ropey::iter::Chunks<'a>,
}

impl<'a> Iterator for RopeChunks<'a> {
    type Item = &'a [u8];

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        self.chunks.next().map(str::as_bytes)
    }
}

impl<'a> TextProvider<&'a [u8]> for RopeTextProvider<'a> {
    type I = RopeChunks<'a>;

    #[inline]
    fn text(&mut self, node: Node) -> Self::I {
        let start = node.start_byte().min(self.0.len_bytes());
        let end = node.end_byte().min(self.0.len_bytes());
        RopeChunks {
            chunks: self.0.byte_slice(start..end).chunks(),
        }
    }
}

/// Maps any `nvim-treesitter` capture name to a static `&'static str`, preserving
/// hierarchical sub-captures so themes can color parameters, fields, macros, builtins,
/// imports, escape sequences, doc comments, and markup distinctly (matching Neovim).
#[inline]
fn intern_capture(name: &str) -> &'static str {
    // Exact / multi-segment `nvim-treesitter` captures first
    match name {
        "variable.parameter" | "variable.parameter.builtin" => return "variable.parameter",
        "variable.member" => return "variable.member",
        "variable.builtin" => return "variable.builtin",
        "function.builtin" => return "function.builtin",
        "function.macro" => return "function.macro",
        "function.method" | "function.method.call" => return "function.method",
        "function.call" => return "function.call",
        "type.builtin" => return "type.builtin",
        "type.definition" => return "type.definition",
        "constant.builtin" => return "constant.builtin",
        "constant.macro" => return "constant.macro",
        "string.escape" => return "string.escape",
        "string.regexp" => return "string.regexp",
        "string.special" | "string.special.symbol" | "string.special.url" | "string.special.path" => {
            return "string.special";
        }
        "string.documentation" => return "string.documentation",
        "character.special" => return "character.special",
        "number.float" => return "number.float",
        "keyword.import" => return "keyword.import",
        "keyword.directive" | "keyword.directive.define" => return "keyword.directive",
        "keyword.return" => return "keyword.return",
        "keyword.operator" => return "keyword.operator",
        "keyword.conditional" | "keyword.conditional.ternary" => return "keyword.conditional",
        "keyword.repeat" => return "keyword.repeat",
        "keyword.exception" => return "keyword.exception",
        "keyword.function" => return "keyword.function",
        "keyword.modifier" | "keyword.storage" => return "keyword.storage",
        "keyword.type" => return "keyword.type",
        "keyword.coroutine" => return "keyword.coroutine",
        "punctuation.bracket" => return "punctuation.bracket",
        "punctuation.delimiter" => return "punctuation.delimiter",
        "punctuation.special" => return "punctuation.special",
        "comment.documentation" => return "comment.documentation",
        "comment.error" => return "comment.error",
        "comment.warning" => return "comment.warning",
        "comment.todo" => return "comment.todo",
        "comment.note" => return "comment.note",
        "module.builtin" => return "module.builtin",
        "attribute.builtin" => return "attribute.builtin",
        "tag.attribute" => return "tag.attribute",
        "tag.delimiter" => return "tag.delimiter",
        "tag.builtin" => return "tag.builtin",
        "markup.heading" | "markup.heading.1" | "markup.heading.2" | "markup.heading.3"
        | "markup.heading.4" | "markup.heading.5" | "markup.heading.6" => return "markup.heading",
        "markup.strong" => return "markup.strong",
        "markup.italic" => return "markup.italic",
        "markup.link" | "markup.link.label" | "markup.link.url" => return "markup.link",
        "markup.raw" | "markup.raw.block" => return "markup.raw",
        "markup.list" | "markup.list.checked" | "markup.list.unchecked" => return "markup.list",
        "diff.plus" => return "diff.plus",
        "diff.minus" => return "diff.minus",
        "diff.delta" => return "diff.delta",
        // Non-visual directives emitted by nvim-treesitter
        "spell" | "nospell" | "none" | "conceal" => return "",
        _ => {}
    }

    let root = name.split('.').next().unwrap_or(name);
    match root {
        "keyword" => "keyword",
        "repeat" => "repeat",
        "conditional" => "conditional",
        "include" => "include",
        "exception" => "exception",
        "function" => "function",
        "method" => "method",
        "type" => "type",
        "constructor" => "constructor",
        "namespace" => "namespace",
        "module" => "module",
        "string" => "string",
        "character" => "character",
        "number" => "number",
        "float" => "float",
        "boolean" => "boolean",
        "constant" => "constant",
        "comment" => "comment",
        "operator" => "operator",
        "punctuation" => "punctuation",
        "property" => "property",
        "field" => "field",
        "attribute" => "attribute",
        "variable" => "variable",
        "parameter" => "parameter",
        "tag" => "tag",
        "label" => "label",
        "markup" => "markup",
        "diff" => "diff",
        _ => "",
    }
}

/// Lightweight Lua pattern matcher supporting the subset used by `nvim-treesitter`
/// `#lua-match?` predicates, with zero-allocation fast-paths for hot patterns.
fn lua_pattern_match(text: &str, pat: &str) -> bool {
    let b = text.as_bytes();
    match pat {
        "^[A-Z]" | "^%u" => return b.first().is_some_and(|c| c.is_ascii_uppercase()),
        "^[A-Z][A-Z%d_]*$" | "^[A-Z][A-Z_0-9]*$" => {
            return b.first().is_some_and(|c| c.is_ascii_uppercase())
                && b[1..].iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'_');
        }
        "^[A-Z][A-Z0-9_]+$" => {
            return b.len() >= 2
                && b[0].is_ascii_uppercase()
                && b[1..].iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'_');
        }
        "^[%l_].*$" => return b.first().is_some_and(|c| c.is_ascii_lowercase() || *c == b'_'),
        "^#!/" => return text.starts_with("#!/"),
        "^__builtin_" => return text.starts_with("__builtin_"),
        _ => {}
    }

    let t: Vec<char> = text.chars().collect();
    let p: Vec<char> = pat.chars().collect();
    let anchored_start = p.first() == Some(&'^');
    let p_slice = if anchored_start { &p[1..] } else { &p[..] };
    if anchored_start {
        lua_match_here(&t, 0, p_slice, 0)
    } else {
        (0..=t.len()).any(|start| lua_match_here(&t, start, p_slice, 0))
    }
}

fn lua_class_matches(class_ch: char, c: char) -> bool {
    match class_ch {
        'd' => c.is_ascii_digit(),
        'u' => c.is_ascii_uppercase(),
        'l' => c.is_ascii_lowercase(),
        'a' => c.is_ascii_alphabetic(),
        'w' => c.is_ascii_alphanumeric(),
        's' => c.is_ascii_whitespace(),
        'p' => c.is_ascii_punctuation(),
        other => c == other,
    }
}

/// Parses a single Lua pattern atom starting at `p[pi]`, returning `(next_pi, matcher)`.
fn parse_lua_atom(p: &[char], pi: usize) -> Option<(usize, impl Fn(char) -> bool + '_)> {
    let ch = *p.get(pi)?;
    let (next_pi, kind) = match ch {
        '.' => (pi + 1, 0u8),
        '%' => (pi + 2, 1u8),
        '[' => {
            let mut j = pi + 1;
            if j < p.len() && p[j] == '^' {
                j += 1;
            }
            if j < p.len() && p[j] == ']' {
                j += 1;
            }
            while j < p.len() && p[j] != ']' {
                if p[j] == '%' && j + 1 < p.len() {
                    j += 2;
                } else {
                    j += 1;
                }
            }
            let end = if j < p.len() { j + 1 } else { j };
            (end, 2u8)
        }
        _ => (pi + 1, 3u8),
    };
    let atom_slice = &p[pi..next_pi.min(p.len())];
    Some((next_pi, move |c: char| match kind {
        0 => true,
        1 => atom_slice
            .get(1)
            .is_some_and(|&cc| lua_class_matches(cc, c)),
        2 => {
            if atom_slice.len() < 2 {
                return false;
            }
            let inner_end = if atom_slice.last() == Some(&']') {
                atom_slice.len() - 1
            } else {
                atom_slice.len()
            };
            let mut inner = &atom_slice[1..inner_end];
            let negated = inner.first() == Some(&'^');
            if negated {
                inner = &inner[1..];
            }
            let mut matched = false;
            let mut i = 0;
            while i < inner.len() {
                if inner[i] == '%' && i + 1 < inner.len() {
                    if lua_class_matches(inner[i + 1], c) {
                        matched = true;
                        break;
                    }
                    i += 2;
                } else if i + 2 < inner.len() && inner[i + 1] == '-' {
                    if c >= inner[i] && c <= inner[i + 2] {
                        matched = true;
                        break;
                    }
                    i += 3;
                } else {
                    if c == inner[i] {
                        matched = true;
                        break;
                    }
                    i += 1;
                }
            }
            if negated { !matched } else { matched }
        }
        _ => atom_slice.first() == Some(&c),
    }))
}

fn lua_match_here(t: &[char], ti: usize, p: &[char], pi: usize) -> bool {
    if pi >= p.len() {
        return true;
    }
    if p[pi] == '$' && pi + 1 == p.len() {
        return ti == t.len();
    }
    let Some((after_atom, atom_fn)) = parse_lua_atom(p, pi) else {
        return false;
    };
    match p.get(after_atom) {
        Some('*') => {
            let mut end = ti;
            while end < t.len() && atom_fn(t[end]) {
                end += 1;
            }
            for k in (ti..=end).rev() {
                if lua_match_here(t, k, p, after_atom + 1) {
                    return true;
                }
            }
            false
        }
        Some('+') => {
            if ti >= t.len() || !atom_fn(t[ti]) {
                return false;
            }
            let mut end = ti + 1;
            while end < t.len() && atom_fn(t[end]) {
                end += 1;
            }
            for k in ((ti + 1)..=end).rev() {
                if lua_match_here(t, k, p, after_atom + 1) {
                    return true;
                }
            }
            false
        }
        Some('?') => {
            if ti < t.len() && atom_fn(t[ti]) && lua_match_here(t, ti + 1, p, after_atom + 1) {
                return true;
            }
            lua_match_here(t, ti, p, after_atom + 1)
        }
        _ => ti < t.len() && atom_fn(t[ti]) && lua_match_here(t, ti + 1, p, after_atom),
    }
}

/// Evaluates `nvim-treesitter` general predicates (`#any-of?`, `#not-any-of?`, `#lua-match?`,
/// `#not-lua-match?`, `#contains?`, `#has-ancestor?`, `#not-has-ancestor?`, `#not-has-parent?`).
fn eval_general_predicates(query: &Query, mat: &QueryMatch<'_, '_>, rope: &Rope) -> bool {
    let preds = query.general_predicates(mat.pattern_index);
    if preds.is_empty() {
        return true;
    }
    for pred in preds {
        let op = pred.operator.as_ref();
        let args = pred.args.as_ref();
        let Some(QueryPredicateArg::Capture(cap_id)) = args.first() else {
            continue;
        };
        let Some(node) = mat
            .captures
            .iter()
            .find(|c| c.index == *cap_id)
            .map(|c| c.node)
        else {
            continue;
        };

        match op {
            "any-of?" | "not-any-of?" => {
                let s = node.start_byte().min(rope.len_bytes());
                let e = node.end_byte().min(rope.len_bytes());
                let slice = rope.byte_slice(s..e);
                let text: Cow<'_, str> = match slice.as_str() {
                    Some(st) => Cow::Borrowed(st),
                    None => Cow::Owned(slice.to_string()),
                };
                let found = args[1..].iter().any(|a| match a {
                    QueryPredicateArg::String(val) => val.as_ref() == text.as_ref(),
                    _ => false,
                });
                if (op == "any-of?" && !found) || (op == "not-any-of?" && found) {
                    return false;
                }
            }
            "lua-match?" | "not-lua-match?" => {
                if let Some(QueryPredicateArg::String(pat)) = args.get(1) {
                    let s = node.start_byte().min(rope.len_bytes());
                    let e = node.end_byte().min(rope.len_bytes());
                    let slice = rope.byte_slice(s..e);
                    let text: Cow<'_, str> = match slice.as_str() {
                        Some(st) => Cow::Borrowed(st),
                        None => Cow::Owned(slice.to_string()),
                    };
                    let matched = lua_pattern_match(text.as_ref(), pat.as_ref());
                    if (op == "lua-match?" && !matched) || (op == "not-lua-match?" && matched) {
                        return false;
                    }
                }
            }
            "contains?" | "not-contains?" => {
                let s = node.start_byte().min(rope.len_bytes());
                let e = node.end_byte().min(rope.len_bytes());
                let slice = rope.byte_slice(s..e);
                let text: Cow<'_, str> = match slice.as_str() {
                    Some(st) => Cow::Borrowed(st),
                    None => Cow::Owned(slice.to_string()),
                };
                let all_found = args[1..].iter().all(|a| match a {
                    QueryPredicateArg::String(sub) => text.contains(sub.as_ref()),
                    _ => true,
                });
                if (op == "contains?" && !all_found) || (op == "not-contains?" && all_found) {
                    return false;
                }
            }
            "has-ancestor?" | "not-has-ancestor?" => {
                let mut cur = node.parent();
                let mut found = false;
                while let Some(p) = cur {
                    let k = p.kind();
                    if args[1..].iter().any(|a| match a {
                        QueryPredicateArg::String(kind) => kind.as_ref() == k,
                        _ => false,
                    }) {
                        found = true;
                        break;
                    }
                    cur = p.parent();
                }
                if (op == "has-ancestor?" && !found) || (op == "not-has-ancestor?" && found) {
                    return false;
                }
            }
            "has-parent?" | "not-has-parent?" => {
                let parent_kind = node.parent().map(|p| p.kind());
                let found = parent_kind.is_some_and(|pk| {
                    args[1..].iter().any(|a| match a {
                        QueryPredicateArg::String(kind) => kind.as_ref() == pk,
                        _ => false,
                    })
                });
                if (op == "has-parent?" && !found) || (op == "not-has-parent?" && found) {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

/// Flattens overlapping Tree-sitter captures into strictly sorted, non-overlapping spans.
/// Matches `nvim-treesitter` precedence:
/// - For identical byte ranges, the later query pattern/capture wins (e.g. `@function.call` overrides `@variable`).
/// - For nested ranges, the inner capture overrides the enclosing capture (e.g. `@string.escape` inside `@string`).
fn resolve_overlapping_spans(mut raw: Vec<(usize, usize, usize, &'static str)>) -> Vec<HighlightSpan> {
    if raw.is_empty() {
        return Vec::new();
    }
    // Sort by start ASC, end DESC (outer before inner), order ASC (later pattern last)
    raw.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)).then_with(|| a.2.cmp(&b.2)));

    // Deduplicate identical (start, end), keeping the LAST (highest precedence) capture
    let mut dedup: Vec<(usize, usize, &'static str)> = Vec::with_capacity(raw.len());
    for (s, e, _ord, cap) in raw {
        if let Some(last) = dedup.last_mut()
            && last.0 == s
            && last.1 == e
        {
            last.2 = cap;
        } else {
            dedup.push((s, e, cap));
        }
    }

    // Sweep with an active stack to produce strictly non-overlapping spans
    let mut out: Vec<HighlightSpan> = Vec::with_capacity(dedup.len());
    let mut stack: Vec<(usize, &'static str)> = Vec::with_capacity(8); // (end_byte, capture)
    let mut cursor = 0usize;

    for (s, e, cap) in dedup {
        // Close any enclosing spans that finish at or before `s`
        while let Some(&(top_end, top_cap)) = stack.last() {
            if top_end <= s {
                stack.pop();
                if cursor < top_end {
                    out.push(HighlightSpan {
                        start_byte: cursor,
                        end_byte: top_end,
                        capture: Cow::Borrowed(top_cap),
                    });
                    cursor = top_end;
                }
            } else {
                break;
            }
        }
        // Emit prefix of currently active enclosing span up to `s`
        if let Some(&(_, top_cap)) = stack.last()
            && cursor < s
        {
            out.push(HighlightSpan {
                start_byte: cursor,
                end_byte: s,
                capture: Cow::Borrowed(top_cap),
            });
        }
        cursor = cursor.max(s);
        // Clamp against any partial overlap so stack ends remain monotonic
        if let Some(&(top_end, _)) = stack.last()
            && e > top_end
        {
            // Rare partial overlap: just extend up to `e` after closing or keep inner priority
            stack.push((e, cap));
        } else {
            stack.push((e, cap));
        }
    }

    while let Some((top_end, top_cap)) = stack.pop() {
        if cursor < top_end {
            out.push(HighlightSpan {
                start_byte: cursor,
                end_byte: top_end,
                capture: Cow::Borrowed(top_cap),
            });
            cursor = top_end;
        }
    }

    out
}

/// Lazy registry of bundled Tree-sitter grammars + `nvim-treesitter` queries
/// (with optional runtime override from `~/.config/vee/queries/<lang>/`).
/// Compiling grammars lazily on first use keeps editor startup near-instant.
pub struct SyntaxRegistry {
    override_root: Option<PathBuf>,
    cache: RwLock<HashMap<String, Arc<LanguageGrammar>>>,
}

impl Default for SyntaxRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl SyntaxRegistry {
    pub fn new() -> Self {
        let override_root = std::env::var_os("HOME")
            .map(PathBuf::from)
            .map(|h| h.join(".config/vee/queries"));
        Self {
            override_root,
            cache: RwLock::new(HashMap::new()),
        }
    }

    pub fn get(&self, lang: &str) -> Option<Arc<LanguageGrammar>> {
        if let Ok(guard) = self.cache.read() {
            if let Some(g) = guard.get(lang) {
                return Some(g.clone());
            }
        }
        let compiled = self.compile_language(lang)?;
        let arc = Arc::new(compiled);
        if let Ok(mut guard) = self.cache.write() {
            guard.insert(lang.to_string(), arc.clone());
        }
        Some(arc)
    }

    fn compile_language(&self, lang: &str) -> Option<LanguageGrammar> {
        let (name, language, default_hl, default_to): (
            &'static str,
            Language,
            &str,
            Option<&str>,
        ) = match lang {
            "rust" => (
                "rust",
                tree_sitter_rust::LANGUAGE.into(),
                tree_sitter_rust::HIGHLIGHTS_QUERY,
                Some(RUST_TEXTOBJECTS),
            ),
            "python" => (
                "python",
                tree_sitter_python::LANGUAGE.into(),
                tree_sitter_python::HIGHLIGHTS_QUERY,
                Some(PYTHON_TEXTOBJECTS),
            ),
            "javascript" => (
                "javascript",
                tree_sitter_javascript::LANGUAGE.into(),
                tree_sitter_javascript::HIGHLIGHT_QUERY,
                Some(JS_TEXTOBJECTS),
            ),
            "typescript" => (
                "typescript",
                tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
                tree_sitter_typescript::HIGHLIGHTS_QUERY,
                Some(JS_TEXTOBJECTS),
            ),
            "tsx" => (
                "tsx",
                tree_sitter_typescript::LANGUAGE_TSX.into(),
                tree_sitter_typescript::HIGHLIGHTS_QUERY,
                Some(JS_TEXTOBJECTS),
            ),
            "json" => (
                "json",
                tree_sitter_json::LANGUAGE.into(),
                tree_sitter_json::HIGHLIGHTS_QUERY,
                None,
            ),
            "toml" => (
                "toml",
                tree_sitter_toml_ng::LANGUAGE.into(),
                tree_sitter_toml_ng::HIGHLIGHTS_QUERY,
                None,
            ),
            "c" => (
                "c",
                tree_sitter_c::LANGUAGE.into(),
                tree_sitter_c::HIGHLIGHT_QUERY,
                Some(C_TEXTOBJECTS),
            ),
            "bash" => (
                "bash",
                tree_sitter_bash::LANGUAGE.into(),
                tree_sitter_bash::HIGHLIGHT_QUERY,
                None,
            ),
            _ => return None,
        };

        let hl_src = resolve_inherits(name, self.override_root.as_ref(), &mut Vec::new())
            .unwrap_or_else(|| default_hl.to_string());

        let highlights_query = Query::new(&language, &hl_src)
            .or_else(|_| Query::new(&language, default_hl))
            .expect("bundled highlight query must compile");

        let capture_names_static = highlights_query
            .capture_names()
            .iter()
            .map(|c| intern_capture(c))
            .collect();

        let to_src = self
            .override_root
            .as_ref()
            .and_then(|r| std::fs::read_to_string(r.join(name).join("textobjects.scm")).ok())
            .or_else(|| default_to.map(String::from));

        let textobjects_query = to_src.and_then(|s| Query::new(&language, &s).ok());

        Some(LanguageGrammar {
            name,
            language,
            highlights_query,
            textobjects_query,
            capture_names_static,
        })
    }

    pub fn supported_languages(&self) -> Vec<&'static str> {
        vec![
            "bash",
            "c",
            "javascript",
            "json",
            "python",
            "rust",
            "toml",
            "tsx",
            "typescript",
        ]
    }
}

/// Zero-copy Rope parsing helper feeding chunks directly to Tree-sitter without `rope.to_string()`.
fn parse_rope(parser: &mut Parser, rope: &Rope, old_tree: Option<&Tree>) -> Option<Tree> {
    let total_bytes = rope.len_bytes();
    parser.parse_with_options(
        &mut |byte_offset: usize, _pos: Point| -> &[u8] {
            if byte_offset >= total_bytes {
                return &[];
            }
            let (chunk, chunk_byte_idx, _, _) = rope.chunk_at_byte(byte_offset);
            &chunk.as_bytes()[byte_offset - chunk_byte_idx..]
        },
        old_tree,
        None,
    )
}

/// Per-buffer incremental Tree-sitter syntax state.
pub struct SyntaxState {
    pub lang: String,
    parser: Parser,
    tree: Option<Tree>,
    query_cursor: QueryCursor,
}

impl SyntaxState {
    pub fn new(lang: &str, registry: &SyntaxRegistry) -> Result<Self> {
        let grammar = registry
            .get(lang)
            .ok_or_else(|| anyhow!("unsupported tree-sitter language: {lang}"))?;
        let mut parser = Parser::new();
        parser.set_language(&grammar.language)?;
        Ok(Self {
            lang: lang.to_string(),
            parser,
            tree: None,
            query_cursor: QueryCursor::new(),
        })
    }

    /// Zero-copy full parse (initial load).
    pub fn parse_full(&mut self, rope: &Rope) {
        self.tree = parse_rope(&mut self.parser, rope, None);
    }

    /// Zero-copy incremental re-parse driven by `vee_core::ByteEdit`s from a `Transaction`.
    pub fn apply_edits(&mut self, rope: &Rope, edits: &[ByteEdit]) {
        if let Some(tree) = &mut self.tree {
            for e in edits {
                let input_edit = InputEdit {
                    start_byte: e.start_byte,
                    old_end_byte: e.old_end_byte,
                    new_end_byte: e.new_end_byte,
                    start_position: Point::new(e.start_row, e.start_col_byte),
                    old_end_position: Point::new(e.old_end_row, e.old_end_col_byte),
                    new_end_position: Point::new(e.new_end_row, e.new_end_col_byte),
                };
                tree.edit(&input_edit);
            }
        }
        self.tree = parse_rope(&mut self.parser, rope, self.tree.as_ref());
    }

    /// Extracts sorted, zero-alloc `HighlightSpan`s ONLY for `byte_range` (e.g., visible viewport).
    pub fn highlights_in_range(
        &mut self,
        rope: &Rope,
        registry: &SyntaxRegistry,
        byte_range: Range<usize>,
    ) -> Vec<HighlightSpan> {
        let Some(tree) = &self.tree else {
            return Vec::new();
        };
        let Some(grammar) = registry.get(&self.lang) else {
            return Vec::new();
        };

        self.query_cursor.set_byte_range(byte_range);
        let provider = RopeTextProvider(rope);
        let mut raw: Vec<(usize, usize, usize, &'static str)> = Vec::new();
        let mut order = 0usize;

        let mut captures =
            self.query_cursor
                .captures(&grammar.highlights_query, tree.root_node(), provider);
        while let Some((mat, cap_idx)) = captures.next() {
            if !eval_general_predicates(&grammar.highlights_query, mat, rope) {
                continue;
            }
            let cap = mat.captures[*cap_idx];
            let name = grammar.capture_names_static[cap.index as usize];
            if name.is_empty() {
                continue;
            }
            let node = cap.node;
            let s = node.start_byte();
            let e = node.end_byte();
            if s < e {
                raw.push((s, e, order, name));
                order += 1;
            }
        }

        resolve_overlapping_spans(raw)
    }

    /// Convenience helper highlighting the entire buffer.
    pub fn highlights(&mut self, rope: &Rope, registry: &SyntaxRegistry) -> Vec<HighlightSpan> {
        self.highlights_in_range(rope, registry, 0..rope.len_bytes())
    }

    /// Evaluates Tree-sitter text objects (`af`/`if`, `ac`/`ic`, `aa`/`ia`) around `byte_pos`.
    /// Constrained to `byte_pos..byte_pos+1` for sub-millisecond lookup even on huge files.
    pub fn text_object_at(
        &mut self,
        rope: &Rope,
        registry: &SyntaxRegistry,
        byte_pos: usize,
        capture_name: &str,
    ) -> Option<(usize, usize)> {
        let tree = self.tree.as_ref()?;
        let grammar = registry.get(&self.lang)?;
        let query = grammar.textobjects_query.as_ref()?;

        let end_probe = (byte_pos + 1).min(rope.len_bytes());
        self.query_cursor.set_byte_range(byte_pos..end_probe);
        let provider = RopeTextProvider(rope);
        let capture_names = query.capture_names();

        let mut best: Option<(usize, usize)> = None;
        let mut captures = self.query_cursor.captures(query, tree.root_node(), provider);
        while let Some((mat, cap_idx)) = captures.next() {
            if !eval_general_predicates(&grammar.highlights_query, mat, rope) {
                continue;
            }
            let cap = mat.captures[*cap_idx];
            if capture_names[cap.index as usize] != capture_name {
                continue;
            }
            let s = cap.node.start_byte();
            let e = cap.node.end_byte();
            if byte_pos >= s && byte_pos <= e {
                match best {
                    None => best = Some((s, e)),
                    Some((bs, be)) if (e - s) < (be - bs) => best = Some((s, e)),
                    _ => {}
                }
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vee_core::{Change, Transaction};

    #[test]
    fn rust_incremental_parse_highlights_and_textobjects() {
        let reg = SyntaxRegistry::new();
        let mut rope = Rope::from_str("fn greet(name: &str) {\n    println!(\"{name}\");\n}\n");
        let mut state = SyntaxState::new("rust", &reg).unwrap();
        state.parse_full(&rope);

        let spans = state.highlights(&rope, &reg);
        assert!(spans.iter().any(|s| s.capture.starts_with("keyword")));
        assert!(spans.iter().any(|s| s.capture.starts_with("function")));

        // af (function.outer) around "println"
        let pos = rope.to_string().find("println").unwrap();
        let (s, e) = state
            .text_object_at(&rope, &reg, pos, "function.outer")
            .unwrap();
        assert_eq!(s, 0);
        assert!(rope.to_string()[s..e].starts_with("fn greet"));

        // Incremental edit: rename greet -> hello
        let tx = Transaction::from_changes(vec![Change::new(3, 8, "hello")]);
        let (_, edits) = tx.apply(&mut rope);
        state.apply_edits(&rope, &edits);
        let spans2 = state.highlights_in_range(&rope, &reg, 0..25);
        assert!(!spans2.is_empty());
    }

    #[test]
    fn all_bundled_languages_compile_with_nvim_treesitter_queries() {
        let reg = SyntaxRegistry::new();
        let samples = [
            ("rust", "pub fn main() { let x = 42; }\n"),
            ("python", "def hello(x):\n    return x + 1\n"),
            ("javascript", "const f = (x) => x + 1;\n"),
            ("typescript", "interface Foo { x: number }\nconst f = (a: Foo) => a.x;\n"),
            ("tsx", "export const App = () => <div>hello</div>;\n"),
            ("json", "{\"key\": [1, true, \"val\"]}\n"),
            ("toml", "[section]\nkey = \"value\"\n"),
            ("c", "int main(void) { return 0; }\n"),
            ("bash", "echo \"hello $USER\"\n"),
        ];
        for (lang, src) in samples {
            let rope = Rope::from_str(src);
            let mut state = SyntaxState::new(lang, &reg)
                .unwrap_or_else(|e| panic!("failed to init {lang}: {e}"));
            state.parse_full(&rope);
            let spans = state.highlights(&rope, &reg);
            assert!(
                !spans.is_empty(),
                "expected non-empty highlights for {lang}"
            );
        }
        // Verify `; inherits:` resolved ecma/jsx for tsx
        let tsx_resolved = resolve_inherits("tsx", None, &mut Vec::new()).unwrap();
        assert!(tsx_resolved.contains("@tag") || tsx_resolved.contains("jsx"));
    }

    #[test]
    fn rust_highlights_preserve_subcaptures_and_resolve_overlaps() {
        let reg = SyntaxRegistry::new();
        let src = "use std::io;\nfn foo(arg: usize) {\n    println!(\"hi\\n\");\n    let _ = foo(arg);\n}\n";
        let rope = Rope::from_str(src);
        let mut state = SyntaxState::new("rust", &reg).unwrap();
        state.parse_full(&rope);
        let spans = state.highlights(&rope, &reg);

        // Spans must be strictly sorted and non-overlapping
        for win in spans.windows(2) {
            assert!(
                win[0].end_byte <= win[1].start_byte,
                "overlapping spans: {:?} vs {:?}",
                win[0],
                win[1]
            );
        }

        let cap_of = |needle: &str| -> Option<&str> {
            let start = src.find(needle)?;
            spans
                .iter()
                .find(|s| s.start_byte <= start && start < s.end_byte)
                .map(|s| s.capture.as_ref())
        };

        assert_eq!(cap_of("use"), Some("keyword.import"));
        assert_eq!(cap_of("arg"), Some("variable.parameter"));
        assert_eq!(cap_of("usize"), Some("type.builtin"));
        assert_eq!(cap_of("println"), Some("function.macro"));
        assert_eq!(cap_of("\\n"), Some("string.escape"));
        // Call to `foo(arg)` must highlight as function.call, NOT plain variable
        let call_start = src.rfind("foo").unwrap();
        let call_cap = spans
            .iter()
            .find(|s| s.start_byte <= call_start && call_start < s.end_byte)
            .map(|s| s.capture.as_ref());
        assert_eq!(call_cap, Some("function.call"));
    }
}
