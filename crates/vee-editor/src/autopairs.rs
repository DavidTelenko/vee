//! `nvim-autopairs`-compatible auto-closing pairs + smart `<CR>` indentation
//! in brackets and Tree-sitter block contexts.

use ropey::Rope;
use vee_core::{Change, Cursor, Transaction};

use crate::config::AutopairsConfig;

/// Returns the matching closing delimiter for an auto-paired opener.
pub fn closing_pair(ch: char) -> Option<char> {
    match ch {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '"' => Some('"'),
        '\'' => Some('\''),
        '`' => Some('`'),
        _ => None,
    }
}

/// Returns `true` if `(open, close)` is a bracket pair (`()`, `[]`, `{}`).
pub fn is_bracket_pair(open: char, close: char) -> bool {
    matches!((open, close), ('(', ')') | ('[', ']') | ('{', '}'))
}

/// Returns `true` if `(open, close)` is any auto-paired delimiter (bracket or quote).
pub fn is_any_pair(open: char, close: char) -> bool {
    closing_pair(open) == Some(close)
}

/// Returns `true` if `ch` is a closing bracket (`)`, `]`, `}`).
pub fn is_closing_bracket(ch: char) -> bool {
    matches!(ch, ')' | ']' | '}')
}

/// Returns `true` if `ch` is a quote delimiter (`"`, `'`, `` ` ``).
pub fn is_quote(ch: char) -> bool {
    matches!(ch, '"' | '\'' | '`')
}

/// Leading whitespace (spaces and tabs) of `line_idx` in `rope`.
pub fn line_leading_indent(rope: &Rope, line_idx: usize) -> String {
    if line_idx >= rope.len_lines() {
        return String::new();
    }
    let mut out = String::new();
    for ch in rope.line(line_idx).chars() {
        if ch == ' ' || ch == '\t' {
            out.push(ch);
        } else {
            break;
        }
    }
    out
}

/// Detects the current buffer's indentation unit (`"\t"` or `" ".repeat(n)`) by inspecting
/// up to the first 200 non-empty lines. Falls back to `default_tab_size` spaces.
pub fn detect_indent_unit(rope: &Rope, default_tab_size: usize) -> String {
    let mut tab_lines = 0usize;
    let mut space_lines = 0usize;
    let mut space_width_counts = [0usize; 9]; // indices 1..=8
    let mut prev_spaces: Option<usize> = None;

    let max_lines = rope.len_lines().min(200);
    for line_idx in 0..max_lines {
        let line = rope.line(line_idx);
        let mut first_non_ws = None;
        let mut leading_tabs = 0usize;
        let mut leading_spaces = 0usize;
        for ch in line.chars() {
            match ch {
                '\t' if leading_spaces == 0 => leading_tabs += 1,
                ' ' if leading_tabs == 0 => leading_spaces += 1,
                '\n' | '\r' => break,
                _ => {
                    first_non_ws = Some(ch);
                    break;
                }
            }
        }
        if first_non_ws.is_none() {
            continue;
        }
        if leading_tabs > 0 {
            tab_lines += 1;
            prev_spaces = None;
        } else if leading_spaces > 0 {
            space_lines += 1;
            if let Some(prev) = prev_spaces {
                let delta = leading_spaces.abs_diff(prev);
                if (2..=8).contains(&delta) {
                    space_width_counts[delta] += 2; // weight deltas higher
                }
            } else if (2..=8).contains(&leading_spaces) {
                space_width_counts[leading_spaces] += 1;
            }
            prev_spaces = Some(leading_spaces);
        } else {
            prev_spaces = Some(0);
        }
    }

    if tab_lines > space_lines && tab_lines > 0 {
        return "\t".to_string();
    }
    if space_lines > 0 {
        // Prefer standard widths (2, 4, 8) when tied, otherwise highest count in 2..=8
        let mut best_w = 0usize;
        let mut best_c = 0usize;
        for w in [2usize, 4, 8, 3, 6, 5, 7] {
            if space_width_counts[w] > best_c {
                best_c = space_width_counts[w];
                best_w = w;
            }
        }
        if best_w > 0 {
            return " ".repeat(best_w);
        }
    }
    " ".repeat(default_tab_size.max(1))
}

fn char_before(rope: &Rope, pos: usize) -> Option<char> {
    if pos == 0 || pos > rope.len_chars() {
        return None;
    }
    Some(rope.char(pos - 1))
}

