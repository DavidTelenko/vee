use std::collections::HashSet;
use std::sync::OnceLock;

use regex::Regex;

/// Default minimum length before CSpell's random-string heuristic is applied.
pub const DEFAULT_MIN_RANDOM_LENGTH: usize = 40;

/// A spell-checkable word token with exact 0-based LSP line and UTF-16 column range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WordSpan {
    pub word: String,
    pub line: usize,
    pub start_col: usize,
    pub end_col: usize,
}

/// A contiguous identifier token together with its camelCase/PascalCase sub-words.
///
/// Allows the engine to check the full identifier first (e.g. `PostgreSQL`, `macOS`, `cSpell`)
/// and fall back to sub-words only when the full token is not in the dictionary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenGroup {
    pub full: Option<WordSpan>,
    pub parts: Vec<WordSpan>,
    /// True when the raw identifier had at least one camelCase/PascalCase split boundary,
    /// even if all resulting sub-words were filtered out (e.g. shorter than `min_word_length`).
    pub was_split: bool,
}

/// Options controlling code-aware tokenization and noise filtering.
#[derive(Debug, Clone, Copy)]
pub struct TokenizeOptions<'a> {
    pub min_word_length: usize,
    pub language_id: Option<&'a str>,
    pub ignore_random_strings: bool,
    pub min_random_length: usize,
    pub extra_ignore_regexes: &'a [Regex],
}

impl Default for TokenizeOptions<'_> {
    fn default() -> Self {
        Self {
            min_word_length: 4,
            language_id: None,
            ignore_random_strings: true,
            min_random_length: DEFAULT_MIN_RANDOM_LENGTH,
            extra_ignore_regexes: &[],
        }
    }
}

/// Tokenizes a document into code-aware word spans while respecting CSpell inline directives
/// and built-in noise-reduction patterns.
pub fn tokenize_document(text: &str, min_word_length: usize) -> Vec<WordSpan> {
    let opts = TokenizeOptions {
        min_word_length,
        ..TokenizeOptions::default()
    };
    let groups = tokenize_document_groups(text, &opts);
    let mut out = Vec::new();
    for g in groups {
        if g.was_split {
            out.extend(g.parts);
        } else if let Some(full) = g.full {
            out.push(full);
        }
    }
    out
}

/// Tokenizes a document into whole-word-first [`TokenGroup`]s while respecting CSpell
/// inline directives, built-in ignore patterns, language-aware ignores, and `cspell.json` regexes.
pub fn tokenize_document_groups(text: &str, opts: &TokenizeOptions<'_>) -> Vec<TokenGroup> {
    // Pass 1: collect file-wide `cspell:ignore` / `cspell:words` directives.
    let mut inline_ignored: HashSet<String> = HashSet::new();
    for raw_line in text.lines() {
        let lower_line = raw_line.to_ascii_lowercase();
        if let Some(rest) = extract_directive_arg(&lower_line, "ignore")
            .or_else(|| extract_directive_arg(&lower_line, "words"))
        {
            for w in rest.split(|c: char| !c.is_alphabetic() && c != '\'' && c != '-') {
                let w = w.trim_matches('\'');
                if !w.is_empty() {
                    inline_ignored.insert(w.to_lowercase());
                }
            }
        }
    }

    // Collect merged byte intervals across the document that should be masked out.
    let ignored_ranges = collect_ignored_ranges(text, opts.language_id, opts.extra_ignore_regexes);

    // Pass 2: line-by-line directive state + tokenization.
    let mut out = Vec::new();
    let mut disabled = false;
    let mut disable_next_line = false;
    let mut range_cursor = 0usize;

    let mut line_start_byte = 0usize;
    for (line_idx, raw_line) in text.split('\n').enumerate() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let line_end_byte = line_start_byte + line.len();
        let next_line_start = line_start_byte + raw_line.len() + 1;

        let lower_line = line.to_ascii_lowercase();
        let has_disable_next = has_directive(&lower_line, "disable-next-line")
            || has_directive(&lower_line, "disable-next");
        let has_disable_line = has_directive(&lower_line, "disable-line");

        if !has_disable_next && !has_disable_line {
            if has_directive(&lower_line, "disable") {
                disabled = true;
            }
            if has_directive(&lower_line, "enable") {
                disabled = false;
            }
        }

        let skip_this_line = disabled || disable_next_line || has_disable_line || has_disable_next;
        disable_next_line = has_disable_next;

        // Advance range cursor past ranges that ended before this line.
        while range_cursor < ignored_ranges.len()
            && ignored_ranges[range_cursor].1 <= line_start_byte
        {
            range_cursor += 1;
        }

        if !skip_this_line {
            // Collect local line-relative ignored intervals (including inline directive text).
            let mut local_ignored: Vec<(usize, usize)> = Vec::new();
            let mut k = range_cursor;
            while k < ignored_ranges.len() && ignored_ranges[k].0 < line_end_byte {
                let s = ignored_ranges[k]
                    .0
                    .saturating_sub(line_start_byte)
                    .min(line.len());
                let e = ignored_ranges[k]
                    .1
                    .saturating_sub(line_start_byte)
                    .min(line.len());
                if s < e {
                    local_ignored.push((s, e));
                }
                k += 1;
            }
            if let Some(dir_start) = find_directive_start(&lower_line) {
                local_ignored.push((dir_start, line.len()));
            }
            merge_ranges(&mut local_ignored);

            tokenize_line(
                line,
                line_idx,
                opts,
                &inline_ignored,
                &local_ignored,
                &mut out,
            );
        }

        line_start_byte = next_line_start;
    }

    out
}

