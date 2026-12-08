use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use anyhow::{Result, anyhow};
use ropey::Rope;
use tree_sitter::{
    InputEdit, Language, Node, Parser, Point, Query, QueryCursor, StreamingIterator, TextProvider,
    Tree,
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

/// Maps any Tree-sitter capture name to a static root category to avoid per-span `String` allocations.
#[inline]
fn intern_capture(name: &str) -> &'static str {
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
        _ => "",
    }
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
        let mut spans = Vec::new();

        let mut captures =
            self.query_cursor
                .captures(&grammar.highlights_query, tree.root_node(), provider);
        while let Some((mat, cap_idx)) = captures.next() {
            let cap = mat.captures[*cap_idx];
            let name = grammar.capture_names_static[cap.index as usize];
            if name.is_empty() {
                continue;
            }
            let node = cap.node;
            spans.push(HighlightSpan {
                start_byte: node.start_byte(),
                end_byte: node.end_byte(),
                capture: Cow::Borrowed(name),
            });
        }

        if !spans.is_sorted_by_key(|s| (s.start_byte, s.end_byte)) {
            spans.sort_unstable_by_key(|s| (s.start_byte, s.end_byte));
        }
        spans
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
}
