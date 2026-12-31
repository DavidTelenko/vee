use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use anyhow::{Result, anyhow};
use ropey::Rope;
use tree_sitter::{
    InputEdit, Language, Node, Parser, Point, Query, QueryCursor, QueryMatch, QueryPredicateArg,
    StreamingIterator, TextProvider, Tree,
};
use vee_core::{ByteEdit, HighlightSpan};

pub mod manager;

pub use manager::{
    DEFAULT_QUERIES_BRANCH, DEFAULT_QUERIES_REPO, InstallEvent, ParserSpec, default_cache_dir,
    default_parser_install_dir, default_query_install_dir, load_or_fetch_catalog,
    parser_lib_extension,
};

/// Configuration for `SyntaxRegistry`.
#[derive(Debug, Clone)]
pub struct SyntaxConfig {
    /// Tree-sitter languages to auto-install on startup when missing from `parser_dirs`.
    /// Any compiled parser already present in `parser_dirs` is always loaded and used even if not listed here.
    pub ensure_installed: Vec<String>,
    /// Ordered directories searched for compiled `<lang>.so` (or `.dylib` / `.dll`) parsers.
    pub parser_dirs: Vec<PathBuf>,
    /// Ordered directories searched for `<lang>/<query>.scm` files.
    pub query_dirs: Vec<PathBuf>,
}

impl Default for SyntaxConfig {
    fn default() -> Self {
        Self {
            ensure_installed: Vec::new(),
            parser_dirs: default_parser_dirs(),
            query_dirs: default_query_dirs(),
        }
    }
}

pub fn default_parser_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(dir) = manager::default_parser_install_dir() {
        dirs.push(dir);
    }
    dirs
}

pub fn default_query_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(cfg) = manager::vee_config_dir() {
        dirs.push(cfg.join("queries"));
    }
    if let Some(data_queries) = manager::default_query_install_dir()
        && !dirs.contains(&data_queries)
    {
        dirs.push(data_queries);
    }
    dirs
}

/// Rewrites Neovim-specific `(#set! @cap key @cap2)` directives (e.g. URL metadata in
/// `markdown_inline`, `typst`, `vimdoc`) to `(#nvim-set! ...)` so `tree-sitter` Rust's
/// built-in `#set!` validator does not reject capture-valued arguments.
fn sanitize_nvim_query(src: &str) -> Cow<'_, str> {
    if !src.contains("(#set! @") {
        return Cow::Borrowed(src);
    }
    Cow::Owned(src.replace("(#set! @", "(#nvim-set! @"))
}

fn compile_query_from_dirs(
    lang: &str,
    filename: &str,
    language: &Language,
    query_dirs: &[PathBuf],
) -> Option<Query> {
    for start_idx in 0..query_dirs.len() {
        let slice = &query_dirs[start_idx..];
        if !slice[0].join(lang).join(filename).is_file() {
            continue;
        }
        if let Some(src) = resolve_inherits(lang, filename, slice, &mut Vec::new()) {
            let sanitized = sanitize_nvim_query(&src);
            if let Ok(q) = Query::new(language, &sanitized) {
                return Some(q);
            }
        }
    }
    None
}

fn read_query_file(lang: &str, filename: &str, query_dirs: &[PathBuf]) -> Option<String> {
    for dir in query_dirs {
        let p = dir.join(lang).join(filename);
        if let Ok(content) = std::fs::read_to_string(&p) {
            return Some(content);
        }
    }
    None
}

/// Resolves `nvim-treesitter` `; inherits: a,b` header directives recursively.
fn resolve_inherits(
    lang: &str,
    filename: &str,
    query_dirs: &[PathBuf],
    visited: &mut Vec<String>,
) -> Option<String> {
    if visited.iter().any(|v| v == lang) {
        return Some(String::new());
    }
    visited.push(lang.to_string());

    let raw = read_query_file(lang, filename, query_dirs)?;

    let mut out = String::new();
    if let Some(first_line) = raw.lines().next() {
        let trimmed = first_line.trim();
        if let Some(rest) = trimmed.strip_prefix("; inherits:") {
            for parent in rest.split(',') {
                let parent = parent.trim().trim_matches(|c| c == '(' || c == ')');
                if !parent.is_empty()
                    && let Some(parent_src) =
                        resolve_inherits(parent, filename, query_dirs, visited)
                {
                    out.push_str(&parent_src);
                    out.push('\n');
                }
            }
        }
    }
    out.push_str(&raw);
    Some(out)
}

#[cfg(unix)]
fn load_compiled_language(lang: &str, parser_dirs: &[PathBuf]) -> Option<(Language, usize)> {
    let ext = if cfg!(target_os = "macos") {
        "dylib"
    } else {
        "so"
    };
    let sym_name = format!("tree_sitter_{}", lang.replace('-', "_"));
    let c_sym = CString::new(sym_name).ok()?;

    for dir in parser_dirs {
        let path = dir.join(format!("{lang}.{ext}"));
        if !path.is_file() {
            continue;
        }
        if let Some(loaded) = dlopen_language(&path, &c_sym) {
            return Some(loaded);
        }
    }
    None
}

#[cfg(unix)]
fn dlopen_language(path: &Path, c_sym: &CString) -> Option<(Language, usize)> {
    let c_path = CString::new(path.to_str()?).ok()?;
    // SAFETY: `c_path` and `c_sym` are valid NUL-terminated strings; we validate the returned
    // `TSLanguage` pointer and ABI version before constructing `tree_sitter::Language`.
    unsafe {
        let handle = libc::dlopen(c_path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        if handle.is_null() {
            let err_ptr = libc::dlerror();
            let err_str = if err_ptr.is_null() {
                "unknown dlopen error".to_string()
            } else {
                std::ffi::CStr::from_ptr(err_ptr)
                    .to_string_lossy()
                    .into_owned()
            };
            tracing::warn!(
                target: "vee_syntax",
                path = %path.display(),
                error = %err_str,
                "failed to dlopen tree-sitter parser"
            );
            return None;
        }
        let sym = libc::dlsym(handle, c_sym.as_ptr());
        if sym.is_null() {
            tracing::warn!(
                target: "vee_syntax",
                path = %path.display(),
                symbol = %c_sym.to_string_lossy(),
                "tree-sitter parser symbol not found"
            );
            libc::dlclose(handle);
            return None;
        }
        type LangFn = unsafe extern "C" fn() -> *const tree_sitter::ffi::TSLanguage;
        let func: LangFn = std::mem::transmute(sym);
        let raw = func();
        if raw.is_null() {
            tracing::warn!(
                target: "vee_syntax",
                path = %path.display(),
                "tree-sitter parser symbol returned null TSLanguage"
            );
            libc::dlclose(handle);
            return None;
        }
        let language = Language::from_raw(raw);
        let abi = language.abi_version();
        if !(tree_sitter::MIN_COMPATIBLE_LANGUAGE_VERSION..=tree_sitter::LANGUAGE_VERSION)
            .contains(&abi)
        {
            tracing::warn!(
                target: "vee_syntax",
                path = %path.display(),
                abi = abi,
                min_abi = tree_sitter::MIN_COMPATIBLE_LANGUAGE_VERSION,
                max_abi = tree_sitter::LANGUAGE_VERSION,
                "incompatible tree-sitter parser ABI version"
            );
            libc::dlclose(handle);
            return None;
        }
        Some((language, handle as usize))
    }
}

#[cfg(windows)]
fn load_compiled_language(lang: &str, parser_dirs: &[PathBuf]) -> Option<(Language, usize)> {
    let sym_name = format!("tree_sitter_{}", lang.replace('-', "_"));
    let c_sym = CString::new(sym_name).ok()?;

    // Neovim on Windows compiles PE DLL parsers with a `.so` extension in `nvim-data/site/parser`,
    // while standalone Windows builds use `.dll`. Try both.
    for dir in parser_dirs {
        for ext in ["dll", "so"] {
            let path = dir.join(format!("{lang}.{ext}"));
            if !path.is_file() {
                continue;
            }
            if let Some(loaded) = load_library_language(&path, &c_sym) {
                return Some(loaded);
            }
        }
    }
    None
}

#[cfg(windows)]
fn load_library_language(path: &Path, c_sym: &CString) -> Option<(Language, usize)> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryW(lpLibFileName: *const u16) -> *mut c_void;
        fn GetProcAddress(hModule: *mut c_void, lpProcName: *const i8) -> *const c_void;
        fn FreeLibrary(hLibModule: *mut c_void) -> i32;
    }

    let os_path = vee_core::path::to_os_path(path);
    let wide_path: Vec<u16> = os_path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    // SAFETY: `wide_path` is NUL-terminated UTF-16 and `c_sym` is NUL-terminated ASCII/UTF-8;
    // we validate the returned `TSLanguage` pointer and ABI version before constructing `Language`.
    unsafe {
        let handle = LoadLibraryW(wide_path.as_ptr());
        if handle.is_null() {
            tracing::warn!(
                target: "vee_syntax",
                path = %path.display(),
                "LoadLibraryW failed for tree-sitter parser"
            );
            return None;
        }
        let sym = GetProcAddress(handle, c_sym.as_ptr());
        if sym.is_null() {
            tracing::warn!(
                target: "vee_syntax",
                path = %path.display(),
                symbol = %c_sym.to_string_lossy(),
                "tree-sitter parser symbol not found"
            );
            FreeLibrary(handle);
            return None;
        }
        type LangFn = unsafe extern "C" fn() -> *const tree_sitter::ffi::TSLanguage;
        let func: LangFn = std::mem::transmute(sym);
        let raw = func();
        if raw.is_null() {
            tracing::warn!(
                target: "vee_syntax",
                path = %path.display(),
                "tree-sitter parser symbol returned null TSLanguage"
            );
            FreeLibrary(handle);
            return None;
        }
        let language = Language::from_raw(raw);
        let abi = language.abi_version();
        if !(tree_sitter::MIN_COMPATIBLE_LANGUAGE_VERSION..=tree_sitter::LANGUAGE_VERSION)
            .contains(&abi)
        {
            tracing::warn!(
                target: "vee_syntax",
                path = %path.display(),
                abi = abi,
                "incompatible tree-sitter parser ABI version"
            );
            FreeLibrary(handle);
            return None;
        }
        Some((language, handle as usize))
    }
}

#[cfg(not(any(unix, windows)))]
fn load_compiled_language(_lang: &str, _parser_dirs: &[PathBuf]) -> Option<(Language, usize)> {
    None
}

pub struct LanguageGrammar {
    pub name: String,
    pub language: Language,
    pub highlights_query: Query,
    injections_query: OnceLock<Option<Query>>,
    textobjects_query: OnceLock<Option<Query>>,
    query_dirs: Vec<PathBuf>,
    /// Pre-interned static capture names mapped by capture index for zero-alloc highlighting.
    capture_names_static: Vec<&'static str>,
}

impl LanguageGrammar {
    pub fn injections_query(&self) -> Option<&Query> {
        if !matches!(
            self.name.as_str(),
            "markdown"
                | "typst"
                | "vimdoc"
                | "html"
                | "svelte"
                | "vue"
                | "astro"
                | "angular"
                | "blade"
                | "heex"
                | "eex"
                | "djot"
                | "superhtml"
        ) {
            return None;
        }
        self.injections_query
            .get_or_init(|| {
                compile_query_from_dirs(
                    &self.name,
                    "injections.scm",
                    &self.language,
                    &self.query_dirs,
                )
            })
            .as_ref()
    }