fn char_at(rope: &Rope, pos: usize) -> Option<char> {
    if pos >= rope.len_chars() {
        return None;
    }
    Some(rope.char(pos))
}

/// Returns `true` if the remainder of the current line after `pos` has more `close` than `open`
/// brackets (`enable_check_bracket_line` from `nvim-autopairs`).
fn has_unmatched_closer_on_line(rope: &Rope, pos: usize, open: char, close: char) -> bool {
    let line_idx = rope.char_to_line(pos.min(rope.len_chars()));
    let line_start = rope.line_to_char(line_idx);
    let col = pos.saturating_sub(line_start);
    let mut balance = 0i32;
    for ch in rope.line(line_idx).chars().skip(col) {
        if ch == '\n' || ch == '\r' {
            break;
        }
        if ch == open {
            balance += 1;
        } else if ch == close {
            balance -= 1;
            if balance < 0 {
                return true;
            }
        }
    }
    false
}

/// Result of planning an autopairs character insertion across all cursors.
pub struct AutopairEditPlan {
    pub tx: Transaction,
    /// Exact post-transaction cursor positions (1 per input cursor).
    pub next_cursors: Vec<usize>,
    /// True if any cursor performed a pair-insert or moveright skip-over.
    pub handled: bool,
}

/// Plans typing `ch` in Insert mode with `nvim-autopairs` semantics across all cursors.
pub fn plan_char_input(
    rope: &Rope,
    cursors: &[Cursor],
    ch: char,
    cfg: &AutopairsConfig,
    in_string_or_comment: impl Fn(usize) -> bool,
) -> AutopairEditPlan {
    let mut changes: Vec<Change> = Vec::new();
    let mut next_cursors: Vec<usize> = Vec::with_capacity(cursors.len());
    let mut delta: isize = 0;
    let mut handled = false;

    for c in cursors {
        let pos = c.head.min(rope.len_chars());
        let prev = char_before(rope, pos);
        let next = char_at(rope, pos);

        // 1. Closing bracket moveright skip-over (`)`, `]`, `}`)
        if cfg.enable_moveright && is_closing_bracket(ch) && next == Some(ch) {
            next_cursors.push((pos as isize + delta + 1) as usize);
            handled = true;
            continue;
        }

        // 2. Quotes (`"`, `'`, `` ` ``)
        if is_quote(ch) {
            let escaped = prev == Some('\\');
            // Moveright skip-over when cursor sits right before the same quote
            if cfg.enable_moveright && !escaped && next == Some(ch) {
                next_cursors.push((pos as isize + delta + 1) as usize);
                handled = true;
                continue;
            }
            let skip_pair = escaped
                || next.is_some_and(|n| n.is_alphanumeric() || n == '_')
                || (ch == '\''
                    && prev.is_some_and(|p| p.is_alphanumeric() || matches!(p, '_' | '&' | '\'')))
                || (cfg.check_ts && in_string_or_comment(pos));
            if !skip_pair {
                let pair = format!("{ch}{ch}");
                changes.push(Change::insert(pos, pair));
                next_cursors.push((pos as isize + delta + 1) as usize);
                delta += 2;
                handled = true;
                continue;
            }
        }

        // 3. Opening brackets (`(`, `[`, `{`)
        if let Some(close) = closing_pair(ch)
            && !is_quote(ch)
        {
            let in_quote_blocked =
                !cfg.enable_bracket_in_quote && cfg.check_ts && in_string_or_comment(pos);
            let closer_on_line =
                cfg.enable_check_bracket_line && has_unmatched_closer_on_line(rope, pos, ch, close);
            let next_is_word = next.is_some_and(|n| n.is_alphanumeric() || n == '_');
            if !in_quote_blocked && !closer_on_line && !next_is_word {
                let pair = format!("{ch}{close}");
                changes.push(Change::insert(pos, pair));
                next_cursors.push((pos as isize + delta + 1) as usize);
                delta += 2;
                handled = true;
                continue;
            }
        }

        // Fallback: plain character insertion
        changes.push(Change::insert(pos, ch.to_string()));
        next_cursors.push((pos as isize + delta + 1) as usize);
        delta += 1;
    }

    AutopairEditPlan {
        tx: Transaction::from_changes(changes),
        next_cursors,
        handled,
    }
}

const HTML_VOID_TAGS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

fn is_tag_name_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_'
}

fn is_tag_name_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | ':' | '.')
}