fn find_directive_start(lower_line: &str) -> Option<usize> {
    for prefix in [
        "cspell:",
        "spell-checker:",
        "spellchecker:",
        "cspell-checker:",
    ] {
        if let Some(pos) = lower_line.find(prefix) {
            return Some(pos);
        }
    }
    None
}

fn has_directive(lower_line: &str, directive: &str) -> bool {
    let Some(start) = find_directive_start(lower_line) else {
        return false;
    };
    let after_colon = match lower_line[start..].find(':') {
        Some(c) => lower_line[start + c + 1..].trim_start(),
        None => return false,
    };
    if let Some(rest) = after_colon.strip_prefix(directive) {
        rest.is_empty() || !rest.as_bytes()[0].is_ascii_alphanumeric() && rest.as_bytes()[0] != b'-'
    } else {
        false
    }
}

fn extract_directive_arg<'a>(lower_line: &'a str, directive: &str) -> Option<&'a str> {
    let start = find_directive_start(lower_line)?;
    let colon = lower_line[start..].find(':')?;
    let after_colon = lower_line[start + colon + 1..].trim_start();
    let rest = after_colon.strip_prefix(directive)?;
    if rest.is_empty() || rest.starts_with(char::is_whitespace) {
        Some(rest.trim())
    } else {
        None
    }
}

struct BuiltinPatterns {
    urls: Regex,
    email: Regex,
    uuid: Regex,
    css_hex: Regex,
    c_hex: Regex,
    unicode_ref: Regex,
    commit_hash: Regex,
    commit_hash_link: Regex,
    hash_strings: Regex,
    ssh_key: Regex,
    pem_cert: Regex,
    base64_candidate: Regex,
    html_entity: Regex,
    html_href: Regex,
    md_inline_link: Regex,
    md_ref_link: Regex,
    md_link_footer: Regex,
    md_anchor: Regex,
}