    pub fn textobjects_query(&self) -> Option<&Query> {
        self.textobjects_query
            .get_or_init(|| {
                compile_query_from_dirs(
                    &self.name,
                    "textobjects.scm",
                    &self.language,
                    &self.query_dirs,
                )
            })
            .as_ref()
    }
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
        "string.special"
        | "string.special.symbol"
        | "string.special.url"
        | "string.special.path" => {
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
        "markup.heading" => return "markup.heading",
        "markup.heading.1" => return "markup.heading.1",
        "markup.heading.2" => return "markup.heading.2",
        "markup.heading.3" => return "markup.heading.3",
        "markup.heading.4" => return "markup.heading.4",
        "markup.heading.5" => return "markup.heading.5",
        "markup.heading.6" => return "markup.heading.6",
        "markup.strong" => return "markup.strong",
        "markup.italic" => return "markup.italic",
        "markup.strikethrough" => return "markup.strikethrough",
        "markup.quote" => return "markup.quote",
        "markup.link" => return "markup.link",
        "markup.link.label" => return "markup.link.label",
        "markup.link.url" => return "markup.link.url",
        "markup.raw" => return "markup.raw",
        "markup.raw.block" => return "markup.raw.block",
        "markup.list" => return "markup.list",
        "markup.list.checked" => return "markup.list.checked",
        "markup.list.unchecked" => return "markup.list.unchecked",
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
                && b[1..]
                    .iter()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'_');
        }
        "^[A-Z][A-Z0-9_]+$" => {
            return b.len() >= 2
                && b[0].is_ascii_uppercase()
                && b[1..]
                    .iter()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'_');
        }
        "^[%l_].*$" => {
            return b
                .first()
                .is_some_and(|c| c.is_ascii_lowercase() || *c == b'_');
        }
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
                let node_len = e.saturating_sub(s);
                let any_len_matches = args[1..].iter().any(|a| match a {
                    QueryPredicateArg::String(val) => val.len() == node_len,
                    _ => false,
                });
                let found = if !any_len_matches {
                    false
                } else {
                    let slice = rope.byte_slice(s..e);
                    let text: Cow<'_, str> = match slice.as_str() {
                        Some(st) => Cow::Borrowed(st),
                        None => Cow::Owned(slice.to_string()),
                    };
                    args[1..].iter().any(|a| match a {
                        QueryPredicateArg::String(val) => val.as_ref() == text.as_ref(),
                        _ => false,
                    })
                };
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
fn resolve_overlapping_spans(
    mut raw: Vec<(usize, usize, usize, &'static str)>,
) -> Vec<HighlightSpan> {
    if raw.is_empty() {
        return Vec::new();
    }
    // Sort by start ASC, end DESC (outer before inner), order ASC (later pattern last)
    raw.sort_unstable_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.cmp(&b.2))
    });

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

