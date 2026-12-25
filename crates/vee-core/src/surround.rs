use std::collections::HashMap;

use ropey::Rope;

use crate::motion;

/// Byte/char range of an enclosing surrounding delimiter pair (in char offsets).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SurroundSpan {
    pub open_start: usize,
    pub open_end: usize,
    pub close_start: usize,
    pub close_end: usize,
}

/// Returns the `(left, right)` delimiter strings for adding or replacing a surround.
/// Matches `nvim-surround` conventions:
/// - Opening brackets `(`, `[`, `{`, `<` pad with 1 space inside.
/// - Closing brackets `)`, `]`, `}`, `>` and aliases `b`, `r`, `B`, `a` do not pad.
pub fn pair_for_add(ch: char) -> (String, String) {
    match ch {
        '(' => ("( ".to_string(), " )".to_string()),
        ')' | 'b' => ("(".to_string(), ")".to_string()),
        '[' => ("[ ".to_string(), " ]".to_string()),
        ']' | 'r' => ("[".to_string(), "]".to_string()),
        '{' => ("{ ".to_string(), " }".to_string()),
        '}' | 'B' => ("{".to_string(), "}".to_string()),
        '<' => ("< ".to_string(), " >".to_string()),
        '>' | 'a' => ("<".to_string(), ">".to_string()),
        'j' | 'q' => ("\"".to_string(), "\"".to_string()),
        c => (c.to_string(), c.to_string()),
    }
}

/// Finds the innermost surrounding pair matching `target` around `pos`.
pub fn find_surrounding_pair(
    rope: &Rope,
    pos: usize,
    target: char,
    custom_aliases: &HashMap<char, Vec<char>>,
) -> Option<SurroundSpan> {
    if let Some(candidates) = custom_aliases.get(&target) {
        return find_closest_of(rope, pos, candidates);
    }

    match target {
        'b' => find_single(rope, pos, ')'),
        'B' => find_single(rope, pos, '}'),
        'r' => find_single(rope, pos, ']'),
        'a' => find_single(rope, pos, '>'),
        'q' => find_closest_of(rope, pos, &['"', '\'', '`']),
        's' => find_closest_of(rope, pos, &['}', ']', ')', '>', '"', '\'', '`']),
        't' => find_tag_pair(rope, pos),
        'f' => find_function_call_pair(rope, pos),
        other => find_single(rope, pos, other),
    }
}

fn find_closest_of(rope: &Rope, pos: usize, candidates: &[char]) -> Option<SurroundSpan> {
    let mut best: Option<SurroundSpan> = None;
    for &c in candidates {
        if let Some(span) = find_single(rope, pos, c) {
            let len = span.close_end.saturating_sub(span.open_start);
            let is_better = match best {
                None => true,
                Some(b) => len < b.close_end.saturating_sub(b.open_start),
            };
            if is_better {
                best = Some(span);
            }
        }
    }
    best
}

fn find_single(rope: &Rope, pos: usize, ch: char) -> Option<SurroundSpan> {
    match ch {
        '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>' => {
            let (s, e) = motion::text_object_range(rope, pos, false, ch)?;
            if e < s + 2 {
                return None;
            }
            let mut open_end = s + 1;
            let mut close_start = e - 1;
            // Opening bracket target also trims 1 inner space on each side (matching nvim-surround)
            if matches!(ch, '(' | '[' | '{' | '<') {
                if open_end < close_start && rope.char(open_end) == ' ' {
                    open_end += 1;
                }
                if close_start > open_end && rope.char(close_start - 1) == ' ' {
                    close_start -= 1;
                }
            }
            Some(SurroundSpan {
                open_start: s,
                open_end,
                close_start,
                close_end: e,
            })
        }
        '"' | '\'' | '`' => {
            let (s, e) = motion::text_object_range(rope, pos, false, ch)?;
            if e < s + 2 {
                return None;
            }
            Some(SurroundSpan {
                open_start: s,
                open_end: s + 1,
                close_start: e - 1,
                close_end: e,
            })
        }
        sym => find_symmetric_on_line(rope, pos, sym),
    }
}

fn find_symmetric_on_line(rope: &Rope, pos: usize, sym: char) -> Option<SurroundSpan> {
    let len = rope.len_chars();
    if len < 2 {
        return None;
    }
    let clamped = pos.min(len.saturating_sub(1));
    let line = rope.char_to_line(clamped);
    let line_start = rope.line_to_char(line);
    let line_end = motion::line_last_char(rope, line, true);
    let mut positions = Vec::new();
    for i in line_start..line_end {
        if rope.char(i) == sym {
            positions.push(i);
        }
    }
    for pair in positions.as_chunks::<2>().0 {
        if clamped >= pair[0] && clamped <= pair[1] {
            return Some(SurroundSpan {
                open_start: pair[0],
                open_end: pair[0] + 1,
                close_start: pair[1],
                close_end: pair[1] + 1,
            });
        }
    }
    None
}

fn is_func_name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | ':' | '$' | '!')
}