fn builtin_patterns() -> &'static BuiltinPatterns {
    static PATS: OnceLock<BuiltinPatterns> = OnceLock::new();
    PATS.get_or_init(|| BuiltinPatterns {
        urls: Regex::new(r#"(?i)(?:https?|ftp|file)://[^\s"')\]>`]+"#).unwrap(),
        email: Regex::new(r"(?i)\b[a-z0-9_.\-+]+@[a-z0-9_-]+(?:\.[a-z0-9_-]+){1,4}\b").unwrap(),
        uuid: Regex::new(
            r"(?i)\b[0-9a-fx]{8}-[0-9a-fx]{4}-[0-9a-fx]{4}-[0-9a-fx]{4}-[0-9a-fx]{12}\b",
        )
        .unwrap(),
        css_hex: Regex::new(r"(?i)#[0-9a-f]{3,8}\b").unwrap(),
        c_hex: Regex::new(r"(?i)\b0x[0-9a-f_]+n?\b").unwrap(),
        unicode_ref: Regex::new(r"(?i)\bU\+[0-9a-f]{4,6}(?:-[0-9a-f]{4,6})?").unwrap(),
        commit_hash: Regex::new(r"(?i)\b[0-9a-f]{7,64}\b").unwrap(),
        commit_hash_link: Regex::new(r"(?i)\[[0-9a-f]{7,40}\]").unwrap(),
        hash_strings: Regex::new(
            r"(?i)(?:\b(?:sha\d+|md5|base64|crypt|bcrypt|scrypt|security-token|assertion)[-,:$=]|#code/)[a-z0-9_\-/+%.]{20,}={0,3}",
        )
        .unwrap(),
        ssh_key: Regex::new(r"(?i)\bssh-(?:rsa|ed25519|ecdsa)\s+[a-z0-9/+]{28,}={0,3}").unwrap(),
        pem_cert: Regex::new(
            r"-{5}BEGIN\s+(?:CERTIFICATE|(?:RSA\s+)?(?:PRIVATE|PUBLIC)\s+KEY)[a-zA-Z0-9_=+\-/\\\s]+?END\s+(?:CERTIFICATE|(?:RSA\s+)?(?:PRIVATE|PUBLIC)\s+KEY)-{5}",
        )
        .unwrap(),
        base64_candidate: Regex::new(r"[A-Za-z0-9/+]{40,}={0,3}").unwrap(),
        html_entity: Regex::new(r"&(?:[a-zA-Z]+|#[0-9]+|#x[0-9a-fA-F]+);").unwrap(),
        html_href: Regex::new(r#"(?i)\bhref\s*=\s*"[^"]*""#).unwrap(),
        md_inline_link: Regex::new(r"\]\(([^)\s]+)").unwrap(),
        md_ref_link: Regex::new(r"\](\[[-\w.`'\x22*&;#@ ]+\])").unwrap(),
        md_link_footer: Regex::new(r"(?m)^\[[-\w.`'\x22*&;#@ ]+\]:(?: [^\s]*)?").unwrap(),
        md_anchor: Regex::new(r#"(?i)<a\s+id="([^"\s]+)""#).unwrap(),
    })
}

fn collect_ignored_ranges(
    text: &str,
    language_id: Option<&str>,
    extra_regexes: &[Regex],
) -> Vec<(usize, usize)> {
    let pats = builtin_patterns();
    let mut ranges: Vec<(usize, usize)> = Vec::new();

    for re in [
        &pats.urls,
        &pats.email,
        &pats.uuid,
        &pats.css_hex,
        &pats.c_hex,
        &pats.unicode_ref,
        &pats.commit_hash_link,
        &pats.hash_strings,
        &pats.ssh_key,
        &pats.pem_cert,
    ] {
        for m in re.find_iter(text) {
            ranges.push((m.start(), m.end()));
        }
    }

    // Commit hashes: require at least one ASCII digit (matching CSpell's `(?![a-f]+\b)`).
    for m in pats.commit_hash.find_iter(text) {
        if m.as_str().bytes().any(|b| b.is_ascii_digit()) {
            ranges.push((m.start(), m.end()));
        }
    }

    // Single-line Base64 blobs: >= 40 chars with digits/symbols and mixed-case transitions.
    for m in pats.base64_candidate.find_iter(text) {
        if looks_like_base64(m.as_str()) {
            ranges.push((m.start(), m.end()));
        }
    }

    // Language-aware built-in ignore patterns.
    if let Some(lang) = language_id {
        let lower = lang.to_ascii_lowercase();
        if matches!(lower.as_str(), "markdown" | "mdx" | "html") {
            for m in pats.html_entity.find_iter(text) {
                ranges.push((m.start(), m.end()));
            }
        }
        if matches!(
            lower.as_str(),
            "html" | "javascriptreact" | "typescriptreact" | "jsx" | "tsx"
        ) {
            for m in pats.html_href.find_iter(text) {
                ranges.push((m.start(), m.end()));
            }
        }
        if matches!(lower.as_str(), "markdown" | "mdx") {
            for cap in pats.md_inline_link.captures_iter(text) {
                if let Some(g) = cap.get(1) {
                    ranges.push((g.start(), g.end()));
                }
            }
            for cap in pats.md_ref_link.captures_iter(text) {
                if let Some(g) = cap.get(1) {
                    ranges.push((g.start(), g.end()));
                }
            }
            for m in pats.md_link_footer.find_iter(text) {
                ranges.push((m.start(), m.end()));
            }
            for cap in pats.md_anchor.captures_iter(text) {
                if let Some(g) = cap.get(1) {
                    ranges.push((g.start(), g.end()));
                }
            }
        }
    }

    // User-configured `ignoreRegExpList` from `cspell.json`.
    for re in extra_regexes {
        for m in re.find_iter(text) {
            ranges.push((m.start(), m.end()));
        }
    }

    merge_ranges(&mut ranges);
    ranges
}

fn looks_like_base64(s: &str) -> bool {
    let bytes = s.as_bytes();
    let has_digit_or_sym = bytes
        .iter()
        .any(|b| b.is_ascii_digit() || matches!(b, b'+' | b'/'));
    if !has_digit_or_sym {
        return false;
    }
    let has_upper = bytes.iter().any(u8::is_ascii_uppercase);
    let has_lower = bytes.iter().any(u8::is_ascii_lowercase);
    if !(has_upper && has_lower) {
        return false;
    }
    // Look for a digit/case oscillation typical of Base64 rather than readable words.
    let mut transitions = 0usize;
    for win in bytes.windows(2) {
        let a = char_class(win[0]);
        let b = char_class(win[1]);
        if a != b {
            transitions += 1;
        }
    }
    transitions * 4 >= bytes.len()
}

#[inline]
fn char_class(b: u8) -> u8 {
    if b.is_ascii_lowercase() {
        1
    } else if b.is_ascii_uppercase() {
        2
    } else if b.is_ascii_digit() {
        3
    } else {
        4
    }
}

fn merge_ranges(ranges: &mut Vec<(usize, usize)>) {
    if ranges.len() <= 1 {
        return;
    }
    ranges.sort_unstable_by_key(|&(s, e)| (s, e));
    let mut write = 0usize;
    for read in 1..ranges.len() {
        if ranges[read].0 <= ranges[write].1 {
            ranges[write].1 = ranges[write].1.max(ranges[read].1);
        } else {
            write += 1;
            ranges[write] = ranges[read];
        }
    }
    ranges.truncate(write + 1);
}

/// Port of CSpell's `isRandomString` heuristic (`categorizeString` / `scoreRandomString >= 0.5`).
///
/// Detects high-entropy tokens like API keys, random IDs, and encoded blobs while preserving
/// normal camelCase and snake_case identifiers.
pub fn is_random_string(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    let mut cat_len = 0usize;
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c.is_ascii_digit() {
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            cat_len += 1;
        } else if c.is_uppercase() {
            // Either `Upper + lower+` (Pascal word -> 1) or `UPPER+` (acronym -> 1).
            if i + 1 < chars.len() && chars[i + 1].is_lowercase() {
                i += 1;
                while i < chars.len() && chars[i].is_lowercase() {
                    i += 1;
                }
            } else {
                while i < chars.len() && chars[i].is_uppercase() {
                    i += 1;
                }
            }
            cat_len += 1;
        } else if c.is_lowercase() {
            while i < chars.len() && chars[i].is_lowercase() {
                i += 1;
            }
            cat_len += 1;
        } else if c == '_' {
            // Underscores are stripped in CSpell's categorizeString.
            i += 1;
        } else if matches!(c, '-' | '.' | '\'') {
            while i < chars.len() && matches!(chars[i], '-' | '.' | '\'' | '_') {
                i += 1;
            }
            cat_len += 1;
        } else {
            cat_len += 1;
            i += 1;
        }
    }
    (cat_len as f64) / (chars.len() as f64) >= 0.5
}

/// Returns `true` for repeated-character filler words like `aaaa` or `XXXX`.
#[inline]
pub fn is_repeated_char(word: &str) -> bool {
    let mut chars = word.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    let first_lower = first.to_lowercase().next().unwrap_or(first);
    let mut count = 1usize;
    for ch in chars {
        let cl = ch.to_lowercase().next().unwrap_or(ch);
        if cl != first_lower {
            return false;
        }
        count += 1;
    }
    count >= 4
}

/// Recognizes ALL-CAPS acronyms with common English suffixes (e.g. `URLs`, `UUIDs`, `APIs`, `HTTPs`, `JSONed`)
/// and returns the uppercase acronym stem.
pub fn extract_all_caps_with_suffix(word: &str) -> Option<&str> {
    const SUFFIXES: &[&str] = &["ings", "ing", "ies", "ize", "es", "ed", "s"];
    for suffix in SUFFIXES {
        if let Some(stem_raw) = word.strip_suffix(suffix) {
            let stem = stem_raw.trim_end_matches(['\'', '’']);
            if stem.chars().count() >= 2 && stem.chars().all(char::is_uppercase) {
                return Some(stem);
            }
        }
    }
    None
}

fn tokenize_line(
    line: &str,
    line_idx: usize,
    opts: &TokenizeOptions<'_>,
    inline_ignored: &HashSet<String>,
    ignored_ranges: &[(usize, usize)],
    out: &mut Vec<TokenGroup>,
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
    let mut ig_idx = 0usize;

    while i < n {
        let (byte_idx, ch, _) = chars[i];

        // Skip any byte covered by an ignored range.
        while ig_idx < ignored_ranges.len() && ignored_ranges[ig_idx].1 <= byte_idx {
            ig_idx += 1;
        }
        if ig_idx < ignored_ranges.len() && byte_idx >= ignored_ranges[ig_idx].0 {
            let end_byte = ignored_ranges[ig_idx].1;
            while i < n && chars[i].0 < end_byte {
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

        // Check if we're starting a long random token (alphanumeric + `_`/`-` run).
        if opts.ignore_random_strings && (ch.is_alphanumeric() || ch == '_') {
            let run_start = i;
            let mut run_end = i;
            while run_end < n
                && (chars[run_end].1.is_alphanumeric()
                    || matches!(chars[run_end].1, '_' | '-' | '+' | '/'))
            {
                // Stop if we hit an ignored range.
                if ig_idx < ignored_ranges.len() && chars[run_end].0 >= ignored_ranges[ig_idx].0 {
                    break;
                }
                run_end += 1;
            }
            if run_end - run_start >= opts.min_random_length {
                let start_b = chars[run_start].0;
                let end_b = if run_end < n {
                    chars[run_end].0
                } else {
                    line.len()
                };
                if is_random_string(&line[start_b..end_b]) {
                    i = run_end;
                    continue;
                }
            }
        }

        if !is_word_char(ch) {
            i += 1;
            continue;
        }

        // Collect a contiguous alphabetic/apostrophe identifier segment (stopping at `_`, `-`, digits, punctuation, or ignored ranges).
        let seg_start = i;
        while i < n && is_word_char(chars[i].1) {
            if ig_idx < ignored_ranges.len() && chars[i].0 >= ignored_ranges[ig_idx].0 {
                break;
            }
            i += 1;
        }
        let seg_end = i;

        if let Some(group) = build_token_group(
            &chars[seg_start..seg_end],
            line_idx,
            opts.min_word_length,
            inline_ignored,
        ) {
            out.push(group);
        }
    }
}

#[inline]
fn is_word_char(ch: char) -> bool {
    ch.is_alphabetic() || ch == '\'' || ch == '’'
}

fn build_token_group(
    seg: &[(usize, char, usize)],
    line_idx: usize,
    min_word_length: usize,
    inline_ignored: &HashSet<String>,
) -> Option<TokenGroup> {
    if seg.is_empty() {
        return None;
    }

    // Check whole segment first (trimmed of outer apostrophes).
    let full = make_word_span(seg, line_idx, min_word_length, inline_ignored, true);

    // If the whole segment is explicitly inline-ignored, repeated chars, or a short ALL-CAPS + suffix
    // (like `URLs`, `UUIDs`, `APIs`), skip the entire group!
    if let Some(raw_trimmed) = trim_apostrophes_str(seg) {
        if inline_ignored.contains(&raw_trimmed.to_lowercase()) || is_repeated_char(&raw_trimmed) {
            return None;
        }
        if let Some(stem) = extract_all_caps_with_suffix(&raw_trimmed) {
            if stem.chars().count() <= 4 || inline_ignored.contains(&stem.to_lowercase()) {
                return None;
            }
            // Longer ALL-CAPS + suffix (e.g. `HTTPSs`): emit stem as single token rather than mis-splitting.
            let start_col = seg[0].2;
            let stem_len = stem.chars().count();
            let last = seg[(stem_len - 1).min(seg.len() - 1)];
            let end_col = last.2 + last.1.len_utf16();
            return Some(TokenGroup {
                full: Some(WordSpan {
                    word: stem.to_string(),
                    line: line_idx,
                    start_col,
                    end_col,
                }),
                parts: Vec::new(),
                was_split: false,
            });
        }
    }

    let mut parts = Vec::new();
    let was_split = split_camel_case(seg, line_idx, min_word_length, inline_ignored, &mut parts);

    // If splitting produced only 1 part identical to `full`, don't duplicate it.
    if !was_split
        && parts.len() == 1
        && full
            .as_ref()
            .is_some_and(|f| f.word == parts[0].word && f.start_col == parts[0].start_col)
    {
        parts.clear();
    }

    if full.is_none() && parts.is_empty() {
        return None;
    }

    Some(TokenGroup {
        full,
        parts,
        was_split,
    })
}

fn trim_apostrophes_str(slice: &[(usize, char, usize)]) -> Option<String> {
    let mut s = 0;
    let mut e = slice.len();
    while s < e && matches!(slice[s].1, '\'' | '’') {
        s += 1;
    }
    while e > s && matches!(slice[e - 1].1, '\'' | '’') {
        e -= 1;
    }
    if s >= e {
        return None;
    }
    Some(
        slice[s..e]
            .iter()
            .map(|&(_, c, _)| if c == '’' { '\'' } else { c })
            .collect(),
    )
}

fn split_camel_case(
    seg: &[(usize, char, usize)],
    line_idx: usize,
    min_word_length: usize,
    inline_ignored: &HashSet<String>,
    out: &mut Vec<WordSpan>,
) -> bool {
    if seg.is_empty() {
        return false;
    }

    let mut start = 0usize;
    let mut was_split = false;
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
            was_split = true;
            if let Some(span) = make_word_span(
                &seg[start..idx],
                line_idx,
                min_word_length,
                inline_ignored,
                false,
            ) {
                out.push(span);
            }
            start = idx;
        }
    }
    if let Some(span) = make_word_span(
        &seg[start..len],
        line_idx,
        min_word_length,
        inline_ignored,
        false,
    ) {
        out.push(span);
    }
    was_split
}

fn make_word_span(
    slice: &[(usize, char, usize)],
    line_idx: usize,
    min_word_length: usize,
    inline_ignored: &HashSet<String>,
    is_full: bool,
) -> Option<WordSpan> {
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
        return None;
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
        return None;
    }

    if is_repeated_char(&word) {
        return None;
    }

    // Skip pure ALL-CAPS short acronyms (<= 4 chars, e.g. `HTTP`, `JSON`, `LSP`, `UUID`).
    if word.chars().count() <= 4 && word.chars().all(char::is_uppercase) {
        return None;
    }

    if inline_ignored.contains(&word.to_lowercase()) {
        return None;
    }

    // For `full` spans, don't return a full span if it's a pure short acronym+suffix handled above.
    if is_full
        && let Some(stem) = extract_all_caps_with_suffix(&word)
        && stem.chars().count() <= 4
    {
        return None;
    }

    let start_col = slice[s].2;
    let last = slice[e - 1];
    let end_col = last.2 + last.1.len_utf16();

    Some(WordSpan {
        word,
        line: line_idx,
        start_col,
        end_col,
    })
}

