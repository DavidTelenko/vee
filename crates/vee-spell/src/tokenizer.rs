use std::collections::HashSet;

/// A spell-checkable word token with exact 0-based LSP line and UTF-16 column range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WordSpan {
    pub word: String,
    pub line: usize,
    pub start_col: usize,
    pub end_col: usize,
}

/// Tokenizes a document into code-aware word spans while respecting CSpell inline directives:
/// - `cspell:disable-next-line`
/// - `cspell:disable-line`
/// - `cspell:disable` / `cspell:enable`
/// - `cspell:ignore <words...>` / `cspell:words <words...>`
pub fn tokenize_document(text: &str, min_word_length: usize) -> Vec<WordSpan> {
    let mut out = Vec::new();
    let mut disabled = false;
    let mut disable_next_line = false;
    let mut inline_ignored: HashSet<String> = HashSet::new();

    for (line_idx, raw_line) in text.lines().enumerate() {
        let lower_line = raw_line.to_ascii_lowercase();

        // Collect inline `cspell:ignore` / `cspell:words` directives.
        if let Some(rest) = extract_directive_arg(&lower_line, "cspell:ignore")
            .or_else(|| extract_directive_arg(&lower_line, "cspell:words"))
        {
            for w in rest.split(|c: char| !c.is_alphabetic() && c != '\'' && c != '-') {
                let w = w.trim_matches('\'');
                if !w.is_empty() {
                    inline_ignored.insert(w.to_lowercase());
                }
            }
        }

        let has_disable_next = lower_line.contains("cspell:disable-next-line");
        let has_disable_line = lower_line.contains("cspell:disable-line");

        if !has_disable_next && !has_disable_line {
            if lower_line.contains("cspell:disable") {
                disabled = true;
            }
            if lower_line.contains("cspell:enable") {
                disabled = false;
            }
        }

        let skip_this_line = disabled || disable_next_line || has_disable_line || has_disable_next;
        disable_next_line = has_disable_next;

        if skip_this_line {
            continue;
        }

        tokenize_line(
            raw_line,
            line_idx,
            min_word_length,
            &inline_ignored,
            &mut out,
        );
    }

    out
}

fn extract_directive_arg<'a>(lower_line: &'a str, directive: &str) -> Option<&'a str> {
    let pos = lower_line.find(directive)?;
    Some(lower_line[pos + directive.len()..].trim())
}

fn tokenize_line(
    line: &str,
    line_idx: usize,
    min_word_length: usize,
    inline_ignored: &HashSet<String>,
    out: &mut Vec<WordSpan>,
) {
    let chars: Vec<(usize, char, usize)> = {
        let mut v = Vec::with_capacity(line.len());
        let mut utf16 = 0usize;
        for (byte_idx, ch) in line.char_indices() {
            v.push((byte_idx, ch, utf16));
            utf16 += ch.len_utf16();
        }
        v
    };

    let n = chars.len();
    let mut i = 0usize;

    while i < n {
        let (byte_idx, ch, _) = chars[i];

        // Skip URLs (`http://...`, `https://...`, `file://...`) and emails.
        if (line[byte_idx..].starts_with("http://")
            || line[byte_idx..].starts_with("https://")
            || line[byte_idx..].starts_with("file://"))
            && ch.is_ascii_alphabetic()
        {
            while i < n
                && !chars[i].1.is_whitespace()
                && !matches!(chars[i].1, '"' | '\'' | ')' | ']' | '>' | '`')
            {
                i += 1;
            }
            continue;
        }

        // Skip hex literals like `0xdeadbeef` / `0XFF`.
        if ch == '0'
            && i + 1 < n
            && matches!(chars[i + 1].1, 'x' | 'X')
            && i + 2 < n
            && chars[i + 2].1.is_ascii_hexdigit()
        {
            i += 2;
            while i < n && (chars[i].1.is_ascii_hexdigit() || chars[i].1 == '_') {
                i += 1;
            }
            continue;
        }

        // Skip string escape sequences like `\n`, `\t`, `\r`, `\x1b`, `\u{1234}`.
        if ch == '\\' && i + 1 < n {
            let next_ch = chars[i + 1].1;
            if matches!(next_ch, 'n' | 'r' | 't' | '0' | '\\' | '\'' | '"') {
                i += 2;
                continue;
            }
            if next_ch == 'x' {
                i += 2;
                let mut count = 0;
                while i < n && count < 2 && chars[i].1.is_ascii_hexdigit() {
                    i += 1;
                    count += 1;
                }
                continue;
            }
            if next_ch == 'u' {
                i += 2;
                if i < n && chars[i].1 == '{' {
                    while i < n && chars[i].1 != '}' {
                        i += 1;
                    }
                    if i < n {
                        i += 1;
                    }
                } else {
                    let mut count = 0;
                    while i < n && count < 4 && chars[i].1.is_ascii_hexdigit() {
                        i += 1;
                        count += 1;
                    }
                }
                continue;
            }
        }

        if !is_word_char(ch) {
            i += 1;
            continue;
        }

        // Collect a contiguous alphabetic/apostrophe identifier segment (stopping at `_`, `-`, digits, punctuation).
        let seg_start = i;
        while i < n && is_word_char(chars[i].1) {
            i += 1;
        }
        let seg_end = i;

        // Skip email-like `user@domain.tld` tokens.
        if seg_end < n && chars[seg_end].1 == '@' {
            i = seg_end + 1;
            while i < n && (chars[i].1.is_alphanumeric() || matches!(chars[i].1, '.' | '-' | '_')) {
                i += 1;
            }
            continue;
        }

        // Split camelCase / PascalCase / ACRONYMWord within `chars[seg_start..seg_end]`.
        split_camel_case(
            &chars[seg_start..seg_end],
            line_idx,
            min_word_length,
            inline_ignored,
            out,
        );
    }
}