/// Finds the innermost surrounding function call `ident(...)` around `pos`
/// (matching `nvim-surround`'s built-in `f` surround for `dsf` / `csf`).
fn find_function_call_pair(rope: &Rope, pos: usize) -> Option<SurroundSpan> {
    let len = rope.len_chars();
    if len < 3 {
        return None;
    }
    let clamped = pos.min(len.saturating_sub(1));

    // Walk enclosing `(...)` pairs from innermost outward until we find one preceded by a
    // function/method name (e.g. `foo(bar)`, `a.b::c(x)`, `println!(x)`).
    let mut probe = clamped;
    loop {
        let (open_paren, close_end) = motion::text_object_range(rope, probe, false, ')')?;
        if close_end < open_paren + 2 {
            return None;
        }
        // Check if immediately preceded by a function name (skipping optional spaces? No,
        // function calls in Rust/JS/TS/Py/Go/C attach directly to `(`).
        if open_paren > 0 && is_func_name_char(rope.char(open_paren - 1)) {
            let mut name_start = open_paren;
            while name_start > 0 && is_func_name_char(rope.char(name_start - 1)) {
                name_start -= 1;
            }
            // Must contain at least one identifier char (alphanumeric or `_`)
            let has_ident = (name_start..open_paren).any(|i| {
                let ch = rope.char(i);
                ch.is_alphanumeric() || ch == '_'
            });
            if has_ident {
                return Some(SurroundSpan {
                    open_start: name_start,
                    open_end: open_paren + 1,
                    close_start: close_end - 1,
                    close_end,
                });
            }
        }
        // Try an enclosing outer `(...)` if this one wasn't a function call
        if open_paren == 0 {
            return None;
        }
        probe = open_paren - 1;
    }
}

fn find_tag_pair(rope: &Rope, pos: usize) -> Option<SurroundSpan> {
    let text = rope.to_string();
    let byte_pos = rope.char_to_byte(pos.min(rope.len_chars()));
    // Find nearest enclosing `<tag...>` before or at `byte_pos` and matching `</tag>` after
    let before = &text[..byte_pos.min(text.len())];
    let mut search_end = before.len();
    while let Some(lt) = before[..search_end].rfind('<') {
        let rest = &text[lt..];
        if rest.starts_with("</") {
            search_end = lt;
            continue;
        }
        if let Some(gt_rel) = rest.find('>') {
            let open_tag_end = lt + gt_rel + 1;
            let inside = &rest[1..gt_rel];
            if inside.ends_with('/') {
                search_end = lt;
                continue;
            }
            let tag_name = inside.split_whitespace().next().unwrap_or("");
            if !tag_name.is_empty() {
                let close_pat = format!("</{tag_name}>");
                if let Some(close_rel) = text[open_tag_end..].find(&close_pat) {
                    let close_start_b = open_tag_end + close_rel;
                    let close_end_b = close_start_b + close_pat.len();
                    if byte_pos >= lt && byte_pos <= close_end_b {
                        return Some(SurroundSpan {
                            open_start: rope.byte_to_char(lt),
                            open_end: rope.byte_to_char(open_tag_end),
                            close_start: rope.byte_to_char(close_start_b),
                            close_end: rope.byte_to_char(close_end_b),
                        });
                    }
                }
            }
        }
        search_end = lt;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_brackets_quotes_and_custom_alias() {
        let mut aliases = HashMap::new();
        aliases.insert('j', vec!['"', '\'', '`']);

        let rope = Rope::from_str("let x = ( \"hello\" );\n");
        let pos = rope.to_string().find("hello").unwrap();

        // Quote via custom alias `j`
        let q = find_surrounding_pair(&rope, pos, 'j', &aliases).unwrap();
        assert_eq!(rope.slice(q.open_start..q.open_end).to_string(), "\"");
        assert_eq!(rope.slice(q.close_start..q.close_end).to_string(), "\"");

        // Opening `(` trims inner spaces
        let p_open = find_surrounding_pair(&rope, pos, '(', &aliases).unwrap();
        assert_eq!(
            rope.slice(p_open.open_start..p_open.open_end).to_string(),
            "( "
        );
        assert_eq!(
            rope.slice(p_open.close_start..p_open.close_end).to_string(),
            " )"
        );

        // Closing `)` / alias `b` keeps inner spaces
        let p_close = find_surrounding_pair(&rope, pos, 'b', &aliases).unwrap();
        assert_eq!(
            rope.slice(p_close.open_start..p_close.open_end).to_string(),
            "("
        );
        assert_eq!(
            rope.slice(p_close.close_start..p_close.close_end)
                .to_string(),
            ")"
        );
    }

    #[test]
    fn find_html_tag() {
        let rope = Rope::from_str("<div class=\"a\">hello</div>");
        let pos = rope.to_string().find("hello").unwrap();
        let t = find_surrounding_pair(&rope, pos, 't', &HashMap::new()).unwrap();
        assert_eq!(
            rope.slice(t.open_start..t.open_end).to_string(),
            "<div class=\"a\">"
        );
        assert_eq!(rope.slice(t.close_start..t.close_end).to_string(), "</div>");
    }

    #[test]
    fn find_function_call_for_dsf() {
        let rope = Rope::from_str("let x = foo::bar(a + (b * c));\n");
        let pos = rope.to_string().find("b * c").unwrap();
        let f = find_surrounding_pair(&rope, pos, 'f', &HashMap::new()).unwrap();
        assert_eq!(
            rope.slice(f.open_start..f.open_end).to_string(),
            "foo::bar("
        );
        assert_eq!(rope.slice(f.close_start..f.close_end).to_string(), ")");
    }
}