/// Extracts the word under UTF-16 column `utf16_col` on a single line (without filtering
/// by `min_word_length`, acronyms, or inline ignore directives — intended for explicit `z=`
/// suggestion requests even on short or already-valid words).
///
/// Returns `(full_word, optional_camel_subword)` so callers can prefer a whole dictionary
/// match like `JavaScript` while still handling camelCase parts like `helloWorld`.
pub fn word_at_position(
    line: &str,
    line_idx: usize,
    utf16_col: usize,
) -> Option<(WordSpan, Option<WordSpan>)> {
    let chars: Vec<(usize, char, usize)> = {
        let mut v = Vec::with_capacity(line.len());
        let mut utf16 = 0usize;
        for (byte_idx, ch) in line.char_indices() {
            v.push((byte_idx, ch, utf16));
            utf16 += ch.len_utf16();
        }
        v
    };
    if chars.is_empty() {
        return None;
    }

    let cursor_idx = chars
        .iter()
        .position(|&(_, ch, col)| utf16_col >= col && utf16_col < col + ch.len_utf16())?;
    if !is_word_char(chars[cursor_idx].1) {
        return None;
    }

    let mut seg_start = cursor_idx;
    while seg_start > 0 && is_word_char(chars[seg_start - 1].1) {
        seg_start -= 1;
    }
    let mut seg_end = cursor_idx + 1;
    while seg_end < chars.len() && is_word_char(chars[seg_end].1) {
        seg_end += 1;
    }

    let seg = &chars[seg_start..seg_end];
    let full = raw_word_span(seg, line_idx)?;

    // Check camelCase / PascalCase sub-words within `seg`.
    let rel_cursor = cursor_idx - seg_start;
    let mut part_start = 0usize;
    let mut sub_spans: Vec<(usize, usize, WordSpan)> = Vec::new();
    for idx in 1..seg.len() {
        let prev = seg[idx - 1].1;
        let curr = seg[idx].1;
        let next = seg.get(idx + 1).map(|x| x.1);
        let boundary = (prev.is_lowercase() && curr.is_uppercase())
            || (prev.is_uppercase() && curr.is_uppercase() && next.is_some_and(char::is_lowercase));
        if boundary {
            if let Some(span) = raw_word_span(&seg[part_start..idx], line_idx) {
                sub_spans.push((part_start, idx, span));
            }
            part_start = idx;
        }
    }
    if let Some(span) = raw_word_span(&seg[part_start..seg.len()], line_idx) {
        sub_spans.push((part_start, seg.len(), span));
    }

    let sub_span = if sub_spans.len() > 1 {
        sub_spans
            .into_iter()
            .find(|(s, e, _)| rel_cursor >= *s && rel_cursor < *e)
            .map(|(_, _, span)| span)
    } else {
        None
    };

    Some((full, sub_span))
}