#[inline]
fn is_word_char(ch: char) -> bool {
    ch.is_alphabetic() || ch == '\'' || ch == '’'
}

fn split_camel_case(
    seg: &[(usize, char, usize)],
    line_idx: usize,
    min_word_length: usize,
    inline_ignored: &HashSet<String>,
    out: &mut Vec<WordSpan>,
) {
    if seg.is_empty() {
        return;
    }

    let mut start = 0usize;
    let len = seg.len();

    for idx in 1..len {
        let prev = seg[idx - 1].1;
        let curr = seg[idx].1;
        let next = seg.get(idx + 1).map(|x| x.1);

        // Split on:
        // 1. lower -> Upper (`camelCase` -> `camel`, `Case`)
        // 2. UPPER -> Upper followed by lower (`XMLHttp` -> `XML`, `Http`)
        let boundary = (prev.is_lowercase() && curr.is_uppercase())
            || (prev.is_uppercase() && curr.is_uppercase() && next.is_some_and(char::is_lowercase));

        if boundary {
            emit_slice(
                &seg[start..idx],
                line_idx,
                min_word_length,
                inline_ignored,
                out,
            );
            start = idx;
        }
    }
    emit_slice(
        &seg[start..len],
        line_idx,
        min_word_length,
        inline_ignored,
        out,
    );
}

fn emit_slice(
    slice: &[(usize, char, usize)],
    line_idx: usize,
    min_word_length: usize,
    inline_ignored: &HashSet<String>,
    out: &mut Vec<WordSpan>,
) {
    // Trim leading/trailing apostrophes.
    let mut s = 0;
    let mut e = slice.len();
    while s < e && matches!(slice[s].1, '\'' | '’') {
        s += 1;
    }
    while e > s && matches!(slice[e - 1].1, '\'' | '’') {
        e -= 1;
    }
    if e - s < min_word_length {
        return;
    }

    // Strip trailing possessive `'s` / `’s` if stem is long enough.
    if e - s >= min_word_length + 2
        && matches!(slice[e - 2].1, '\'' | '’')
        && matches!(slice[e - 1].1, 's' | 'S')
    {
        e -= 2;
    }

    let word: String = slice[s..e]
        .iter()
        .map(|&(_, c, _)| if c == '’' { '\'' } else { c })
        .collect();

    if word.chars().count() < min_word_length {
        return;
    }

    // Skip pure ALL-CAPS short acronyms (<= 4 chars, e.g. `HTTP`, `JSON`, `LSP`, `UUID`).
    if word.chars().count() <= 4 && word.chars().all(|c| c.is_uppercase()) {
        return;
    }

    if inline_ignored.contains(&word.to_lowercase()) {
        return;
    }

    let start_col = slice[s].2;
    let last = slice[e - 1];
    let end_col = last.2 + last.1.len_utf16();

    out.push(WordSpan {
        word,
        line: line_idx,
        start_col,
        end_col,
    });
}