/// Scans backward from `pos` (just before typing `>`) to find an unclosed opening tag name
/// (or empty string `""` for a JSX fragment `<>`). Returns `None` if `>` does not close a
/// tag opener (self-closing `/>`, arrow `=>`/`->`, comment `-->`, TS generic `Foo<T>`, etc.).
fn find_opening_tag_before_gt(
    rope: &Rope,
    pos: usize,
    is_html: bool,
    allow_jsx_fragment: bool,
) -> Option<String> {
    let prev = char_before(rope, pos)?;
    if matches!(prev, '/' | '=' | '-' | '?' | ']') {
        return None;
    }

    // Bounded backward scan to locate the matching `<` outside quotes and `{...}` expressions.
    let min_scan = pos.saturating_sub(2048);
    let mut quote: Option<char> = None;
    let mut brace_depth = 0usize;
    let mut lt_pos = None;
    let mut i = pos;
    while i > min_scan {
        i -= 1;
        let ch = rope.char(i);
        if let Some(q) = quote {
            if ch == q && (i == 0 || rope.char(i - 1) != '\\') {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            '}' => brace_depth += 1,
            '{' => {
                if brace_depth == 0 {
                    return None;
                }
                brace_depth -= 1;
            }
            '>' if brace_depth == 0 => return None,
            '<' if brace_depth == 0 => {
                lt_pos = Some(i);
                break;
            }
            _ => {}
        }
    }
    let lt = lt_pos?;

    // Guard against TypeScript generics (`useState<number>`, `Array<Foo>`) and comparisons (`a<b`).
    if let Some(before_lt) = char_before(rope, lt)
        && (before_lt.is_alphanumeric() || matches!(before_lt, '_' | ')' | ']' | '$'))
    {
        return None;
    }

    // JSX fragment: `<>` -> `</>`
    if lt + 1 == pos {
        if allow_jsx_fragment {
            return Some(String::new());
        }
        return None;
    }

    let first = rope.char(lt + 1);
    if !is_tag_name_start(first) {
        return None;
    }

    let mut name = String::new();
    let mut idx = lt + 1;
    while idx < pos {
        let ch = rope.char(idx);
        if is_tag_name_char(ch) {
            name.push(ch);
            idx += 1;
        } else {
            break;
        }
    }
    if name.is_empty() {
        return None;
    }

    // After the tag name, only whitespace (attributes) or immediate `>` is valid.
    if idx < pos && !rope.char(idx).is_whitespace() {
        return None;
    }

    // HTML5 void elements never take a closing tag.
    if is_html && HTML_VOID_TAGS.contains(&name.to_ascii_lowercase().as_str()) {
        return None;
    }

    // Avoid duplicating an immediate closing tag already right after cursor.
    let expected_close = format!("</{name}>");
    let close_len = expected_close.chars().count();
    if pos + close_len <= rope.len_chars() && rope.slice(pos..pos + close_len) == expected_close {
        return None;
    }

    Some(name)
}

/// Plans typing `>` in Insert mode when `[autotag]` is active across all cursors.
/// Returns `Some(plan)` if at least one cursor auto-closed a tag; otherwise `None`.
pub fn plan_autotag_close(
    rope: &Rope,
    cursors: &[Cursor],
    is_html: bool,
    allow_jsx_fragment: bool,
    in_string_or_comment: impl Fn(usize) -> bool,
) -> Option<AutopairEditPlan> {
    let mut changes: Vec<Change> = Vec::with_capacity(cursors.len());
    let mut next_cursors: Vec<usize> = Vec::with_capacity(cursors.len());
    let mut delta: isize = 0;
    let mut handled = false;

    for c in cursors {
        let pos = c.head.min(rope.len_chars());
        let tag_opt = if in_string_or_comment(pos) {
            None
        } else {
            find_opening_tag_before_gt(rope, pos, is_html, allow_jsx_fragment)
        };
        if let Some(tag_name) = tag_opt {
            let inserted = format!("></{tag_name}>");
            let ins_len = inserted.chars().count() as isize;
            changes.push(Change::insert(pos, inserted));
            next_cursors.push((pos as isize + delta + 1) as usize);
            delta += ins_len;
            handled = true;
        } else {
            changes.push(Change::insert(pos, ">".to_string()));
            next_cursors.push((pos as isize + delta + 1) as usize);
            delta += 1;
        }
    }

    handled.then(|| AutopairEditPlan {
        tx: Transaction::from_changes(changes),
        next_cursors,
        handled: true,
    })
}

/// Plans `<BS>` in Insert mode: if any cursor is immediately between an empty pair
/// (`(|)`, `[|]`, `{|}`, `"|"`, `'|'`, `` `|` ``), deletes both delimiters atomically.
/// Returns `None` if no cursor is inside an empty pair (so normal backspace runs).
pub fn plan_backspace_pair(
    rope: &Rope,
    cursors: &[Cursor],
    min_pos_for_line: impl Fn(usize) -> usize,
) -> Option<Transaction> {
    let any_pair = cursors.iter().any(|c| {
        let pos = c.head.min(rope.len_chars());
        let line = rope.char_to_line(pos);
        pos > min_pos_for_line(line)
            && matches!(
                (char_before(rope, pos), char_at(rope, pos)),
                (Some(a), Some(b)) if is_any_pair(a, b)
            )
    });
    if !any_pair {
        return None;
    }
    let changes: Vec<Change> = cursors
        .iter()
        .filter_map(|c| {
            let pos = c.head.min(rope.len_chars());
            let line = rope.char_to_line(pos);
            let min_p = min_pos_for_line(line);
            if pos <= min_p {
                return None;
            }
            if let (Some(a), Some(b)) = (char_before(rope, pos), char_at(rope, pos))
                && is_any_pair(a, b)
            {
                return Some(Change::delete(pos - 1, pos + 1));
            }
            Some(Change::delete(pos - 1, pos))
        })
        .collect();
    Some(Transaction::from_changes(changes))
}

/// Returns `true` if the trimmed prefix before cursor on the current line ends with a syntax
/// block opener (e.g. `{`, `(`, `[`, Python/YAML `:`, Lua `then`/`do`/`else`, Rust/JS `=>`).
fn line_prefix_opens_block(prefix_trimmed: &str, language: Option<&str>) -> bool {
    if prefix_trimmed.is_empty() {
        return false;
    }
    let colon_opens_block = !matches!(language, Some("markdown"));
    if prefix_trimmed.ends_with('{')
        || prefix_trimmed.ends_with('(')
        || prefix_trimmed.ends_with('[')
        || (colon_opens_block && prefix_trimmed.ends_with(':'))
        || prefix_trimmed.ends_with("=>")
    {
        return true;
    }
    // Keyword block openers (Lua / Ruby / Shell / etc.)
    let last_word = prefix_trimmed
        .rsplit(|c: char| !c.is_alphanumeric() && c != '_')
        .next()
        .unwrap_or("");
    matches!(last_word, "then" | "do" | "else")
}

/// Plans smart `<CR>` in Insert mode across all cursors:
/// - Between matching brackets (`(|)`, `[|]`, `{|}`): splits onto 3 lines with
///   `base_indent + indent_unit` on the middle line and `base_indent` on the closing line.
/// - After a block opener or inside a Tree-sitter block context: inserts `\n` + appropriate
///   spacer (`indent_unit`, spaces or tabs matching the current file formatting).
/// - Otherwise preserves the current line's leading indentation.
pub fn plan_enter(
    rope: &Rope,
    cursors: &[Cursor],
    default_tab_size: usize,
    language: Option<&str>,
    enclosing_block_start_row: impl Fn(usize) -> Option<usize>,
) -> AutopairEditPlan {
    let indent_unit = detect_indent_unit(rope, default_tab_size);
    let mut changes: Vec<Change> = Vec::with_capacity(cursors.len());
    let mut next_cursors: Vec<usize> = Vec::with_capacity(cursors.len());
    let mut delta: isize = 0;

    for c in cursors {
        let pos = c.head.min(rope.len_chars());
        let line_idx = rope.char_to_line(pos);
        let line_start = rope.line_to_char(line_idx);
        let base_indent = line_leading_indent(rope, line_idx);

        let prev = char_before(rope, pos);
        let next = char_at(rope, pos);

        // Case 1: Between matching brackets (`(|)`, `[|]`, `{|}`) or empty tag (`<div>|</div>`)
        let between_empty_tag = prev == Some('>')
            && next == Some('<')
            && char_at(rope, pos + 1) == Some('/');
        if between_empty_tag
            || matches!((prev, next), (Some(a), Some(b)) if is_bracket_pair(a, b))
        {
            let middle_indent = format!("{base_indent}{indent_unit}");
            let inserted = format!("\n{middle_indent}\n{base_indent}");
            let cursor_offset = 1 + middle_indent.chars().count();
            changes.push(Change::insert(pos, inserted.clone()));
            next_cursors.push((pos as isize + delta + cursor_offset as isize) as usize);
            delta += inserted.chars().count() as isize;
            continue;
        }

        // Prefix of current line up to cursor
        let col = pos.saturating_sub(line_start);
        let line_prefix: String = rope.line(line_idx).chars().take(col).collect();
        let trimmed_prefix = line_prefix.trim_end();

        // Case 2: Line ends with a block opener OR Tree-sitter block starts on this line
        let ts_block_row = enclosing_block_start_row(pos);
        let target_indent = if line_prefix_opens_block(trimmed_prefix, language) {
            format!("{base_indent}{indent_unit}")
        } else if let Some(block_row) = ts_block_row {
            if block_row == line_idx {
                format!("{base_indent}{indent_unit}")
            } else if base_indent.is_empty() {
                // Inside an enclosing Tree-sitter block on an unindented line -> indent relative to block start
                let parent_indent = line_leading_indent(rope, block_row);
                format!("{parent_indent}{indent_unit}")
            } else {
                base_indent.clone()
            }
        } else {
            base_indent.clone()
        };

        let inserted = format!("\n{target_indent}");
        let ins_len = inserted.chars().count();
        changes.push(Change::insert(pos, inserted));
        next_cursors.push((pos as isize + delta + ins_len as isize) as usize);
        delta += ins_len as isize;
    }

    AutopairEditPlan {
        tx: Transaction::from_changes(changes),
        next_cursors,
        handled: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_tabs_vs_2_space_vs_4_space_formatting() {
        let tabs = Rope::from_str(
            "func main() {\n\tfmt.Println(\"hi\")\n\tif true {\n\t\treturn\n\t}\n}\n",
        );
        assert_eq!(detect_indent_unit(&tabs, 4), "\t");

        let two =
            Rope::from_str("function f() {\n  const x = 1;\n  if (x) {\n    return x;\n  }\n}\n");
        assert_eq!(detect_indent_unit(&two, 4), "  ");

        let four = Rope::from_str(
            "fn main() {\n    let x = 1;\n    if true {\n        println!(\"{x}\");\n    }\n}\n",
        );
        assert_eq!(detect_indent_unit(&four, 2), "    ");

        let empty = Rope::from_str("fn main() {}\n");
        assert_eq!(detect_indent_unit(&empty, 4), "    ");
    }

    #[test]
    fn bracket_and_quote_autopairs_and_moveright() {
        let cfg = AutopairsConfig::default();

        // Typing '(' inserts "()" and places cursor between them
        let rope = Rope::from_str("foo");
        let plan = plan_char_input(&rope, &[Cursor::point(3)], '(', &cfg, |_| false);
        assert!(plan.handled);
        let mut r2 = rope.clone();
        plan.tx.apply(&mut r2);
        assert_eq!(r2.to_string(), "foo()");
        assert_eq!(plan.next_cursors, vec![4]);

        // Typing ')' when cursor is before ')' moves right without inserting duplicate
        let plan2 = plan_char_input(&r2, &[Cursor::point(4)], ')', &cfg, |_| false);
        assert!(plan2.handled);
        let mut r3 = r2.clone();
        plan2.tx.apply(&mut r3);
        assert_eq!(r3.to_string(), "foo()");
        assert_eq!(plan2.next_cursors, vec![5]);

        // Typing '\'' after '&' (Rust lifetime) does NOT auto-close
        let r_life = Rope::from_str("fn f(x: &");
        let plan_life = plan_char_input(&r_life, &[Cursor::point(9)], '\'', &cfg, |_| false);
        assert!(!plan_life.handled);
        let mut r_life2 = r_life.clone();
        plan_life.tx.apply(&mut r_life2);
        assert_eq!(r_life2.to_string(), "fn f(x: &'");
    }

    #[test]
    fn enter_between_brackets_uses_detected_tabs_or_spaces() {
        // Tab-formatted file
        let rope_tab = Rope::from_str("func main() {\n\tif ok {}\n}\n");
        let pos = rope_tab.to_string().find("{}").unwrap() + 1;
        let plan = plan_enter(&rope_tab, &[Cursor::point(pos)], 4, Some("go"), |_| None);
        let mut out = rope_tab.clone();
        plan.tx.apply(&mut out);
        assert_eq!(out.to_string(), "func main() {\n\tif ok {\n\t\t\n\t}\n}\n");
        // Cursor sits right after `\t\t` on the middle line
        assert_eq!(plan.next_cursors, vec![pos + 3]);

        // 2-space formatted file
        let rope_2 = Rope::from_str("function a() {\n  if (ok) {}\n}\n");
        let pos2 = rope_2.to_string().find("{}").unwrap() + 1;
        let plan2 = plan_enter(
            &rope_2,
            &[Cursor::point(pos2)],
            4,
            Some("javascript"),
            |_| None,
        );
        let mut out2 = rope_2.clone();
        plan2.tx.apply(&mut out2);
        assert_eq!(
            out2.to_string(),
            "function a() {\n  if (ok) {\n    \n  }\n}\n"
        );
        assert_eq!(plan2.next_cursors, vec![pos2 + 5]);
    }

    #[test]
    fn enter_after_colon_does_not_indent_in_markdown_but_does_in_python() {
        let md = Rope::from_str("Note:\n");
        let md_pos = md.to_string().find(':').unwrap() + 1;
        let plan_md = plan_enter(&md, &[Cursor::point(md_pos)], 4, Some("markdown"), |_| None);
        let mut out_md = md.clone();
        plan_md.tx.apply(&mut out_md);
        assert_eq!(out_md.to_string(), "Note:\n\n");

        let py = Rope::from_str("def foo():\n");
        let py_pos = py.to_string().find(':').unwrap() + 1;
        let plan_py = plan_enter(&py, &[Cursor::point(py_pos)], 4, Some("python"), |_| None);
        let mut out_py = py.clone();
        plan_py.tx.apply(&mut out_py);
        assert_eq!(out_py.to_string(), "def foo():\n    \n");
    }

    #[test]
    fn autotag_closes_html_xml_svg_tsx_jsx_and_avoids_false_positives() {
        let apply = |src: &str, is_html: bool, jsx: bool| -> (String, usize, bool) {
            let mut rope = Rope::from_str(src);
            let cursors = vec![Cursor::point(rope.len_chars())];
            if let Some(plan) = plan_autotag_close(&rope, &cursors, is_html, jsx, |_| false) {
                plan.tx.apply(&mut rope);
                (rope.to_string(), plan.next_cursors[0], true)
            } else {
                (src.to_string(), rope.len_chars(), false)
            }
        };

        // HTML basic + attributes + custom element
        let (out, cur, ok) = apply("<div", true, false);
        assert!(ok);
        assert_eq!(out, "<div></div>");
        assert_eq!(cur, 5);

        let (out, cur, ok) = apply("<section class=\"a > b\" data-id='1'", true, false);
        assert!(ok);
        assert_eq!(out, "<section class=\"a > b\" data-id='1'></section>");
        assert_eq!(cur, "<section class=\"a > b\" data-id='1'>".len());

        let (out, _, ok) = apply("<my-card", true, false);
        assert!(ok);
        assert_eq!(out, "<my-card></my-card>");

        // HTML void elements do NOT auto-close
        for void_src in ["<br", "<img src=\"a.png\"", "<input type=\"text\"", "<hr"] {
            let (_, _, ok) = apply(void_src, true, false);
            assert!(!ok, "void tag should not auto-close: {void_src}");
        }

        // XML / SVG namespaced tag
        let (out, _, ok) = apply("<svg:path d=\"M0 0\"", false, false);
        assert!(ok);
        assert_eq!(out, "<svg:path d=\"M0 0\"></svg:path>");

        // TSX / JSX component, member tag, and fragment `<>`
        let (out, _, ok) = apply("return (<Menu.Item onClick={() => 1}", false, true);
        assert!(ok);
        assert_eq!(
            out,
            "return (<Menu.Item onClick={() => 1}></Menu.Item>"
        );
        let (out, cur, ok) = apply("return (<", false, true);
        assert!(ok);
        assert_eq!(out, "return (<></>");
        assert_eq!(cur, "return (<>".len());

        // Guards: self-closing, arrow, comment, TS generics, comparisons, closing tags
        for skip in [
            "<Icon /",
            "const f = (x) =",
            "<!-- comment --",
            "useState<number",
            "Map<string, number",
            "a < b",
            "</div",
            "<?xml version=\"1.0\"?",
        ] {
            let (_, _, ok) = apply(skip, false, true);
            assert!(!ok, "must not auto-close: {skip}");
        }
    }
}