/// Extracts an explicit single-line UTF-16 column range `[start_col, end_col)` as a [`WordSpan`],
/// trimming surrounding whitespace (used for Visual-mode `z=`).
pub fn word_at_range(
    line: &str,
    line_idx: usize,
    start_col: usize,
    end_col: usize,
) -> Option<WordSpan> {
    if start_col >= end_col {
        return None;
    }
    let mut utf16 = 0usize;
    let mut selected: Vec<(usize, char, usize)> = Vec::new();
    for (byte_idx, ch) in line.char_indices() {
        let ch_end = utf16 + ch.len_utf16();
        if ch_end > start_col && utf16 < end_col {
            selected.push((byte_idx, ch, utf16));
        }
        utf16 = ch_end;
    }
    let mut s = 0;
    let mut e = selected.len();
    while s < e && selected[s].1.is_whitespace() {
        s += 1;
    }
    while e > s && selected[e - 1].1.is_whitespace() {
        e -= 1;
    }
    if s >= e {
        return None;
    }
    let word: String = selected[s..e]
        .iter()
        .map(|&(_, c, _)| if c == '’' { '\'' } else { c })
        .collect();
    let span_start = selected[s].2;
    let last = selected[e - 1];
    let span_end = last.2 + last.1.len_utf16();
    Some(WordSpan {
        word,
        line: line_idx,
        start_col: span_start,
        end_col: span_end,
    })
}

fn raw_word_span(slice: &[(usize, char, usize)], line_idx: usize) -> Option<WordSpan> {
    let mut s = 0;
    let mut e = slice.len();
    while s < e && matches!(slice[s].1, '\'' | '’') {
        s += 1;
    }
    while e > s && matches!(slice[e - 1].1, '\'' | '’') {
        e -= 1;
    }
    if s >= e {
        return None;
    }
    let word: String = slice[s..e]
        .iter()
        .map(|&(_, c, _)| if c == '’' { '\'' } else { c })
        .collect();
    let start_col = slice[s].2;
    let last = slice[e - 1];
    let end_col = last.2 + last.1.len_utf16();
    Some(WordSpan {
        word,
        line: line_idx,
        start_col,
        end_col,
    })
}