/// Returns the first existing compiled parser library path for `lang` across `parser_dirs`.
pub fn find_installed_parser(lang: &str, parser_dirs: &[PathBuf]) -> Option<PathBuf> {
    let exts: &[&str] = if cfg!(target_os = "windows") {
        &["dll", "so"]
    } else if cfg!(target_os = "macos") {
        &["dylib"]
    } else {
        &["so"]
    };
    for dir in parser_dirs {
        for ext in exts {
            let path = dir.join(format!("{lang}.{ext}"));
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

/// Returns languages from `desired` that do not have a compiled parser in any of `parser_dirs`,
/// preserving order and deduplicating trimmed entries.
pub fn missing_parsers<S: AsRef<str>>(desired: &[S], parser_dirs: &[PathBuf]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut missing = Vec::new();
    for raw in desired {
        let lang = raw.as_ref().trim();
        if lang.is_empty() || !seen.insert(lang.to_string()) {
            continue;
        }
        if find_installed_parser(lang, parser_dirs).is_none() {
            missing.push(lang.to_string());
        }
    }
    missing
}

/// Lazy registry of dynamically loaded compiled Tree-sitter parsers + `.scm` queries.
/// Loading parsers and compiling queries lazily on first use keeps editor startup near-instant.
pub struct SyntaxRegistry {
    configured_languages: RwLock<Vec<String>>,
    parser_dirs: Vec<PathBuf>,
    query_dirs: Vec<PathBuf>,
    cache: RwLock<HashMap<String, Arc<LanguageGrammar>>>,
    /// Keeps `dlopen` / `LoadLibraryW` handles alive for the lifetime of the registry.
    _lib_handles: Mutex<Vec<usize>>,
}

impl Default for SyntaxRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl SyntaxRegistry {
    pub fn new() -> Self {
        Self::with_config(SyntaxConfig::default())
    }

    pub fn with_config(cfg: SyntaxConfig) -> Self {
        let mut parser_dirs = cfg.parser_dirs;
        for d in default_parser_dirs() {
            if !parser_dirs.contains(&d) {
                parser_dirs.push(d);
            }
        }
        let mut query_dirs = cfg.query_dirs;
        for d in default_query_dirs() {
            if !query_dirs.contains(&d) {
                query_dirs.push(d);
            }
        }
        Self {
            configured_languages: RwLock::new(cfg.ensure_installed),
            parser_dirs,
            query_dirs,
            cache: RwLock::new(HashMap::new()),
            _lib_handles: Mutex::new(Vec::new()),
        }
    }

    pub fn get(&self, lang: &str) -> Option<Arc<LanguageGrammar>> {
        if let Ok(guard) = self.cache.read()
            && let Some(g) = guard.get(lang)
        {
            return Some(g.clone());
        }
        let (compiled, handle) = self.compile_language(lang)?;
        if let Ok(mut handles) = self._lib_handles.lock() {
            handles.push(handle);
        }
        let arc = Arc::new(compiled);
        if let Ok(mut guard) = self.cache.write() {
            guard.insert(lang.to_string(), arc.clone());
        }
        Some(arc)
    }

    /// Evicts any cached grammar for `lang`, records it in `configured_languages`, and attempts to
    /// load the compiled parser + queries immediately. Returns `true` if loaded successfully.
    pub fn enable_and_reload(&self, lang: &str) -> bool {
        if let Ok(mut langs) = self.configured_languages.write()
            && !langs.iter().any(|l| l == lang)
        {
            langs.push(lang.to_string());
        }
        if let Ok(mut cache) = self.cache.write() {
            cache.remove(lang);
        }
        self.get(lang).is_some()
    }

    /// Removes `lang` from the cache and configured list (used when uninstalling a parser).
    pub fn disable_and_unload(&self, lang: &str) {
        if let Ok(mut langs) = self.configured_languages.write() {
            langs.retain(|l| l != lang);
        }
        if let Ok(mut cache) = self.cache.write() {
            cache.remove(lang);
        }
    }

    /// Returns the first existing compiled parser library path for `lang` across `parser_dirs`.
    pub fn installed_parser_path(&self, lang: &str) -> Option<PathBuf> {
        find_installed_parser(lang, &self.parser_dirs)
    }

    pub fn is_parser_installed(&self, lang: &str) -> bool {
        self.installed_parser_path(lang).is_some()
    }

    /// Returns configured languages that do not have a compiled parser in `parser_dirs`.
    pub fn missing_languages(&self) -> Vec<String> {
        let langs = self
            .configured_languages
            .read()
            .map(|g| g.clone())
            .unwrap_or_default();
        missing_parsers(&langs, &self.parser_dirs)
    }

    pub fn parser_dirs(&self) -> &[PathBuf] {
        &self.parser_dirs
    }

    pub fn query_dirs(&self) -> &[PathBuf] {
        &self.query_dirs
    }

    fn compile_language(&self, lang: &str) -> Option<(LanguageGrammar, usize)> {
        let (language, handle) = load_compiled_language(lang, &self.parser_dirs)?;

        let highlights_query =
            compile_query_from_dirs(lang, "highlights.scm", &language, &self.query_dirs).or_else(
                || {
                    tracing::warn!(
                        target: "vee_syntax",
                        language = %lang,
                        "no valid highlights.scm query found; using empty highlight query"
                    );
                    Query::new(&language, "").ok()
                },
            )?;

        let capture_names_static = highlights_query
            .capture_names()
            .iter()
            .map(|c| intern_capture(c))
            .collect();

        Some((
            LanguageGrammar {
                name: lang.to_string(),
                language,
                highlights_query,
                injections_query: OnceLock::new(),
                textobjects_query: OnceLock::new(),
                query_dirs: self.query_dirs.clone(),
                capture_names_static,
            },
            handle,
        ))
    }

    pub fn supported_languages(&self) -> Vec<String> {
        self.configured_languages
            .read()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    /// Fast, zero-Rope snippet highlighter reusing a thread-local Tree-sitter `Parser` and
    /// `QueryCursor` (ideal for LSP hover fenced code blocks and small previews).
    pub fn highlight_str(&self, lang: &str, text: &str) -> Vec<HighlightSpan> {
        if text.is_empty() {
            return Vec::new();
        }
        let Some(grammar) = self.get(lang) else {
            return Vec::new();
        };

        struct SnippetHighlighter {
            parser: Parser,
            cursor: QueryCursor,
            last_lang: String,
        }

        thread_local! {
            static SNIPPET_HIGHLIGHTER: std::cell::RefCell<SnippetHighlighter> =
                std::cell::RefCell::new(SnippetHighlighter {
                    parser: Parser::new(),
                    cursor: QueryCursor::new(),
                    last_lang: String::new(),
                });
        }

        let bytes = text.as_bytes();
        SNIPPET_HIGHLIGHTER.with(|cell| {
            let mut hl = cell.borrow_mut();
            if hl.last_lang != lang {
                if hl.parser.set_language(&grammar.language).is_err() {
                    return Vec::new();
                }
                hl.last_lang.clear();
                hl.last_lang.push_str(lang);
            }
            let Some(tree) = hl.parser.parse(bytes, None) else {
                return Vec::new();
            };

            hl.cursor.set_byte_range(0..bytes.len());
            let mut raw: Vec<(usize, usize, usize, &'static str)> = Vec::new();
            let mut order = 0usize;
            let mut captures =
                hl.cursor
                    .captures(&grammar.highlights_query, tree.root_node(), bytes);
            while let Some((mat, cap_idx)) = captures.next() {
                if !eval_general_predicates_bytes(&grammar.highlights_query, mat, bytes) {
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
        })
    }
}

/// Zero-Rope predicate evaluator for contiguous `&[u8]` snippets (used by `SyntaxRegistry::highlight_str`).
fn eval_general_predicates_bytes(query: &Query, mat: &QueryMatch<'_, '_>, bytes: &[u8]) -> bool {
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
                let s = node.start_byte().min(bytes.len());
                let e = node.end_byte().min(bytes.len());
                let text = std::str::from_utf8(&bytes[s..e]).unwrap_or("");
                let found = args[1..].iter().any(|a| match a {
                    QueryPredicateArg::String(val) => val.as_ref() == text,
                    _ => false,
                });
                if (op == "any-of?" && !found) || (op == "not-any-of?" && found) {
                    return false;
                }
            }
            "lua-match?" | "not-lua-match?" => {
                if let Some(QueryPredicateArg::String(pat)) = args.get(1) {
                    let s = node.start_byte().min(bytes.len());
                    let e = node.end_byte().min(bytes.len());
                    let text = std::str::from_utf8(&bytes[s..e]).unwrap_or("");
                    let matched = lua_pattern_match(text, pat.as_ref());
                    if (op == "lua-match?" && !matched) || (op == "not-lua-match?" && matched) {
                        return false;
                    }
                }
            }
            "contains?" | "not-contains?" => {
                let s = node.start_byte().min(bytes.len());
                let e = node.end_byte().min(bytes.len());
                let text = std::str::from_utf8(&bytes[s..e]).unwrap_or("");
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

/// Maps fenced-code / injection language identifiers to canonical `SyntaxRegistry` names.
fn normalize_injection_lang(raw: &str) -> Cow<'_, str> {
    vee_core::normalize_language_id(raw)
}

/// Applies `nvim-treesitter` `(#offset! @cap sr sc er ec)` row/col adjustments to a node range.
fn apply_node_offset(
    node: Node<'_>,
    rope: &Rope,
    offset: Option<(isize, isize, isize, isize)>,
) -> Option<tree_sitter::Range> {
    let mut start_byte = node.start_byte();
    let mut end_byte = node.end_byte();
    let mut start_point = node.start_position();
    let mut end_point = node.end_position();

    if let Some((sr, sc, er, ec)) = offset {
        let total_lines = rope.len_lines();
        if total_lines == 0 {
            return None;
        }
        let s_row = (start_point.row as isize + sr).clamp(0, total_lines.saturating_sub(1) as isize)
            as usize;
        let e_row =
            (end_point.row as isize + er).clamp(0, total_lines.saturating_sub(1) as isize) as usize;
        let s_line_start = rope.line_to_byte(s_row);
        let s_line_len = rope.line(s_row).len_bytes();
        let s_col = (start_point.column as isize + sc).clamp(0, s_line_len as isize) as usize;
        let e_line_start = rope.line_to_byte(e_row);
        let e_line_len = rope.line(e_row).len_bytes();
        let e_col = (end_point.column as isize + ec).clamp(0, e_line_len as isize) as usize;

        start_byte = (s_line_start + s_col).min(rope.len_bytes());
        end_byte = (e_line_start + e_col).min(rope.len_bytes());
        start_point = Point::new(s_row, s_col);
        end_point = Point::new(e_row, e_col);
    }

    if start_byte >= end_byte {
        return None;
    }

    Some(tree_sitter::Range {
        start_byte,
        end_byte,
        start_point,
        end_point,
    })
}

/// Extracts `(#offset! @cap sr sc er ec)` from general predicates if present for `cap_id`.
fn query_offset_for_capture(
    query: &Query,
    pattern_index: usize,
    cap_id: u32,
) -> Option<(isize, isize, isize, isize)> {
    for pred in query.general_predicates(pattern_index) {
        if pred.operator.as_ref() != "offset!" {
            continue;
        }
        let args = pred.args.as_ref();
        if args.len() < 5 {
            continue;
        }
        if !matches!(args[0], QueryPredicateArg::Capture(id) if id == cap_id) {
            continue;
        }
        let parse_i = |arg: &QueryPredicateArg| -> Option<isize> {
            match arg {
                QueryPredicateArg::String(s) => s.as_ref().parse::<isize>().ok(),
                _ => None,
            }
        };
        if let (Some(sr), Some(sc), Some(er), Some(ec)) = (
            parse_i(&args[1]),
            parse_i(&args[2]),
            parse_i(&args[3]),
            parse_i(&args[4]),
        ) {
            return Some((sr, sc, er, ec));
        }
    }
    None
}

/// Single-line byte threshold above which Tree-sitter switches to windowed virtual-buffer
/// parsing/highlighting (parsing only the visible byte window instead of maintaining a
/// multi-megabyte single-line AST that stalls full/incremental parses and error recovery).
pub const GIANT_LINE_SYNTAX_THRESHOLD: usize = 64 * 1024;
const MAX_WINDOWED_PARSE_BYTES: usize = 16 * 1024;
const WINDOWED_PARSE_PAD_BYTES: usize = 1024;

/// Fast O(1) heuristic detecting buffers with a giant single line (> 64 KiB).
pub fn rope_has_giant_line(rope: &Rope) -> bool {
    let total_bytes = rope.len_bytes();
    if total_bytes <= GIANT_LINE_SYNTAX_THRESHOLD {
        return false;
    }
    let lines = rope.len_lines();
    if lines == 0 {
        return false;
    }
    if lines <= 16 {
        return (0..lines).any(|l| rope.line(l).len_bytes() > GIANT_LINE_SYNTAX_THRESHOLD);
    }
    if total_bytes / lines > 4_096 {
        return true;
    }
    rope.line(0).len_bytes() > GIANT_LINE_SYNTAX_THRESHOLD
        || rope.line(lines - 1).len_bytes() > GIANT_LINE_SYNTAX_THRESHOLD
}

/// Finds a clean JSON value/member boundary inside left-padding bytes `pad` so windowed
/// parsing starts cleanly at `{`, `[`, or immediately after `,`.
fn find_json_window_start(pad: &[u8]) -> Option<usize> {
    // Prefer `,{` or `,[` (start of an object/array element inside a list), skipping whitespace.
    for i in 0..pad.len() {
        if pad[i] == b',' {
            let mut j = i + 1;
            while j < pad.len() && pad[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < pad.len() && matches!(pad[j], b'{' | b'[') {
                return Some(j);
            }
        }
    }
    // Otherwise start immediately after the first `,` (e.g. `"key":val` inside a giant object).
    for i in 0..pad.len() {
        if pad[i] == b',' && i + 1 < pad.len() {
            let mut j = i + 1;
            while j < pad.len() && pad[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < pad.len() {
                return Some(j);
            }
        }
    }
    pad.iter().position(|&b| b == b'{' || b == b'[')
}

/// Finds a clean JSON value/member end inside right-padding bytes `pad` so windowed
/// parsing ends cleanly at `}`, `]`, or before `,` (avoiding unclosed trailing strings/objects).
fn find_json_window_end(pad: &[u8]) -> Option<usize> {
    for i in (0..pad.len()).rev() {
        if matches!(pad[i], b'}' | b']') {
            return Some(i + 1);
        }
    }
    pad.iter().rposition(|&b| b == b',')
}

/// Chooses synthetic `[`...`]` vs `{`...`}` wrapper for a mid-file JSON window slice.
fn json_synthetic_wrapper(slice: &str) -> (char, char) {
    let trimmed = slice.trim_start();
    if let Some(rest) = trimmed.strip_prefix('"') {
        let bytes = rest.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i] == b'"' {
                let after = rest[i + 1..].trim_start();
                if after.starts_with(':') {
                    return ('{', '}');
                }
                break;
            }
            i += 1;
        }
    }
    ('[', ']')
}

/// Finds a clean statement/tag/block boundary inside left-padding bytes `pad` for general
/// minified code (JS, TS, Rust, CSS, HTML, etc.).
fn find_code_window_start(pad: &[u8]) -> Option<usize> {
    for i in 0..pad.len() {
        if matches!(pad[i], b';' | b'\n') && i + 1 < pad.len() {
            return Some(i + 1);
        }
    }
    if let Some(i) = pad.iter().position(|&b| b == b'<') {
        return Some(i);
    }
    for i in 0..pad.len() {
        if pad[i] == b'}' && i + 1 < pad.len() {
            return Some(i + 1);
        }
    }
    None
}

/// Per-buffer incremental Tree-sitter syntax state.
pub struct SyntaxState {
    pub lang: String,
    parser: Parser,
    tree: Option<Tree>,
    windowed_mode: bool,
    query_cursor: QueryCursor,
    inj_parser: Parser,
    inj_cursor: QueryCursor,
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
            windowed_mode: false,
            query_cursor: QueryCursor::new(),
            inj_parser: Parser::new(),
            inj_cursor: QueryCursor::new(),
        })
    }

    /// Zero-copy full parse (initial load). Giant single-line buffers switch to O(viewport)
    /// windowed highlighting instead of building a multi-megabyte single-line AST.
    pub fn parse_full(&mut self, rope: &Rope) {
        if rope_has_giant_line(rope) {
            self.windowed_mode = true;
            self.tree = None;
            return;
        }
        self.windowed_mode = false;
        self.tree = parse_rope(&mut self.parser, rope, None);
    }

    /// Zero-copy incremental re-parse driven by `vee_core::ByteEdit`s from a `Transaction`.
    pub fn apply_edits(&mut self, rope: &Rope, edits: &[ByteEdit]) {
        if self.windowed_mode || rope_has_giant_line(rope) {
            self.windowed_mode = true;
            self.tree = None;
            return;
        }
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

    /// Returns `true` if a Tree-sitter syntax tree is currently parsed.
    pub fn has_tree(&self) -> bool {
        self.tree.is_some()
    }

    /// Returns `true` if this buffer uses windowed virtual-buffer highlighting for giant lines.
    pub fn is_windowed(&self) -> bool {
        self.windowed_mode
    }

    /// Returns `true` if `byte_pos` sits inside a Tree-sitter string or comment node.
    pub fn is_in_string_or_comment(&self, byte_pos: usize) -> bool {
        let Some(tree) = &self.tree else {
            return false;
        };
        let probe = byte_pos.saturating_sub(1);
        let Some(mut node) = tree.root_node().descendant_for_byte_range(probe, probe) else {
            return false;
        };
        loop {
            let k = node.kind();
            if k.contains("string") || k.contains("comment") || k == "char_literal" {
                return node.start_byte() < byte_pos && byte_pos <= node.end_byte();
            }
            match node.parent() {
                Some(p) => node = p,
                None => return false,
            }
        }
    }

    /// Tree-sitter-aware matching bracket lookup (`gm` / `%`).
    ///
    /// - When the bracket is in code, matches its syntactic sibling delimiter directly in the
    ///   AST (O(log N) lookup), ignoring brackets inside strings, char literals, and comments,
    ///   and avoiding false matches on operators like `->`, `=>`, or `a < b`.
    /// - When the bracket is inside a string/comment/char/regex literal, restricts matching to
    ///   that literal's byte range so brackets never leak out into surrounding code.
    /// - Falls back to a syntax-filtered scan when inside an `ERROR` node or incomplete parse.
    pub fn match_bracket(&self, rope: &Rope, char_pos: usize) -> Option<usize> {
        let tree = self.tree.as_ref()?;
        let len = rope.len_chars();
        if len == 0 || char_pos >= len {
            return None;
        }

        let ch0 = rope.char(char_pos);
        if is_bracket_char(ch0) {
            let b0 = rope.char_to_byte(char_pos);
            let e0 = b0 + ch0.len_utf8();
            if let Some(leaf) = tree.root_node().descendant_for_byte_range(b0, e0) {
                let in_lit = enclosing_literal_or_comment(leaf).is_some();
                let is_genuine_code_bracket = !in_lit
                    && is_delimiter_token_for_char(leaf, ch0, b0, e0)
                    && (!(ch0 == '<' || ch0 == '>')
                        || leaf.parent().is_none_or(|p| {
                            p.is_error()
                                || p.has_error()
                                || has_matching_sibling(leaf, ch0).is_some()
                        }));
                if in_lit || is_genuine_code_bracket {
                    return match_bracket_at_node(tree, rope, char_pos, ch0);
                }
            }
        }

        let line_idx = rope.char_to_line(char_pos);
        let line_end = vee_core::motion::line_last_char(rope, line_idx, false);
        for idx in char_pos..=line_end {
            let ch = rope.char(idx);
            if is_bracket_char(ch)
                && let Some(matched) = match_bracket_at_node(tree, rope, idx, ch)
            {
                return Some(matched);
            }
        }
        None
    }

    /// If `byte_pos` is inside a Tree-sitter block/container context (and not inside a string
    /// or comment), returns the 0-based start row of the innermost enclosing block node.
    pub fn enclosing_block_start_row(&self, byte_pos: usize) -> Option<usize> {
        let tree = self.tree.as_ref()?;
        if self.is_in_string_or_comment(byte_pos) {
            return None;
        }
        let probe = byte_pos.saturating_sub(1);
        let mut node = tree.root_node().descendant_for_byte_range(probe, probe)?;
        loop {
            let k = node.kind();
            let is_block = matches!(
                k,
                "block"
                    | "compound_statement"
                    | "statement_block"
                    | "declaration_list"
                    | "field_declaration_list"
                    | "enum_variant_list"
                    | "match_block"
                    | "suite"
                    | "table_constructor"
                    | "object"
                    | "array"
                    | "arguments"
                    | "parameters"
                    | "formal_parameters"
                    | "tuple_expression"
                    | "array_expression"
                    | "struct_expression"
                    | "field_initializer_list"
                    | "function_definition"
                    | "function_declaration"
                    | "if_statement"
                    | "for_statement"
                    | "while_statement"
                    | "do_statement"
                    | "class_definition"
                    | "with_statement"
                    | "try_statement"
                    | "else_clause"
                    | "elif_clause"
                    | "except_clause"
                    | "finally_clause"
            ) || k.ends_with("_block")
                || k.ends_with("_body");
            if is_block {
                let closed_at_end = node.child_count() > 0
                    && matches!(
                        node.child(node.child_count() - 1).map(|c| c.kind()),
                        Some("}" | ")" | "]" | "end")
                    );
                if byte_pos < node.end_byte() || (node.has_error() && !closed_at_end) {
                    return Some(node.start_position().row);
                }
            }
            node = node.parent()?;
        }
    }

    /// Returns `(from_line, to_line, indent_col)` (all 0-based) for the active Tree-sitter
    /// indent scope at `(line, col_char)`, mirroring `snacks.scope`'s `TSScope`.
    /// Returns `None` if no tree is parsed or no enclosing multi-line scope exists.
    pub fn indent_scope_at(
        &self,
        rope: &Rope,
        line: usize,
        col_char: usize,
    ) -> Option<(usize, usize, usize)> {
        let tree = self.tree.as_ref()?;
        let total_lines = rope.len_lines();
        if total_lines == 0 || line >= total_lines {
            return None;
        }

        let line_indent = |l: usize| -> (usize, usize, bool) {
            let slice = rope.line(l);
            let mut cols = 0usize;
            let mut bytes = 0usize;
            for ch in slice.chars() {
                match ch {
                    ' ' | '\t' => {
                        cols += 1;
                        bytes += ch.len_utf8();
                    }
                    '\n' | '\r' => return (0, 0, true),
                    _ => return (cols, bytes, false),
                }
            }
            (0, 0, true)
        };

        // Resolve target non-blank line (mirrors snacks.scope: nextnonblank, else prevnonblank)
        let (target_line, first_non_ws_byte) = {
            let (_, b, blank) = line_indent(line);
            if !blank {
                (line, b)
            } else {
                let mut found = None;
                for l in (line + 1)..total_lines.min(line + 65) {
                    let (_, lb, lblank) = line_indent(l);
                    if !lblank {
                        found = Some((l, lb));
                        break;
                    }
                }
                if found.is_none() {
                    let start = line.saturating_sub(64);
                    for l in (start..line).rev() {
                        let (_, lb, lblank) = line_indent(l);
                        if !lblank {
                            found = Some((l, lb));
                            break;
                        }
                    }
                }
                found?
            }
        };

        let root = tree.root_node();
        let root_id = root.id();
        let pt = Point::new(target_line, first_non_ws_byte);
        let mut node = root.descendant_for_point_range(pt, pt)?;
        if node.id() == root_id {
            return None;
        }

        // Cursor-column adjustment: if cursor is on leading whitespace to the left of the node,
        // walk up to the ancestor starting at or before the cursor column.
        if target_line == line {
            let line_slice = rope.line(line);
            let clamped_col = col_char.min(line_slice.len_chars());
            let cursor_byte_col = line_slice.char_to_byte(clamped_col);
            while node.id() != root_id && node.start_position().column > cursor_byte_col {
                match node.parent() {
                    Some(p) if p.id() != root_id => node = p,
                    _ => break,
                }
            }
        }

        fn node_line_range(n: Node<'_>, total_lines: usize) -> (usize, usize) {
            let from = n.start_position().row;
            let mut to = n.end_position().row;
            if n.end_position().column == 0 && to > from {
                to -= 1;
            }
            (from, to.min(total_lines.saturating_sub(1)))
        }

        fn fill_same_range<'a>(mut n: Node<'a>, root_id: usize, total_lines: usize) -> Node<'a> {
            let (u, d) = node_line_range(n, total_lines);
            while let Some(p) = n.parent() {
                if p.id() == root_id {
                    break;
                }
                let (pu, pd) = node_line_range(p, total_lines);
                if pu == u && pd == d {
                    n = p;
                } else {
                    break;
                }
            }
            n
        }

        node = fill_same_range(node, root_id, total_lines);

        // Expand upward until we reach a multi-line scope that actually has at least one
        // interior line indented deeper than the scope's own indent column.
        loop {
            let (from, to) = node_line_range(node, total_lines);
            if to > from {
                let (from_ind, _, _) = line_indent(from);
                let (to_ind, _, _) = line_indent(to);
                let indent = from_ind.min(to_ind);
                let scan_end = to.min(from + 64);
                let has_deeper = (from..=scan_end).any(|l| {
                    let (li, _, blank) = line_indent(l);
                    !blank && li > indent
                });
                if has_deeper {
                    return Some((from, to, indent));
                }
            }
            let parent = node.parent()?;
            if parent.id() == root_id {
                return None;
            }
            node = fill_same_range(parent, root_id, total_lines);
        }
    }

    /// Extracts sorted, zero-alloc `HighlightSpan`s ONLY for `byte_range` (e.g., visible viewport).
    pub fn highlights_in_range(
        &mut self,
        rope: &Rope,
        registry: &SyntaxRegistry,
        byte_range: Range<usize>,
    ) -> Vec<HighlightSpan> {
        if self.windowed_mode && self.tree.is_none() {
            return self.highlights_in_window(rope, registry, byte_range);
        }
        let Some(tree) = &self.tree else {
            return Vec::new();
        };
        let Some(grammar) = registry.get(&self.lang) else {
            return Vec::new();
        };

        self.query_cursor.set_byte_range(byte_range.clone());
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
            let s = node.start_byte().max(byte_range.start);
            let e = node.end_byte().min(byte_range.end);
            if s < e {
                raw.push((s, e, order, name));
                order += 1;
            }
        }

        // Viewport-scoped language injections (e.g. `markdown_inline` & fenced code blocks in Markdown)
        if let Some(inj_query) = grammar.injections_query() {
            let mut pending_injections: Vec<(String, tree_sitter::Range)> = Vec::new();
            let inj_cap_names = inj_query.capture_names();
            self.inj_cursor.set_byte_range(byte_range.clone());
            let mut matches =
                self.inj_cursor
                    .matches(inj_query, tree.root_node(), RopeTextProvider(rope));
            while let Some(mat) = matches.next() {
                if !eval_general_predicates(inj_query, mat, rope) {
                    continue;
                }
                let mut lang_name: Option<String> = None;
                for cap in mat.captures {
                    if inj_cap_names[cap.index as usize] == "injection.language" {
                        let s = cap.node.start_byte().min(rope.len_bytes());
                        let e = cap.node.end_byte().min(rope.len_bytes());
                        if s < e {
                            let slice = rope.byte_slice(s..e);
                            let raw_lang: Cow<'_, str> = match slice.as_str() {
                                Some(st) => Cow::Borrowed(st),
                                None => Cow::Owned(slice.to_string()),
                            };
                            lang_name = Some(normalize_injection_lang(&raw_lang).into_owned());
                        }
                    }
                }
                if lang_name.is_none() {
                    for prop in inj_query.property_settings(mat.pattern_index) {
                        if prop.key.as_ref() == "injection.language"
                            && let Some(val) = prop.value.as_ref()
                        {
                            lang_name = Some(normalize_injection_lang(val.as_ref()).into_owned());
                            break;
                        }
                    }
                }
                let Some(lang_name) = lang_name else {
                    continue;
                };
                // Skip self-injections to avoid redundant re-parses (e.g. Rust macro token_trees)
                if lang_name == self.lang {
                    continue;
                }
                for cap in mat.captures {
                    if inj_cap_names[cap.index as usize] != "injection.content" {
                        continue;
                    }
                    let offset = query_offset_for_capture(inj_query, mat.pattern_index, cap.index);
                    if let Some(ts_range) = apply_node_offset(cap.node, rope, offset)
                        && ts_range.end_byte > byte_range.start
                        && ts_range.start_byte < byte_range.end
                    {
                        pending_injections.push((lang_name.clone(), ts_range));
                    }
                }
            }

            let mut last_lang = String::new();
            for (inj_lang, ts_range) in pending_injections {
                let Some(inj_grammar) = registry.get(&inj_lang) else {
                    continue;
                };
                if last_lang != inj_lang {
                    if self.inj_parser.set_language(&inj_grammar.language).is_err() {
                        continue;
                    }
                    last_lang = inj_lang;
                }
                if self.inj_parser.set_included_ranges(&[ts_range]).is_err() {
                    continue;
                }
                let Some(inj_tree) = parse_rope(&mut self.inj_parser, rope, None) else {
                    continue;
                };
                let clip_start = byte_range.start.max(ts_range.start_byte);
                let clip_end = byte_range.end.min(ts_range.end_byte);
                if clip_start >= clip_end {
                    continue;
                }
                self.inj_cursor.set_byte_range(clip_start..clip_end);
                let mut inj_captures = self.inj_cursor.captures(
                    &inj_grammar.highlights_query,
                    inj_tree.root_node(),
                    RopeTextProvider(rope),
                );
                while let Some((mat, cap_idx)) = inj_captures.next() {
                    if !eval_general_predicates(&inj_grammar.highlights_query, mat, rope) {
                        continue;
                    }
                    let cap = mat.captures[*cap_idx];
                    let name = inj_grammar.capture_names_static[cap.index as usize];
                    if name.is_empty() {
                        continue;
                    }
                    let s = cap.node.start_byte();
                    let e = cap.node.end_byte();
                    if s < e {
                        raw.push((s, e, order, name));
                        order += 1;
                    }
                }
            }
        }

        resolve_overlapping_spans(raw)
    }

    /// Parses and highlights only a small padded byte slice around `byte_range` (at most 16 KiB),
    /// treating a giant single line's visible viewport as an independent virtual mini-buffer.
    fn highlights_in_window(
        &mut self,
        rope: &Rope,
        registry: &SyntaxRegistry,
        byte_range: Range<usize>,
    ) -> Vec<HighlightSpan> {
        let total_bytes = rope.len_bytes();
        let req_start = byte_range.start.min(total_bytes);
        let req_end = byte_range.end.min(total_bytes);
        if req_start >= req_end {
            return Vec::new();
        }
        let Some(grammar) = registry.get(&self.lang) else {
            return Vec::new();
        };

        let raw_win_start = req_start.saturating_sub(WINDOWED_PARSE_PAD_BYTES);
        let raw_win_end = req_end
            .saturating_add(WINDOWED_PARSE_PAD_BYTES)
            .min(total_bytes)
            .min(raw_win_start.saturating_add(MAX_WINDOWED_PARSE_BYTES));
        let mut win_start = rope.char_to_byte(rope.byte_to_char(raw_win_start));
        let win_end = rope.char_to_byte(rope.byte_to_char(raw_win_end));
        if win_start >= win_end {
            return Vec::new();
        }

        let mut window_text = rope.byte_slice(win_start..win_end).to_string();
        let pad_len = req_start.saturating_sub(win_start).min(window_text.len());
        let is_json = matches!(self.lang.as_str(), "json" | "jsonc");

        // Snap `win_start` forward within the left padding zone to a clean token/statement
        // boundary so Tree-sitter does not start mid-string or mid-identifier.
        if win_start > 0 && pad_len > 0 {
            let pad = &window_text.as_bytes()[..pad_len];
            let snap_offset = if is_json {
                find_json_window_start(pad)
            } else {
                find_code_window_start(pad)
            };
            if let Some(off) = snap_offset
                && off > 0
                && off < window_text.len()
                && window_text.is_char_boundary(off)
            {
                window_text.drain(..off);
                win_start += off;
            }
        }

        // Also snap `win_end` backward inside the right padding zone for JSON so the synthetic
        // closing delimiter doesn't land inside a truncated trailing string or object.
        if is_json && win_end < total_bytes {
            let right_pad_start = req_end.saturating_sub(win_start).min(window_text.len());
            if right_pad_start < window_text.len() {
                let rpad = &window_text.as_bytes()[right_pad_start..];
                if let Some(rel_end_off) = find_json_window_end(rpad) {
                    let new_len = right_pad_start + rel_end_off;
                    if new_len <= window_text.len() && window_text.is_char_boundary(new_len) {
                        window_text.truncate(new_len);
                    }
                }
            }
        }

        let slice_len = window_text.len();
        let (parse_buf, prefix_len): (Cow<'_, str>, usize) = if is_json && win_start > 0 {
            let (open, close) = json_synthetic_wrapper(&window_text);
            let mut wrapped = String::with_capacity(slice_len + 2);
            wrapped.push(open);
            wrapped.push_str(&window_text);
            wrapped.push(close);
            (Cow::Owned(wrapped), 1)
        } else {
            (Cow::Borrowed(window_text.as_str()), 0)
        };

        let bytes = parse_buf.as_bytes();
        let Some(win_tree) = self.parser.parse(bytes, None) else {
            return Vec::new();
        };

        let rel_start = prefix_len + req_start.saturating_sub(win_start).min(slice_len);
        let rel_end = prefix_len + req_end.saturating_sub(win_start).min(slice_len);
        if rel_start >= rel_end {
            return Vec::new();
        }

        self.query_cursor.set_byte_range(rel_start..rel_end);
        let mut raw: Vec<(usize, usize, usize, &'static str)> = Vec::new();
        let mut order = 0usize;
        let mut captures =
            self.query_cursor
                .captures(&grammar.highlights_query, win_tree.root_node(), bytes);
        while let Some((mat, cap_idx)) = captures.next() {
            if !eval_general_predicates_bytes(&grammar.highlights_query, mat, bytes) {
                continue;
            }
            let cap = mat.captures[*cap_idx];
            let name = grammar.capture_names_static[cap.index as usize];
            if name.is_empty() {
                continue;
            }
            let node = cap.node;
            let ns = node.start_byte();
            let ne = node.end_byte();
            if ne <= prefix_len || ns >= prefix_len + slice_len {
                continue;
            }
            let s = (win_start + ns.saturating_sub(prefix_len)).max(req_start);
            let e = (win_start + ne.saturating_sub(prefix_len).min(slice_len)).min(req_end);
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

    /// Collects all byte ranges matching `capture_name` (e.g. `"function.outer"`, `"function.inner"`,
    /// `"class.outer"`, `"parameter.inner"`, `"block.outer"`) using `textobjects.scm` when available,
    /// falling back to a language-agnostic AST node matcher when no query is installed.
    pub fn collect_text_object_ranges(
        &mut self,
        rope: &Rope,
        registry: &SyntaxRegistry,
        capture_name: &str,
    ) -> Vec<(usize, usize)> {
        let Some(tree) = self.tree.as_ref() else {
            return Vec::new();
        };

        let mut ranges: Vec<(usize, usize)> = Vec::new();
        if let Some(grammar) = registry.get(&self.lang)
            && let Some(query) = grammar.textobjects_query()
        {
            self.query_cursor.set_byte_range(0..rope.len_bytes());
            let provider = RopeTextProvider(rope);
            let capture_names = query.capture_names();
            let mut captures = self
                .query_cursor
                .captures(query, tree.root_node(), provider);
            while let Some((mat, cap_idx)) = captures.next() {
                if !eval_general_predicates(query, mat, rope) {
                    continue;
                }
                let cap = mat.captures[*cap_idx];
                if capture_names[cap.index as usize] != capture_name {
                    continue;
                }
                let s = cap.node.start_byte();
                let e = cap.node.end_byte();
                if s < e {
                    ranges.push((s, e));
                }
            }
        }

        if ranges.is_empty() {
            collect_ast_text_object_ranges(tree.root_node(), capture_name, &mut ranges);
        }

        ranges.sort_unstable();
        ranges.dedup();
        ranges
    }

    /// Evaluates Tree-sitter text objects (`af`/`if`, `ac`/`ic`, `aa`/`ia`, `ab`/`ib`) around `byte_pos`.
    /// Supports `lookahead = true` (matching `nvim-treesitter-textobjects`) and optional visual expansion.
    pub fn text_object_at(
        &mut self,
        rope: &Rope,
        registry: &SyntaxRegistry,
        byte_pos: usize,
        capture_name: &str,
        expand_from: Option<(usize, usize)>,
    ) -> Option<(usize, usize)> {
        let ranges = self.collect_text_object_ranges(rope, registry, capture_name);
        if ranges.is_empty() {
            return None;
        }

        // 1. Smallest enclosing range containing `byte_pos` (and strictly larger than `expand_from` if set)
        let mut best_enclosing: Option<(usize, usize)> = None;
        for &(s, e) in &ranges {
            let contains = if let Some((es, ee)) = expand_from {
                s <= es && e >= ee && (s < es || e > ee)
            } else {
                byte_pos >= s && byte_pos <= e
            };
            if contains {
                match best_enclosing {
                    None => best_enclosing = Some((s, e)),
                    Some((bs, be)) if (e - s) < (be - bs) => best_enclosing = Some((s, e)),
                    _ => {}
                }
            }
        }
        if best_enclosing.is_some() {
            return best_enclosing;
        }

        // 2. Lookahead: nearest range starting after `byte_pos` (smallest start, then smallest span)
        if expand_from.is_none() {
            let mut best_ahead: Option<(usize, usize)> = None;
            for &(s, e) in &ranges {
                if s > byte_pos {
                    match best_ahead {
                        None => best_ahead = Some((s, e)),
                        Some((bs, be)) if s < bs || (s == bs && (e - s) < (be - bs)) => {
                            best_ahead = Some((s, e));
                        }
                        _ => {}
                    }
                }
            }
            return best_ahead;
        }

        None
    }

    /// Finds the next (`forward = true`) or previous (`forward = false`) start (`goto_end = false`)
    /// or end (`goto_end = true`) byte offset of a Tree-sitter text object.
    pub fn text_object_jump_target(
        &mut self,
        rope: &Rope,
        registry: &SyntaxRegistry,
        byte_pos: usize,
        capture_name: &str,
        forward: bool,
        goto_end: bool,
    ) -> Option<usize> {
        let ranges = self.collect_text_object_ranges(rope, registry, capture_name);
        if ranges.is_empty() {
            return None;
        }
        let mut points: Vec<usize> = ranges
            .into_iter()
            .map(|(s, e)| {
                if goto_end {
                    e.saturating_sub(1).max(s)
                } else {
                    s
                }
            })
            .collect();
        points.sort_unstable();
        points.dedup();

        if forward {
            points.into_iter().find(|&p| p > byte_pos)
        } else {
            points.into_iter().rev().find(|&p| p < byte_pos)
        }
    }

    /// Finds `(current, neighbor)` non-overlapping byte ranges to swap for `<leader>S{a,f,c,b}` /
    /// `<leader>S{A,F,C,B}`.
    pub fn text_object_swap_pair(
        &mut self,
        rope: &Rope,
        registry: &SyntaxRegistry,
        byte_pos: usize,
        capture_name: &str,
        forward: bool,
    ) -> Option<((usize, usize), (usize, usize))> {
        let ranges = self.collect_text_object_ranges(rope, registry, capture_name);
        let cur = ranges
            .iter()
            .copied()
            .filter(|&(s, e)| byte_pos >= s && byte_pos <= e)
            .min_by_key(|&(s, e)| e - s)?;

        if forward {
            let next = ranges
                .iter()
                .copied()
                .filter(|&(s, _)| s >= cur.1)
                .min_by_key(|&(s, e)| (s, e - s))?;
            Some((cur, next))
        } else {
            let prev = ranges
                .iter()
                .copied()
                .filter(|&(_, e)| e <= cur.0)
                .max_by_key(|&(s, e)| (e, usize::MAX - (e - s)))?;
            Some((prev, cur))
        }
    }

    /// Resolves Tree-sitter tag text objects (`it` / `at`) at `byte_pos` using the parsed AST.
    /// Returns `None` when no Tree-sitter tree is loaded.
    ///
    /// When `expand_from` is `Some((sel_s, sel_e))`, returns the smallest enclosing tag range
    /// strictly larger than `sel_s..sel_e` (supporting repeated `vat` / `vit` in Visual mode).
    pub fn tag_text_object_at(
        &self,
        rope: &Rope,
        byte_pos: usize,
        inner: bool,
        expand_from: Option<(usize, usize)>,
    ) -> Option<(usize, usize)> {
        let tree = self.tree.as_ref()?;
        let total_bytes = rope.len_bytes();
        if total_bytes == 0 {
            return None;
        }
        let clamped_pos = byte_pos.min(total_bytes.saturating_sub(1));
        let root = tree.root_node();

        let start_node = match expand_from {
            Some((es, ee)) => {
                let s = es.min(total_bytes.saturating_sub(1));
                let e = ee
                    .saturating_sub(1)
                    .max(s)
                    .min(total_bytes.saturating_sub(1));
                root.descendant_for_byte_range(s, e)
            }
            None => root.descendant_for_byte_range(clamped_pos, clamped_pos),
        }?;

        let mut cur = Some(start_node);
        while let Some(node) = cur {
            if let Some(bounds) = extract_tag_element_bounds(node) {
                let cand = if inner {
                    bounds.inner
                } else {
                    Some(bounds.outer)
                };
                if let Some((cs, ce)) = cand {
                    if let Some((es, ee)) = expand_from {
                        if cs <= es && ce >= ee && (cs < es || ce > ee) {
                            return Some((cs, ce));
                        }
                    } else {
                        return Some((cs, ce));
                    }
                }
            }
            cur = node.parent();
        }

        if expand_from.is_some() {
            return None;
        }

        // Vim-style fallback: if cursor is before a tag on the same line, select the first
        // matching tag element starting on that line at or after `clamped_pos`.
        let line_idx = rope.byte_to_line(clamped_pos);
        let line_end_byte = if line_idx + 1 < rope.len_lines() {
            rope.line_to_byte(line_idx + 1)
        } else {
            total_bytes
        };
        find_first_tag_in_byte_range(root, clamped_pos, line_end_byte, inner)
    }

    /// Computes the target byte offset for `]t` (`forward = true`, tag end `>`) or
    /// `[t` (`forward = false`, tag start `<`) using the parsed Tree-sitter AST.
    pub fn tag_jump_target(&self, rope: &Rope, byte_pos: usize, forward: bool) -> Option<usize> {
        let tree = self.tree.as_ref()?;
        let total_bytes = rope.len_bytes();
        if total_bytes == 0 {
            return None;
        }
        let clamped_pos = byte_pos.min(total_bytes.saturating_sub(1));
        let root = tree.root_node();

        // 1. If cursor is inside an enclosing tag and not already at its target boundary,
        //    jump to that tag's end (`]t` == `vat<esc>`) or start (`[t` == `vato<esc>`).
        let mut cur = root.descendant_for_byte_range(clamped_pos, clamped_pos);
        while let Some(node) = cur {
            if let Some(bounds) = extract_tag_element_bounds(node) {
                if forward {
                    let end_byte = last_char_byte_before(rope, bounds.outer.1);
                    if end_byte > clamped_pos {
                        return Some(end_byte);
                    }
                } else if bounds.outer.0 < clamped_pos {
                    return Some(bounds.outer.0);
                }
                break;
            }
            cur = node.parent();
        }

        // 2. Otherwise step to the nearest tag end strictly after (for `]t`) or tag start
        //    strictly before (for `[t`) across the tree.
        let mut best: Option<usize> = None;
        collect_nearest_tag_boundary(root, rope, clamped_pos, forward, &mut best);
        best
    }
}

/// Byte bounds of a Tree-sitter markup/JSX tag element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TagElementBounds {
    /// Full outer byte range (`<tag>...</tag>`, `<br>`, `<Foo />`, `<>...</>`).
    pub outer: (usize, usize),
    /// Inner byte range between opening tag's `>` and closing tag's `<`, if paired.
    /// `None` for void/self-closing tags; `Some((p, p))` for empty paired tags (`<div></div>`).
    pub inner: Option<(usize, usize)>,
}

/// Extracts outer and optional inner byte ranges from a Tree-sitter tag element node.
/// Strips `{` and `}` delimiters from a block/body node when present.
fn inner_body_range(body: Node<'_>) -> Option<(usize, usize)> {
    let s = body.start_byte();
    let e = body.end_byte();
    if s >= e {
        return None;
    }
    let child_count = body.child_count();
    if child_count >= 2 {
        let first = body.child(0)?;
        let last = body.child(child_count - 1)?;
        if matches!(first.kind(), "{" | "(" | "[") && matches!(last.kind(), "}" | ")" | "]") {
            let inner_s = first.end_byte();
            let inner_e = last.start_byte();
            if inner_s < inner_e {
                return Some((inner_s, inner_e));
            }
            return None;
        }
    }
    Some((s, e))
}

fn find_body_node(node: Node<'_>) -> Option<Node<'_>> {
    if let Some(body) = node.child_by_field_name("body") {
        return Some(body);
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if matches!(
            child.kind(),
            "block"
                | "statement_block"
                | "compound_statement"
                | "declaration_list"
                | "field_declaration_list"
                | "class_body"
                | "interface_body"
                | "suite"
                | "do_block"
        ) {
            return Some(child);
        }
    }
    None
}

/// Language-agnostic AST fallback for Treesitter text objects (`function`, `class`, `parameter`,
/// `block`) when `textobjects.scm` is unavailable for the current language.
fn collect_ast_text_object_ranges(
    root: Node<'_>,
    capture_name: &str,
    out: &mut Vec<(usize, usize)>,
) {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        let kind = node.kind();
        match capture_name {
            "function.outer" | "function.inner" => {
                if matches!(
                    kind,
                    "function_item"
                        | "function_declaration"
                        | "function_definition"
                        | "method_definition"
                        | "method_declaration"
                        | "arrow_function"
                        | "function_expression"
                        | "closure_expression"
                        | "function_statement"
                        | "local_function"
                        | "fn_decl"
                        | "func_literal"
                ) {
                    if capture_name == "function.outer" {
                        if node.start_byte() < node.end_byte() {
                            out.push((node.start_byte(), node.end_byte()));
                        }
                    } else if let Some(body) = find_body_node(node)
                        && let Some(r) = inner_body_range(body)
                    {
                        out.push(r);
                    }
                }
            }
            "class.outer" | "class.inner" => {
                if matches!(
                    kind,
                    "class_declaration"
                        | "class_definition"
                        | "class_specifier"
                        | "struct_item"
                        | "struct_specifier"
                        | "enum_item"
                        | "trait_item"
                        | "impl_item"
                        | "interface_declaration"
                        | "type_declaration"
                ) {
                    if capture_name == "class.outer" {
                        if node.start_byte() < node.end_byte() {
                            out.push((node.start_byte(), node.end_byte()));
                        }
                    } else if let Some(body) = find_body_node(node)
                        && let Some(r) = inner_body_range(body)
                    {
                        out.push(r);
                    }
                }
            }
            "block.outer" | "block.inner" => {
                if matches!(
                    kind,
                    "block" | "statement_block" | "compound_statement" | "do_block"
                ) {
                    if capture_name == "block.outer" {
                        if node.start_byte() < node.end_byte() {
                            out.push((node.start_byte(), node.end_byte()));
                        }
                    } else if let Some(r) = inner_body_range(node) {
                        out.push(r);
                    }
                }
            }
            "parameter.outer" | "parameter.inner" => {
                if matches!(
                    kind,
                    "parameters"
                        | "formal_parameters"
                        | "parameter_list"
                        | "arguments"
                        | "argument_list"
                        | "type_parameters"
                        | "type_arguments"
                ) {
                    let mut c = node.walk();
                    for child in node.named_children(&mut c) {
                        if child.kind() == "line_comment" || child.kind() == "block_comment" {
                            continue;
                        }
                        if child.start_byte() < child.end_byte() {
                            out.push((child.start_byte(), child.end_byte()));
                        }
                    }
                }
            }
            _ => {}
        }

        let count = node.child_count();
        for i in (0..count).rev() {
            if let Some(child) = node.child(i) {
                stack.push(child);
            }
        }
    }
}

pub fn extract_tag_element_bounds(node: Node<'_>) -> Option<TagElementBounds> {
    match node.kind() {
        "element" | "script_element" | "style_element" | "template_element" | "jsx_element"
        | "tag" | "component" | "slot" => {
            let mut open = None;
            let mut close = None;
            let mut has_self_closing = false;
            let mut cur = node.walk();
            for child in node.children(&mut cur) {
                match child.kind() {
                    "start_tag"
                    | "STag"
                    | "jsx_opening_element"
                    | "start_component"
                    | "start_slot" => {
                        if open.is_none() {
                            open = Some(child);
                        }
                    }
                    "end_tag" | "ETag" | "jsx_closing_element" | "end_component" | "end_slot" => {
                        close = Some(child);
                    }
                    "self_closing_tag"
                    | "EmptyElemTag"
                    | "self_closing_component"
                    | "self_closing_slot" => {
                        has_self_closing = true;
                    }
                    _ => {}
                }
            }
            if let (Some(o), Some(c)) = (open, close)
                && o.end_byte() <= c.start_byte()
            {
                return Some(TagElementBounds {
                    outer: (node.start_byte(), node.end_byte()),
                    inner: Some((o.end_byte(), c.start_byte())),
                });
            }
            if has_self_closing || open.is_some() {
                return Some(TagElementBounds {
                    outer: (node.start_byte(), node.end_byte()),
                    inner: None,
                });
            }
            extract_jsx_fragment_bounds(node)
        }
        "jsx_fragment" => extract_jsx_fragment_bounds(node),
        "jsx_self_closing_element"
        | "self_closing_tag"
        | "EmptyElemTag"
        | "self_closing_component"
        | "self_closing_slot" => Some(TagElementBounds {
            outer: (node.start_byte(), node.end_byte()),
            inner: None,
        }),
        _ => None,
    }
}

fn extract_jsx_fragment_bounds(node: Node<'_>) -> Option<TagElementBounds> {
    let mut open_end: Option<usize> = None;
    let mut close_start: Option<usize> = None;
    let mut cur = node.walk();
    for child in node.children(&mut cur) {
        match child.kind() {
            "jsx_opening_fragment" => open_end = Some(child.end_byte()),
            "jsx_closing_fragment" => close_start = Some(child.start_byte()),
            ">" if open_end.is_none() => open_end = Some(child.end_byte()),
            "</" => close_start = Some(child.start_byte()),
            _ => {}
        }
    }
    let (os, cs) = (open_end?, close_start?);
    if os <= cs {
        Some(TagElementBounds {
            outer: (node.start_byte(), node.end_byte()),
            inner: Some((os, cs)),
        })
    } else {
        None
    }
}

fn find_first_tag_in_byte_range(
    node: Node<'_>,
    start_byte: usize,
    end_byte: usize,
    inner: bool,
) -> Option<(usize, usize)> {
    if node.end_byte() <= start_byte || node.start_byte() >= end_byte {
        return None;
    }
    if node.start_byte() >= start_byte
        && let Some(bounds) = extract_tag_element_bounds(node)
    {
        let cand = if inner {
            bounds.inner
        } else {
            Some(bounds.outer)
        };
        if let Some(range) = cand {
            return Some(range);
        }
    }
    let mut cur = node.walk();
    for child in node.children(&mut cur) {
        if let Some(found) = find_first_tag_in_byte_range(child, start_byte, end_byte, inner) {
            return Some(found);
        }
    }
    None
}

fn last_char_byte_before(rope: &Rope, end_byte: usize) -> usize {
    let clamped = end_byte.min(rope.len_bytes());
    if clamped == 0 {
        return 0;
    }
    let end_char = rope.byte_to_char(clamped);
    rope.char_to_byte(end_char.saturating_sub(1))
}

fn collect_nearest_tag_boundary(
    node: Node<'_>,
    rope: &Rope,
    byte_pos: usize,
    forward: bool,
    best: &mut Option<usize>,
) {
    if forward && node.end_byte() <= byte_pos {
        return;
    }
    if !forward && node.start_byte() >= byte_pos {
        return;
    }
    if let Some(bounds) = extract_tag_element_bounds(node) {
        if forward {
            let end_byte = last_char_byte_before(rope, bounds.outer.1);
            if end_byte > byte_pos && best.is_none_or(|b| end_byte < b) {
                *best = Some(end_byte);
            }
        } else {
            let start_byte = bounds.outer.0;
            if start_byte < byte_pos && best.is_none_or(|b| start_byte > b) {
                *best = Some(start_byte);
            }
        }
    }
    let mut cur = node.walk();
    for child in node.children(&mut cur) {
        collect_nearest_tag_boundary(child, rope, byte_pos, forward, best);
    }
}

fn is_bracket_char(ch: char) -> bool {
    vee_core::motion::BRACKET_PAIRS
        .iter()
        .any(|&(o, c)| ch == o || ch == c)
}

fn bracket_pair_for(ch: char) -> Option<(char, char)> {
    vee_core::motion::BRACKET_PAIRS
        .iter()
        .copied()
        .find(|&(o, c)| ch == o || ch == c)
}

fn is_interpolation_kind(k: &str) -> bool {
    k.contains("interpolation") || k.contains("substitution") || k == "embedded_template"
}

fn is_literal_or_comment_kind(k: &str) -> bool {
    k.contains("string")
        || k.contains("comment")
        || k.contains("char_literal")
        || k == "character"
        || k == "rune_literal"
        || k.contains("regex")
}

/// Returns the outermost enclosing string/comment/char/regex node for `node` without crossing
/// out of a template/string interpolation (code inside `${...}` returns `None`).
fn enclosing_literal_or_comment(mut node: Node<'_>) -> Option<Node<'_>> {
    let mut found = None;
    loop {
        let k = node.kind();
        if is_interpolation_kind(k) {
            return found;
        }
        if is_literal_or_comment_kind(k) {
            found = Some(node);
        }
        match node.parent() {
            Some(p) => node = p,
            None => return found,
        }
    }
}

fn is_opening_sibling(sib: Node<'_>, open: char) -> bool {
    let k = sib.kind();
    if open == '<' {
        k == "<"
    } else {
        k.len() <= 3 && k.ends_with(open)
    }
}

fn is_closing_sibling(sib: Node<'_>, close: char) -> bool {
    let k = sib.kind();
    if close == '>' {
        k == ">" || k == "/>"
    } else {
        k.len() <= 3 && k.starts_with(close)
    }
}

fn is_delimiter_token_for_char(
    leaf: Node<'_>,
    ch: char,
    start_byte: usize,
    end_byte: usize,
) -> bool {
    let Some((open, close)) = bracket_pair_for(ch) else {
        return false;
    };
    if ch == open {
        is_opening_sibling(leaf, open) && leaf.end_byte() == end_byte
    } else {
        is_closing_sibling(leaf, close)
            && (leaf.start_byte() == start_byte
                || (close == '>' && leaf.kind() == "/>" && leaf.end_byte() == end_byte))
    }
}

/// Finds the matching sibling delimiter byte offset within `leaf`'s AST parent using a
/// `TreeCursor` (linear O(children), avoiding O(n²) `prev_sibling` rescans).
fn has_matching_sibling(leaf: Node<'_>, ch: char) -> Option<usize> {
    let (open, close) = bracket_pair_for(ch)?;
    let parent = leaf.parent()?;
    if parent.is_error() || parent.kind() == "ERROR" {
        return None;
    }
    let mut cursor = parent.walk();
    if ch == open {
        cursor.goto_first_child_for_byte(leaf.start_byte())?;
        let mut depth = 1usize;
        while cursor.goto_next_sibling() {
            let sib = cursor.node();
            if is_opening_sibling(sib, open) {
                depth += 1;
            } else if is_closing_sibling(sib, close) {
                depth -= 1;
                if depth == 0 {
                    let byte = if close == '>' && sib.kind() == "/>" {
                        sib.end_byte().saturating_sub(1)
                    } else {
                        sib.start_byte()
                    };
                    return Some(byte);
                }
            }
        }
    } else {
        if !cursor.goto_first_child() {
            return None;
        }
        let target_id = leaf.id();
        let mut stack: Vec<usize> = Vec::with_capacity(4);
        loop {
            let sib = cursor.node();
            if sib.id() == target_id {
                return stack.pop();
            }
            if is_opening_sibling(sib, open) {
                stack.push(sib.end_byte().saturating_sub(open.len_utf8()));
            } else if is_closing_sibling(sib, close) {
                stack.pop();
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    None
}

fn match_bracket_at_node(tree: &Tree, rope: &Rope, start_char: usize, ch: char) -> Option<usize> {
    let start_byte = rope.char_to_byte(start_char);
    let end_byte = start_byte + ch.len_utf8();
    let leaf = tree
        .root_node()
        .descendant_for_byte_range(start_byte, end_byte)?;

    if let Some(lit) = enclosing_literal_or_comment(leaf) {
        let max_b = rope.len_bytes();
        let char_start = rope.byte_to_char(lit.start_byte().min(max_b));
        let char_end = rope.byte_to_char(lit.end_byte().min(max_b));
        return vee_core::motion::match_bracket_at_in_range(
            rope,
            start_char,
            char_start..char_end,
            |_| false,
        );
    }

    if !is_delimiter_token_for_char(leaf, ch, start_byte, end_byte) {
        return None;
    }

    // Strategy A: O(log N) AST sibling match within the enclosing syntax node.
    if let Some(target_byte) = has_matching_sibling(leaf, ch)
        && target_byte < rope.len_bytes()
    {
        return Some(rope.byte_to_char(target_byte));
    }

    // For `<` / `>`, do not fall back to whole-file text scan on well-parsed operators (e.g. `a < b`).
    if (ch == '<' || ch == '>')
        && leaf
            .parent()
            .is_some_and(|p| !p.is_error() && !p.has_error())
    {
        return None;
    }

    // Strategy B: syntax-filtered fallback scan (e.g. inside ERROR nodes or incomplete edits).
    let root = tree.root_node();
    vee_core::motion::match_bracket_at_in_range(rope, start_char, 0..rope.len_chars(), |idx| {
        let b = rope.char_to_byte(idx);
        let c = rope.char(idx);
        let e = b + c.len_utf8();
        let Some(n) = root.descendant_for_byte_range(b, e) else {
            return false;
        };
        enclosing_literal_or_comment(n).is_some() || !is_delimiter_token_for_char(n, c, b, e)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use vee_core::{Change, Transaction};

    #[test]
    fn default_paths_have_no_hardcoded_neovim_dependencies() {
        let cfg = SyntaxConfig::default();
        assert!(cfg.ensure_installed.is_empty());
        for dir in default_parser_dirs()
            .into_iter()
            .chain(default_query_dirs())
        {
            let s = dir.to_string_lossy().to_ascii_lowercase();
            assert!(
                !s.contains("nvim"),
                "found hardcoded Neovim path in default syntax dirs: {}",
                dir.display()
            );
        }
    }

    #[test]
    fn rust_incremental_parse_highlights_and_textobjects() {
        let reg = SyntaxRegistry::new();
        let Ok(mut state) = SyntaxState::new("rust", &reg) else {
            return;
        };
        let mut rope = Rope::from_str("fn greet(name: &str) {\n    println!(\"{name}\");\n}\n");
        state.parse_full(&rope);

        let spans = state.highlights(&rope, &reg);
        if spans.is_empty() {
            return;
        }
        assert!(spans.iter().any(|s| s.capture.starts_with("keyword")));
        assert!(spans.iter().any(|s| s.capture.starts_with("function")));

        // af (function.outer) around "println"
        if let Some((s, e)) = state.text_object_at(
            &rope,
            &reg,
            rope.to_string().find("println").unwrap(),
            "function.outer",
            None,
        ) {
            assert_eq!(s, 0);
            assert!(rope.to_string()[s..e].starts_with("fn greet"));
        }

        // Incremental edit: rename greet -> hello
        let tx = Transaction::from_changes(vec![Change::new(3, 8, "hello")]);
        let (_, edits) = tx.apply(&mut rope);
        state.apply_edits(&rope, &edits);
        let spans2 = state.highlights_in_range(&rope, &reg, 0..25);
        assert!(!spans2.is_empty());
    }

    #[test]
    fn all_neovim_configured_languages_load_and_highlight() {
        let reg = SyntaxRegistry::new();
        let samples = [
            ("bash", "echo \"hello $USER\"\n"),
            ("c", "int main(void) { return 0; }\n"),
            ("c3", "fn int main() { return 0; }\n"),
            ("caddy", "example.com {\n    respond \"Hello\"\n}\n"),
            ("comment", "TODO: fix this bug\n"),
            ("cpp", "int main() { std::vector<int> v; return 0; }\n"),
            ("css", "body { color: #ff0000; }\n"),
            ("diff", "--- a/foo\n+++ b/foo\n@@ -1 +1 @@\n-old\n+new\n"),
            ("go", "package main\nfunc main() { println(42) }\n"),
            ("javascript", "const f = (x) => x + 1;\n"),
            ("jsdoc", "/** @param {string} name */\n"),
            ("json", "{\"key\": [1, true, \"val\"]}\n"),
            ("lua", "local function greet(x) return x end\n"),
            ("markdown", "# Heading\n\nSome **bold** text.\n"),
            ("markdown_inline", "Some **bold** and `code` text\n"),
            ("nu", "def main [] { echo \"hi\" }\n"),
            ("python", "def hello(x):\n    return x + 1\n"),
            ("regex", "^[a-z]+\\d{2,4}$\n"),
            ("rust", "pub fn main() { let x = 42; }\n"),
            ("sql", "SELECT id, name FROM users WHERE active = 1;\n"),
            ("toml", "[section]\nkey = \"value\"\n"),
            ("tsx", "export const App = () => <div>hello</div>;\n"),
            (
                "typescript",
                "interface Foo { x: number }\nconst f = (a: Foo) => a.x;\n",
            ),
            ("typst", "= Heading\n*bold* and $x + 1$\n"),
            ("vim", "let g:foo = 1\necho g:foo\n"),
            ("vimdoc", "*my-tag*  Some |link| here.\n"),
            ("yaml", "name: vee\nversion: 1\n"),
            ("zig", "pub fn main() void { const x: u32 = 1; _ = x; }\n"),
        ];
        let mut failures = Vec::new();
        let mut tested = 0usize;
        let parser_exts: &[&str] = if cfg!(target_os = "windows") {
            &["dll", "so"]
        } else if cfg!(target_os = "macos") {
            &["dylib"]
        } else {
            &["so"]
        };
        for (lang, src) in samples {
            let has_parser_on_disk = reg.parser_dirs.iter().any(|dir| {
                parser_exts
                    .iter()
                    .any(|ext| dir.join(format!("{lang}.{ext}")).is_file())
            });
            if !has_parser_on_disk {
                continue;
            }
            tested += 1;
            let rope = Rope::from_str(src);
            let mut state = match SyntaxState::new(lang, &reg) {
                Ok(s) => s,
                Err(e) => {
                    failures.push(format!("{lang}: init error {e}"));
                    continue;
                }
            };
            state.parse_full(&rope);
            let spans = state.highlights(&rope, &reg);
            if spans.is_empty() {
                let g = reg.get(lang).unwrap();
                failures.push(format!(
                    "{lang}: empty highlights (patterns={})",
                    g.highlights_query.pattern_count()
                ));
            }
        }
        if tested == 0 {
            return;
        }
        assert!(failures.is_empty(), "failures: {failures:#?}");
        // Verify `; inherits:` resolved ecma/jsx for tsx when tsx queries are installed
        if let Some(tsx_resolved) =
            resolve_inherits("tsx", "highlights.scm", &reg.query_dirs, &mut Vec::new())
        {
            assert!(tsx_resolved.contains("@tag") || tsx_resolved.contains("jsx"));
        }

        // Verify `ensure_installed` is NOT an allowlist: installed parsers not listed in `ensure_installed`
        // are still loaded and used.
        if reg.is_parser_installed("rust") && reg.is_parser_installed("python") {
            let configured = SyntaxRegistry::with_config(SyntaxConfig {
                ensure_installed: vec!["rust".into()],
                ..SyntaxConfig::default()
            });
            assert!(configured.get("rust").is_some());
            assert!(
                configured.get("python").is_some(),
                "installed parser not listed in `ensure_installed` must still be usable"
            );
        }
    }

    #[test]
    fn missing_parsers_detects_only_uninstalled_languages_and_deduplicates() {
        let dir =
            std::env::temp_dir().join(format!("vee-syntax-missing-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ext = parser_lib_extension();
        std::fs::write(dir.join(format!("rust.{ext}")), b"").unwrap();
        std::fs::write(dir.join(format!("python.{ext}")), b"").unwrap();

        let desired = vec![
            "rust".to_string(),
            " zig ".to_string(),
            "".to_string(),
            "python".to_string(),
            "zig".to_string(),
            "go".to_string(),
        ];
        assert_eq!(
            missing_parsers(&desired, std::slice::from_ref(&dir)),
            vec!["zig".to_string(), "go".to_string()]
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rust_highlights_preserve_subcaptures_and_resolve_overlaps() {
        let reg = SyntaxRegistry::new();
        let Ok(mut state) = SyntaxState::new("rust", &reg) else {
            return;
        };
        let src = "use std::io;\nfn foo(arg: usize) {\n    println!(\"hi\\n\");\n    let _ = foo(arg);\n}\n";
        let rope = Rope::from_str(src);
        state.parse_full(&rope);
        let spans = state.highlights(&rope, &reg);
        if spans.is_empty() {
            return;
        }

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

    #[test]
    fn markdown_highlights_include_inline_and_fenced_code_injections() {
        let reg = SyntaxRegistry::new();
        let Ok(mut state) = SyntaxState::new("markdown", &reg) else {
            return;
        };
        let src = concat!(
            "---\n",
            "title: hello\n",
            "---\n",
            "# Heading\n\n",
            "Some **bold**, *italic*, ~~strike~~, `inline_code`, and [link](https://example.com).\n\n",
            "> A blockquote\n\n",
            "- [x] Done item\n",
            "- [ ] Todo item\n\n",
            "```rust\n",
            "fn main() { let x = 42; }\n",
            "```\n",
        );
        let rope = Rope::from_str(src);
        state.parse_full(&rope);
        let spans = state.highlights(&rope, &reg);
        if spans.is_empty() {
            return;
        }

        // Spans must remain strictly sorted and non-overlapping after merging injections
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

        assert_eq!(cap_of("Heading"), Some("markup.heading.1"));
        assert_eq!(cap_of("bold"), Some("markup.strong"));
        assert_eq!(cap_of("italic"), Some("markup.italic"));
        assert_eq!(cap_of("strike"), Some("markup.strikethrough"));
        assert_eq!(cap_of("inline_code"), Some("markup.raw"));
        assert_eq!(cap_of("link"), Some("markup.link.label"));
        assert_eq!(cap_of("https://example.com"), Some("markup.link.url"));
        assert_eq!(cap_of("[x]"), Some("markup.list.checked"));
        assert_eq!(cap_of("[ ]"), Some("markup.list.unchecked"));
        assert_eq!(cap_of("A blockquote"), Some("markup.quote"));
        // Fenced Rust code block receives injected Rust highlights!
        assert_eq!(cap_of("fn main"), Some("keyword.function"));
        assert_eq!(cap_of("42"), Some("number"));
        // YAML frontmatter receives injected YAML highlights!
        assert_eq!(cap_of("title"), Some("property"));
    }

    #[test]
    fn indent_scope_at_detects_nested_lua_and_python_scopes() {
        let reg = SyntaxRegistry::new();

        // Lua nested tables (matching snacks.scope behavior)
        if let Ok(mut lua_state) = SyntaxState::new("lua", &reg) {
            let lua_src = concat!(
                "return {\n",            // 0
                "  opts = function()\n", // 1
                "    return {\n",        // 2
                "      options = {\n",   // 3
                "        icons = 1,\n",  // 4
                "        disabl = {\n",  // 5
                "          stat = 1,\n", // 6
                "        },\n",          // 7
                "      },\n",            // 8
                "    }\n",               // 9
                "  end,\n",              // 10
                "}\n",                   // 11
            );
            let rope = Rope::from_str(lua_src);
            lua_state.parse_full(&rope);

            // Cursor on `o` of `options = {` -> scope covers lines 3..=8 at indent 6
            assert_eq!(lua_state.indent_scope_at(&rope, 3, 6), Some((3, 8, 6)));
            // Cursor on `icons = 1,` -> same `options` scope (3..=8, indent 6)
            assert_eq!(lua_state.indent_scope_at(&rope, 4, 8), Some((3, 8, 6)));
            // Cursor on `stat = 1,` -> inner `disabl` scope (5..=7, indent 8)
            assert_eq!(lua_state.indent_scope_at(&rope, 6, 10), Some((5, 7, 8)));
        }

        // Python indent-based blocks (no closing braces)
        if let Ok(mut py_state) = SyntaxState::new("python", &reg) {
            let py_src = "def foo():\n    x = 1\n    y = 2\n\ndef bar():\n    return 0\n";
            let rope = Rope::from_str(py_src);
            py_state.parse_full(&rope);
            assert_eq!(py_state.indent_scope_at(&rope, 1, 4), Some((0, 2, 0)));
            assert_eq!(py_state.indent_scope_at(&rope, 5, 4), Some((4, 5, 0)));
        }
    }

    fn test_syntax_registry() -> SyntaxRegistry {
        let mut cfg = SyntaxConfig::default();
        let vendored_queries = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../vendor/nvim-treesitter/runtime/queries");
        if vendored_queries.is_dir() && !cfg.query_dirs.contains(&vendored_queries) {
            cfg.query_dirs.push(vendored_queries);
        }
        SyntaxRegistry::with_config(cfg)
    }

    #[test]
    fn match_bracket_ignores_strings_chars_and_comments_in_rust() {
        let reg = test_syntax_registry();
        let Ok(mut st) = SyntaxState::new("rust", &reg) else {
            return;
        };
        let src = concat!(
            "fn demo(v: Vec<Option<i32>>) -> bool {\n",
            "    let a = \"}\";\n",
            "    let b = \"{\";\n",
            "    let c = '}';\n",
            "    let d = r#\"}}}\"#;\n",
            "    // } unmatched in comment\n",
            "    /* { unmatched in block comment */\n",
            "    let s = \"hello (world) }\";\n",
            "    let t = \"{\"; if 1 < 2 {\n",
            "        return v.len() > 0;\n",
            "    }\n",
            "    true\n",
            "}\n",
        );
        let rope = Rope::from_str(src);
        st.parse_full(&rope);

        let fn_open = src.find("bool {").unwrap() + 5;
        let fn_close = src.rfind('}').unwrap();
        assert_eq!(st.match_bracket(&rope, fn_open), Some(fn_close));
        assert_eq!(st.match_bracket(&rope, fn_close), Some(fn_open));

        // Brackets inside a string match within the string and never leak out.
        let inner_open = src.find("(world)").unwrap();
        let inner_close = inner_open + 6;
        assert_eq!(st.match_bracket(&rope, inner_open), Some(inner_close));
        assert_eq!(st.match_bracket(&rope, inner_close), Some(inner_open));
        let stray_in_str = src.find("(world) }").unwrap() + 8;
        assert_eq!(st.match_bracket(&rope, stray_in_str), None);

        // Angle brackets in generics match, while `->` and `<` in `1 < 2` do not match bogus `>`.
        let vec_lt = src.find("Vec<").unwrap() + 3;
        let vec_gt = src.find(">>)").unwrap() + 1;
        assert_eq!(st.match_bracket(&rope, vec_lt), Some(vec_gt));
        assert_eq!(st.match_bracket(&rope, vec_gt), Some(vec_lt));

        // Cursor at start of `    let t = "{"; if 1 < 2 {` skips unmatched `"{` and `1 < 2`,
        // matching the `if` block's `{` -> `}`!
        let if_line_start = src.find("    let t =").unwrap();
        let if_close = src.find("    }\n").unwrap() + 4;
        assert_eq!(st.match_bracket(&rope, if_line_start), Some(if_close));

        // Cursor on `>` of `->` skips operator and matches `{` of `fn demo`.
        let arrow_gt = src.find("->").unwrap() + 1;
        assert_eq!(st.match_bracket(&rope, arrow_gt), Some(fn_close));
    }

    #[test]
    fn match_bracket_on_real_editor_rs_last_line() {
        let reg = test_syntax_registry();
        let Ok(mut st) = SyntaxState::new("rust", &reg) else {
            return;
        };
        let editor_rs =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../vee-editor/src/editor.rs");
        let Ok(src) = std::fs::read_to_string(&editor_rs) else {
            return;
        };
        let rope = Rope::from_str(&src);
        st.parse_full(&rope);

        let last_brace_byte = src.rfind('}').expect("editor.rs ends with }");
        let last_brace_char = rope.byte_to_char(last_brace_byte);
        let matched_open = st
            .match_bracket(&rope, last_brace_char)
            .expect("last } in editor.rs must match opening {");
        let open_line = rope.char_to_line(matched_open);
        let open_line_text = rope.line(open_line).to_string();
        assert!(
            open_line_text.contains("mod tests"),
            "expected last `}}` to jump to `mod tests {{`, got line {}: {:?}",
            open_line + 1,
            open_line_text
        );
        // Round-trip back from `mod tests {` lands on the last `}`.
        assert_eq!(st.match_bracket(&rope, matched_open), Some(last_brace_char));
    }

    #[test]
    fn tag_text_object_html_nested_void_empty_and_jumps() {
        let reg = test_syntax_registry();
        let Ok(mut st) = SyntaxState::new("html", &reg) else {
            return;
        };
        let src = "<section><div><span>hi</span><br><p></p></div></section>";
        let rope = Rope::from_str(src);
        st.parse_full(&rope);

        // Inside <span>hi</span>
        let hi_pos = src.find("hi").unwrap();
        let inner = st.tag_text_object_at(&rope, hi_pos, true, None).unwrap();
        assert_eq!(&src[inner.0..inner.1], "hi");
        let outer = st.tag_text_object_at(&rope, hi_pos, false, None).unwrap();
        assert_eq!(&src[outer.0..outer.1], "<span>hi</span>");

        // Repeated vit expansion: hi -> <span>hi</span><br><p></p> -> <div>...</div>
        let exp1 = st
            .tag_text_object_at(&rope, hi_pos, true, Some(inner))
            .unwrap();
        assert_eq!(&src[exp1.0..exp1.1], "<span>hi</span><br><p></p>");
        let exp2 = st
            .tag_text_object_at(&rope, hi_pos, true, Some(exp1))
            .unwrap();
        assert_eq!(
            &src[exp2.0..exp2.1],
            "<div><span>hi</span><br><p></p></div>"
        );

        // Repeated vat expansion: <span>hi</span> -> <div>...</div> -> <section>...</section>
        let oexp1 = st
            .tag_text_object_at(&rope, hi_pos, false, Some(outer))
            .unwrap();
        assert_eq!(
            &src[oexp1.0..oexp1.1],
            "<div><span>hi</span><br><p></p></div>"
        );
        let oexp2 = st
            .tag_text_object_at(&rope, hi_pos, false, Some(oexp1))
            .unwrap();
        assert_eq!(&src[oexp2.0..oexp2.1], src);

        // HTML void tag <br>: `at` selects `<br>`, `it` walks up to enclosing `<div>`
        let br_pos = src.find("<br>").unwrap() + 1;
        let br_outer = st.tag_text_object_at(&rope, br_pos, false, None).unwrap();
        assert_eq!(&src[br_outer.0..br_outer.1], "<br>");
        let br_inner = st.tag_text_object_at(&rope, br_pos, true, None).unwrap();
        assert_eq!(&src[br_inner.0..br_inner.1], "<span>hi</span><br><p></p>");

        // Empty tag <p></p>: `it` returns zero-width range between `>` and `<`
        let p_pos = src.find("<p></p>").unwrap() + 1;
        let p_inner = st.tag_text_object_at(&rope, p_pos, true, None).unwrap();
        assert_eq!(p_inner.0, p_inner.1);
        assert_eq!(&src[p_inner.0..p_inner.0 + 4], "</p>");

        // ]t and [t jumps
        let span_end = st.tag_jump_target(&rope, hi_pos, true).unwrap();
        assert_eq!(span_end, src.find("</span>").unwrap() + "</span>".len() - 1);
        let span_start = st.tag_jump_target(&rope, hi_pos, false).unwrap();
        assert_eq!(span_start, src.find("<span>").unwrap());
        // Pressing [t again at `<span>` steps to parent `<div>`
        let div_start = st.tag_jump_target(&rope, span_start, false).unwrap();
        assert_eq!(div_start, src.find("<div>").unwrap());
    }

    #[test]
    fn tag_text_object_tsx_fragments_and_self_closing_and_xml() {
        let reg = test_syntax_registry();
        if let Ok(mut st) = SyntaxState::new("tsx", &reg) {
            let src = "const C = () => (<><div><Icon />hello</div></>);\n";
            let rope = Rope::from_str(src);
            st.parse_full(&rope);

            let hello_pos = src.find("hello").unwrap();
            let inner = st.tag_text_object_at(&rope, hello_pos, true, None).unwrap();
            assert_eq!(&src[inner.0..inner.1], "<Icon />hello");
            let div_outer = st
                .tag_text_object_at(&rope, hello_pos, false, None)
                .unwrap();
            assert_eq!(&src[div_outer.0..div_outer.1], "<div><Icon />hello</div>");

            // Expand outward from <div>...</div> to JSX fragment <>...</>
            let frag_inner = st
                .tag_text_object_at(&rope, hello_pos, true, Some(inner))
                .unwrap();
            assert_eq!(&src[frag_inner.0..frag_inner.1], "<div><Icon />hello</div>");
            let frag_outer = st
                .tag_text_object_at(&rope, hello_pos, false, Some(div_outer))
                .unwrap();
            assert_eq!(
                &src[frag_outer.0..frag_outer.1],
                "<><div><Icon />hello</div></>"
            );

            // Self-closing <Icon />: `at` selects `<Icon />`, `it` skips to enclosing `<div>`
            let icon_pos = src.find("Icon").unwrap();
            let icon_outer = st.tag_text_object_at(&rope, icon_pos, false, None).unwrap();
            assert_eq!(&src[icon_outer.0..icon_outer.1], "<Icon />");
            let icon_inner = st.tag_text_object_at(&rope, icon_pos, true, None).unwrap();
            assert_eq!(&src[icon_inner.0..icon_inner.1], "<Icon />hello");

            // Forward-on-line lookup from `const` selects the fragment on that line
            let line_outer = st.tag_text_object_at(&rope, 0, false, None).unwrap();
            assert_eq!(
                &src[line_outer.0..line_outer.1],
                "<><div><Icon />hello</div></>"
            );
        }

        if let Ok(mut st) = SyntaxState::new("xml", &reg) {
            let src = "<svg><g><rect width=\"10\"/></g></svg>";
            let rope = Rope::from_str(src);
            st.parse_full(&rope);

            let rect_pos = src.find("rect").unwrap();
            let rect_outer = st.tag_text_object_at(&rope, rect_pos, false, None).unwrap();
            assert_eq!(&src[rect_outer.0..rect_outer.1], "<rect width=\"10\"/>");
            let g_inner = st.tag_text_object_at(&rope, rect_pos, true, None).unwrap();
            assert_eq!(&src[g_inner.0..g_inner.1], "<rect width=\"10\"/>");
            let g_outer = st
                .tag_text_object_at(&rope, rect_pos, false, Some(rect_outer))
                .unwrap();
            assert_eq!(&src[g_outer.0..g_outer.1], "<g><rect width=\"10\"/></g>");
        }
    }

    #[test]
    fn giant_single_line_uses_windowed_syntax_highlighting() {
        let mut json = String::with_capacity(120_000);
        json.push('[');
        for i in 0..3_000 {
            if i > 0 {
                json.push(',');
            }
            json.push_str(&format!("{{\"id\":{i},\"name\":\"item_{i}\",\"ok\":true}}"));
        }
        json.push(']');
        let rope = Rope::from_str(&json);
        assert!(rope_has_giant_line(&rope));

        let small = Rope::from_str("fn main() {\n    println!(\"hi\");\n}\n");
        assert!(!rope_has_giant_line(&small));

        let reg = test_syntax_registry();
        if let Ok(mut st) = SyntaxState::new("json", &reg) {
            st.parse_full(&rope);
            assert!(st.is_windowed());
            assert!(!st.has_tree());
            let mid = rope.len_bytes() / 2;
            let spans = st.highlights_in_range(&rope, &reg, mid..(mid + 4_096));
            assert!(
                !spans.is_empty(),
                "windowed highlighting must produce syntax spans inside giant one-liner"
            );
            assert!(
                spans
                    .iter()
                    .all(|sp| sp.start_byte >= mid && sp.end_byte <= mid + 4_096),
                "windowed highlight spans must stay clamped to requested viewport range"
            );
            // Also verify giant minified JSON object (`{"k0":0,"k1":1,...}`) highlights cleanly
            let mut obj = String::with_capacity(120_000);
            obj.push('{');
            for i in 0..5_000 {
                if i > 0 {
                    obj.push(',');
                }
                obj.push_str(&format!("\"key_{i}\":{i}"));
            }
            obj.push('}');
            let obj_rope = Rope::from_str(&obj);
            st.parse_full(&obj_rope);
            let omid = obj_rope.len_bytes() / 2;
            let ospans = st.highlights_in_range(&obj_rope, &reg, omid..(omid + 4_096));
            assert!(
                !ospans.is_empty(),
                "windowed highlighting must produce syntax spans inside giant JSON object"
            );
        }
    }

    #[test]
    fn dotenv_files_receive_identical_highlighting_to_sh() {
        let env_lang = vee_core::detect_language_from_path(Path::new(".env")).unwrap();
        let env_local_lang = vee_core::detect_language_from_path(Path::new(".env.local")).unwrap();
        let sh_lang = vee_core::detect_language_from_path(Path::new("script.sh")).unwrap();
        assert_eq!(env_lang, sh_lang);
        assert_eq!(env_local_lang, sh_lang);
        assert_eq!(env_lang, "bash");

        let reg = test_syntax_registry();
        if let (Ok(mut env_state), Ok(mut sh_state)) = (
            SyntaxState::new(env_lang, &reg),
            SyntaxState::new(sh_lang, &reg),
        ) {
            let src = "# App environment\nAPP_ENV=production\nAPI_URL=\"https://example.com/$APP_ENV\"\nexport DEBUG=1\n";
            let rope = Rope::from_str(src);
            env_state.parse_full(&rope);
            sh_state.parse_full(&rope);
            let env_spans = env_state.highlights(&rope, &reg);
            let sh_spans = sh_state.highlights(&rope, &reg);
            assert!(
                !env_spans.is_empty(),
                ".env should produce bash Tree-sitter highlights"
            );
            assert_eq!(env_spans, sh_spans);
        }
    }
}
