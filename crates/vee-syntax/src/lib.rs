use std::collections::HashMap;
use std::path::PathBuf;

use anyhow::{Result, anyhow};
use ropey::Rope;
use tree_sitter::{
    InputEdit, Language, Parser, Point, Query, QueryCursor, StreamingIterator, Tree,
};
use vee_core::{ByteEdit, HighlightSpan};

const RUST_TEXTOBJECTS: &str = include_str!("../../../runtime/queries/rust/textobjects.scm");
const PYTHON_TEXTOBJECTS: &str = include_str!("../../../runtime/queries/python/textobjects.scm");
const JS_TEXTOBJECTS: &str = include_str!("../../../runtime/queries/javascript/textobjects.scm");
const C_TEXTOBJECTS: &str = include_str!("../../../runtime/queries/c/textobjects.scm");

pub struct LanguageGrammar {
    pub name: &'static str,
    pub language: Language,
    pub highlights_query: Query,
    pub textobjects_query: Option<Query>,
}

/// Registry of bundled Tree-sitter grammars + `nvim-treesitter` queries
/// (with optional runtime override from `~/.config/vee/queries/<lang>/`).
pub struct SyntaxRegistry {
    grammars: HashMap<String, LanguageGrammar>,
}

impl Default for SyntaxRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl SyntaxRegistry {
    pub fn new() -> Self {
        let mut grammars = HashMap::new();
        let override_root = std::env::var_os("HOME")
            .map(PathBuf::from)
            .map(|h| h.join(".config/vee/queries"));

        let specs: Vec<(&'static str, Language, &str, Option<&str>)> = vec![
            (
                "rust",
                tree_sitter_rust::LANGUAGE.into(),
                tree_sitter_rust::HIGHLIGHTS_QUERY,
                Some(RUST_TEXTOBJECTS),
            ),
            (
                "python",
                tree_sitter_python::LANGUAGE.into(),
                tree_sitter_python::HIGHLIGHTS_QUERY,
                Some(PYTHON_TEXTOBJECTS),
            ),
            (
                "javascript",
                tree_sitter_javascript::LANGUAGE.into(),
                tree_sitter_javascript::HIGHLIGHT_QUERY,
                Some(JS_TEXTOBJECTS),
            ),
            (
                "typescript",
                tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
                tree_sitter_typescript::HIGHLIGHTS_QUERY,
                Some(JS_TEXTOBJECTS),
            ),
            (
                "tsx",
                tree_sitter_typescript::LANGUAGE_TSX.into(),
                tree_sitter_typescript::HIGHLIGHTS_QUERY,
                Some(JS_TEXTOBJECTS),
            ),
            (
                "json",
                tree_sitter_json::LANGUAGE.into(),
                tree_sitter_json::HIGHLIGHTS_QUERY,
                None,
            ),
            (
                "toml",
                tree_sitter_toml_ng::LANGUAGE.into(),
                tree_sitter_toml_ng::HIGHLIGHTS_QUERY,
                None,
            ),
            (
                "c",
                tree_sitter_c::LANGUAGE.into(),
                tree_sitter_c::HIGHLIGHT_QUERY,
                Some(C_TEXTOBJECTS),
            ),
            (
                "bash",
                tree_sitter_bash::LANGUAGE.into(),
                tree_sitter_bash::HIGHLIGHT_QUERY,
                None,
            ),
        ];

        for (name, lang, default_hl, default_to) in specs {
            let hl_src = override_root
                .as_ref()
                .and_then(|r| std::fs::read_to_string(r.join(name).join("highlights.scm")).ok())
                .unwrap_or_else(|| default_hl.to_string());

            let highlights_query = Query::new(&lang, &hl_src)
                .or_else(|_| Query::new(&lang, default_hl))
                .expect("bundled highlight query must compile");

            let to_src = override_root
                .as_ref()
                .and_then(|r| std::fs::read_to_string(r.join(name).join("textobjects.scm")).ok())
                .or_else(|| default_to.map(String::from));

            let textobjects_query = to_src.and_then(|s| Query::new(&lang, &s).ok());

            grammars.insert(
                name.to_string(),
                LanguageGrammar {
                    name,
                    language: lang,
                    highlights_query,
                    textobjects_query,
                },
            );
        }

        Self { grammars }
    }

    pub fn get(&self, lang: &str) -> Option<&LanguageGrammar> {
        self.grammars.get(lang)
    }

    pub fn supported_languages(&self) -> Vec<&str> {
        let mut v: Vec<&str> = self.grammars.keys().map(String::as_str).collect();
        v.sort_unstable();
        v
    }
}

/// Per-buffer incremental Tree-sitter syntax state.
pub struct SyntaxState {
    pub lang: String,
    parser: Parser,
    tree: Option<Tree>,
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
        })
    }

    /// Full parse (initial load).
    pub fn parse_full(&mut self, rope: &Rope) {
        let text = rope.to_string();
        self.tree = self.parser.parse(&text, None);
    }

    /// Incremental re-parse driven by `vee_core::ByteEdit`s from a `Transaction`.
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
        let text = rope.to_string();
        self.tree = self.parser.parse(&text, self.tree.as_ref());
    }

    /// Extracts sorted `HighlightSpan`s for the given byte range (or whole buffer).
    pub fn highlights(&self, rope: &Rope, registry: &SyntaxRegistry) -> Vec<HighlightSpan> {
        let Some(tree) = &self.tree else {
            return Vec::new();
        };
        let Some(grammar) = registry.get(&self.lang) else {
            return Vec::new();
        };

        let source = rope.to_string();
        let bytes = source.as_bytes();
        let mut cursor = QueryCursor::new();
        let capture_names = grammar.highlights_query.capture_names();
        let mut spans = Vec::new();

        let mut captures = cursor.captures(&grammar.highlights_query, tree.root_node(), bytes);
        while let Some((mat, cap_idx)) = captures.next() {
            let cap = mat.captures[*cap_idx];
            let node = cap.node;
            let name = capture_names[cap.index as usize];
            spans.push(HighlightSpan {
                start_byte: node.start_byte(),
                end_byte: node.end_byte(),
                capture: name.to_string(),
            });
        }

        spans.sort_by_key(|s| (s.start_byte, s.end_byte));
        spans
    }

    /// Evaluates Tree-sitter text objects (`af`/`if`, `ac`/`ic`, `aa`/`ia`) around `byte_pos`.
    /// Returns `(start_byte, end_byte)` of the smallest enclosing matching node.
    pub fn text_object_at(
        &self,
        rope: &Rope,
        registry: &SyntaxRegistry,
        byte_pos: usize,
        capture_name: &str,
    ) -> Option<(usize, usize)> {
        let tree = self.tree.as_ref()?;
        let grammar = registry.get(&self.lang)?;
        let query = grammar.textobjects_query.as_ref()?;

        let source = rope.to_string();
        let bytes = source.as_bytes();
        let mut cursor = QueryCursor::new();
        let capture_names = query.capture_names();

        let mut best: Option<(usize, usize)> = None;
        let mut captures = cursor.captures(query, tree.root_node(), bytes);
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
        let spans2 = state.highlights(&rope, &reg);
        assert!(!spans2.is_empty());
    }
}
