use ropey::Rope;

/// Character classification matching Vim/Neovim word motion rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Whitespace,
    Word,
    Punct,
}

fn classify(c: char, big_word: bool) -> CharClass {
    if c.is_whitespace() {
        CharClass::Whitespace
    } else if big_word || c.is_alphanumeric() || c == '_' {
        CharClass::Word
    } else {
        CharClass::Punct
    }
}

/// Returns the char index of the start of `line_idx`.
pub fn line_start_char(rope: &Rope, line_idx: usize) -> usize {
    let clamped = line_idx.min(rope.len_lines().saturating_sub(1));
    rope.line_to_char(clamped)
}

/// Returns the char index of the last non-newline character on `line_idx`
/// (or line start if the line is empty).
pub fn line_last_char(rope: &Rope, line_idx: usize, inclusive_eof: bool) -> usize {
    let clamped = line_idx.min(rope.len_lines().saturating_sub(1));
    let start = rope.line_to_char(clamped);
    let line = rope.line(clamped);
    let mut len = line.len_chars();
    if len > 0 && line.char(len - 1) == '\n' {
        len -= 1;
        if len > 0 && line.char(len - 1) == '\r' {
            len -= 1;
        }
    }
    if len == 0 {
        start
    } else if inclusive_eof {
        start + len
    } else {
        start + len - 1
    }
}

/// Returns the first non-whitespace char on `line_idx` (`^` motion).
pub fn line_first_non_blank(rope: &Rope, line_idx: usize) -> usize {
    let clamped = line_idx.min(rope.len_lines().saturating_sub(1));
    let start = rope.line_to_char(clamped);
    let line = rope.line(clamped);
    for (i, ch) in line.chars().enumerate() {
        if ch == '\n' || ch == '\r' {
            return start;
        }
        if !ch.is_whitespace() {
            return start + i;
        }
    }
    start
}

/// Move left (`h`) within the current line.
pub fn move_left(rope: &Rope, pos: usize, count: usize) -> usize {
    let line = rope.char_to_line(pos.min(rope.len_chars()));
    let start = rope.line_to_char(line);
    pos.saturating_sub(count).max(start)
}

/// Move right (`l`) within the current line.
pub fn move_right(rope: &Rope, pos: usize, count: usize, allow_past_end: bool) -> usize {
    let line = rope.char_to_line(pos.min(rope.len_chars()));
    let end = line_last_char(rope, line, allow_past_end);
    (pos + count).min(end)
}

/// Move up (`k`) preserving sticky column.
pub fn move_up(rope: &Rope, pos: usize, count: usize, sticky_col: &mut Option<usize>, allow_past_end: bool) -> usize {
    let cur_line = rope.char_to_line(pos.min(rope.len_chars()));
    let cur_col = pos - rope.line_to_char(cur_line);
    let target_col = *sticky_col.get_or_insert(cur_col);
    let target_line = cur_line.saturating_sub(count);
    let start = rope.line_to_char(target_line);
    let end = line_last_char(rope, target_line, allow_past_end);
    (start + target_col).min(end)
}

/// Move down (`j`) preserving sticky column.
pub fn move_down(rope: &Rope, pos: usize, count: usize, sticky_col: &mut Option<usize>, allow_past_end: bool) -> usize {
    let cur_line = rope.char_to_line(pos.min(rope.len_chars()));
    let cur_col = pos - rope.line_to_char(cur_line);
    let target_col = *sticky_col.get_or_insert(cur_col);
    let max_line = rope.len_lines().saturating_sub(1);
    let target_line = (cur_line + count).min(max_line);
    let start = rope.line_to_char(target_line);
    let end = line_last_char(rope, target_line, allow_past_end);
    (start + target_col).min(end)
}

/// Neovim `w` / `W` motion: start of next word.
pub fn move_word_forward(rope: &Rope, mut pos: usize, count: usize, big_word: bool) -> usize {
    let len = rope.len_chars();
    if len == 0 {
        return 0;
    }
    let last = len - 1;
    for _ in 0..count {
        if pos >= last {
            return last;
        }
        let start_class = classify(rope.char(pos), big_word);
        if start_class != CharClass::Whitespace {
            while pos < last && classify(rope.char(pos), big_word) == start_class {
                pos += 1;
            }
        }
        while pos < last && classify(rope.char(pos), big_word) == CharClass::Whitespace {
            pos += 1;
        }
    }
    pos
}

/// Neovim `b` / `B` motion: start of previous word.
pub fn move_word_backward(rope: &Rope, mut pos: usize, count: usize, big_word: bool) -> usize {
    if rope.len_chars() == 0 {
        return 0;
    }
    pos = pos.min(rope.len_chars() - 1);
    for _ in 0..count {
        if pos == 0 {
            return 0;
        }
        pos -= 1;
        while pos > 0 && classify(rope.char(pos), big_word) == CharClass::Whitespace {
            pos -= 1;
        }
        let target_class = classify(rope.char(pos), big_word);
        while pos > 0 && classify(rope.char(pos - 1), big_word) == target_class {
            pos -= 1;
        }
    }
    pos
}

/// Neovim `e` / `E` motion: end of current/next word.
pub fn move_word_end(rope: &Rope, mut pos: usize, count: usize, big_word: bool) -> usize {
    let len = rope.len_chars();
    if len == 0 {
        return 0;
    }
    let last = len - 1;
    for _ in 0..count {
        if pos >= last {
            return last;
        }
        pos += 1;
        while pos < last && classify(rope.char(pos), big_word) == CharClass::Whitespace {
            pos += 1;
        }
        let target_class = classify(rope.char(pos), big_word);
        while pos < last && classify(rope.char(pos + 1), big_word) == target_class {
            pos += 1;
        }
    }
    pos
}

/// Neovim `f`/`t`/`F`/`T` single-line character find.
pub fn find_char_on_line(
    rope: &Rope,
    pos: usize,
    target: char,
    forward: bool,
    till: bool,
    count: usize,
) -> Option<usize> {
    let line_idx = rope.char_to_line(pos.min(rope.len_chars()));
    let line_start = rope.line_to_char(line_idx);
    let line_end = line_last_char(rope, line_idx, false);
    let mut found = 0;

    if forward {
        for idx in (pos + 1)..=line_end {
            if rope.char(idx) == target {
                found += 1;
                if found == count {
                    return Some(if till { idx.saturating_sub(1) } else { idx });
                }
            }
        }
    } else {
        for idx in (line_start..pos).rev() {
            if rope.char(idx) == target {
                found += 1;
                if found == count {
                    return Some(if till { idx + 1 } else { idx });
                }
            }
        }
    }
    None
}

/// Neovim `%` matching bracket motion.
pub fn match_bracket(rope: &Rope, pos: usize) -> Option<usize> {
    let len = rope.len_chars();
    if len == 0 || pos >= len {
        return None;
    }
    let pairs = [('(', ')'), ('[', ']'), ('{', '}'), ('<', '>')];
    // Find bracket at or after pos on current line
    let line_idx = rope.char_to_line(pos);
    let line_end = line_last_char(rope, line_idx, false);
    let mut start = pos;
    let mut found_ch = None;
    for idx in pos..=line_end {
        let ch = rope.char(idx);
        if pairs.iter().any(|&(o, c)| ch == o || ch == c) {
            start = idx;
            found_ch = Some(ch);
            break;
        }
    }
    let ch = found_ch?;
    for &(open, close) in &pairs {
        if ch == open {
            let mut depth = 0usize;
            for idx in start..len {
                let c = rope.char(idx);
                if c == open {
                    depth += 1;
                } else if c == close {
                    depth -= 1;
                    if depth == 0 {
                        return Some(idx);
                    }
                }
            }
            return None;
        } else if ch == close {
            let mut depth = 0usize;
            for idx in (0..=start).rev() {
                let c = rope.char(idx);
                if c == close {
                    depth += 1;
                } else if c == open {
                    depth -= 1;
                    if depth == 0 {
                        return Some(idx);
                    }
                }
            }
            return None;
        }
    }
    None
}

/// Neovim `{` / `}` paragraph motions.
pub fn move_paragraph(rope: &Rope, pos: usize, forward: bool, count: usize) -> usize {
    let total_lines = rope.len_lines();
    if total_lines == 0 {
        return 0;
    }
    let mut line = rope.char_to_line(pos.min(rope.len_chars()));
    let is_blank = |l: usize| rope.line(l).chars().all(|c| c.is_whitespace());

    for _ in 0..count {
        if forward {
            while line + 1 < total_lines && is_blank(line) {
                line += 1;
            }
            while line + 1 < total_lines && !is_blank(line) {
                line += 1;
            }
        } else {
            while line > 0 && is_blank(line) {
                line -= 1;
            }
            while line > 0 && !is_blank(line) {
                line -= 1;
            }
        }
    }
    rope.line_to_char(line)
}

/// Extracts the word under `pos` (for `*`, `#`, `<C-n>` multicursor).
pub fn word_range_at(rope: &Rope, pos: usize, big_word: bool) -> Option<(usize, usize)> {
    let len = rope.len_chars();
    if len == 0 || pos >= len {
        return None;
    }
    let ch = rope.char(pos);
    let cls = classify(ch, big_word);
    let mut start = pos;
    while start > 0 && classify(rope.char(start - 1), big_word) == cls {
        start -= 1;
    }
    let mut end = pos + 1;
    while end < len && classify(rope.char(end), big_word) == cls {
        end += 1;
    }
    Some((start, end))
}

/// Neovim text objects: `iw`/`aw`, `iW`/`aW`, `i"`/`a"`, `i'`/`a'`, `i`/`a`, `i(`/`)`, `i[`/`]`, `i{`/`}`, `i<`/`>`, `ip`/`ap`.
pub fn text_object_range(rope: &Rope, pos: usize, inner: bool, obj: char) -> Option<(usize, usize)> {
    let len = rope.len_chars();
    if len == 0 {
        return None;
    }
    let pos = pos.min(len - 1);

    match obj {
        'w' | 'W' => {
            let big = obj == 'W';
            let (mut start, mut end) = word_range_at(rope, pos, big)?;
            if !inner {
                let mut trailing_ws = end;
                while trailing_ws < len
                    && rope.char(trailing_ws).is_whitespace()
                    && rope.char(trailing_ws) != '\n'
                {
                    trailing_ws += 1;
                }
                if trailing_ws > end {
                    end = trailing_ws;
                } else {
                    while start > 0
                        && rope.char(start - 1).is_whitespace()
                        && rope.char(start - 1) != '\n'
                    {
                        start -= 1;
                    }
                }
            }
            Some((start, end))
        }
        '"' | '\'' | '`' => quote_text_object(rope, pos, obj, inner),
        '(' | ')' | 'b' => pair_text_object(rope, pos, '(', ')', inner),
        '[' | ']' => pair_text_object(rope, pos, '[', ']', inner),
        '{' | '}' | 'B' => pair_text_object(rope, pos, '{', '}', inner),
        '<' | '>' => pair_text_object(rope, pos, '<', '>', inner),
        'p' => paragraph_text_object(rope, pos, inner),
        _ => None,
    }
}

fn quote_text_object(rope: &Rope, pos: usize, quote: char, inner: bool) -> Option<(usize, usize)> {
    let line_idx = rope.char_to_line(pos);
    let line_start = rope.line_to_char(line_idx);
    let line_end = line_last_char(rope, line_idx, true);

    let mut quotes = Vec::new();
    for idx in line_start..line_end {
        if rope.char(idx) == quote && (idx == line_start || rope.char(idx - 1) != '\\') {
            quotes.push(idx);
        }
    }
    for pair in quotes.chunks(2) {
        if pair.len() == 2 {
            let (open, close) = (pair[0], pair[1]);
            if pos <= close {
                return if inner {
                    Some((open + 1, close))
                } else {
                    Some((open, close + 1))
                };
            }
        }
    }
    None
}

fn pair_text_object(
    rope: &Rope,
    pos: usize,
    open: char,
    close: char,
    inner: bool,
) -> Option<(usize, usize)> {
    let len = rope.len_chars();
    let mut depth = 0usize;
    let mut open_pos = None;

    for idx in (0..=pos).rev() {
        let c = rope.char(idx);
        if c == close && idx != pos {
            depth += 1;
        } else if c == open {
            if depth == 0 {
                open_pos = Some(idx);
                break;
            } else {
                depth -= 1;
            }
        }
    }
    let start = open_pos?;
    let mut depth = 0usize;
    let mut close_pos = None;
    for idx in (start + 1)..len {
        let c = rope.char(idx);
        if c == open {
            depth += 1;
        } else if c == close {
            if depth == 0 {
                close_pos = Some(idx);
                break;
            } else {
                depth -= 1;
            }
        }
    }
    let end = close_pos?;
    if inner {
        Some((start + 1, end))
    } else {
        Some((start, end + 1))
    }
}

fn paragraph_text_object(rope: &Rope, pos: usize, inner: bool) -> Option<(usize, usize)> {
    let total_lines = rope.len_lines();
    let cur_line = rope.char_to_line(pos);
    let is_blank = |l: usize| rope.line(l).chars().all(|c| c.is_whitespace());
    let cur_blank = is_blank(cur_line);

    let mut start_line = cur_line;
    while start_line > 0 && is_blank(start_line - 1) == cur_blank {
        start_line -= 1;
    }
    let mut end_line = cur_line;
    while end_line + 1 < total_lines && is_blank(end_line + 1) == cur_blank {
        end_line += 1;
    }
    if !inner && !cur_blank {
        while end_line + 1 < total_lines && is_blank(end_line + 1) {
            end_line += 1;
        }
    }
    let start_char = rope.line_to_char(start_line);
    let end_char = if end_line + 1 < total_lines {
        rope.line_to_char(end_line + 1)
    } else {
        rope.len_chars()
    };
    Some((start_char, end_char))
}

/// Finds all occurrences of `needle` in `rope` without copying the whole rope into a `String`.
/// Returns `(start_char, end_char)` pairs.
pub fn find_all_occurrences(rope: &Rope, needle: &str) -> Vec<(usize, usize)> {
    if needle.is_empty() {
        return Vec::new();
    }
    let needle_bytes = needle.as_bytes();
    let needle_len = needle_bytes.len();
    let needle_chars = needle.chars().count();
    let mut results = Vec::new();

    // Stream rope chunks with a single reused boundary buffer (zero allocs inside loop!)
    let mut chunk_byte_offset = 0usize;
    let mut tail = String::with_capacity(needle_len);
    let mut bridge = String::with_capacity(needle_len * 2);

    for chunk in rope.chunks() {
        // 1. Check cross-chunk boundary matches using `tail + prefix of chunk`
        if !tail.is_empty() && needle_len > 1 {
            let tail_len = tail.len();
            let prefix_len = chunk
                .char_indices()
                .take_while(|&(i, _)| i < needle_len - 1)
                .last()
                .map(|(i, c)| i + c.len_utf8())
                .unwrap_or(0);
            if prefix_len > 0 {
                bridge.clear();
                bridge.push_str(&tail);
                bridge.push_str(&chunk[..prefix_len]);
                let mut pos = 0;
                while let Some(rel) = bridge[pos..].find(needle) {
                    let abs_in_bridge = pos + rel;
                    if abs_in_bridge < tail_len && abs_in_bridge + needle_len > tail_len {
                        let abs_byte = chunk_byte_offset - tail_len + abs_in_bridge;
                        let char_idx = rope.byte_to_char(abs_byte);
                        results.push((char_idx, char_idx + needle_chars));
                    }
                    pos = abs_in_bridge + 1;
                    while pos < bridge.len() && !bridge.is_char_boundary(pos) {
                        pos += 1;
                    }
                }
            }
        }

        // 2. Search directly inside the chunk slice (zero allocation!)
        let mut search_start = 0;
        while let Some(rel_byte) = chunk[search_start..].find(needle) {
            let abs_byte = chunk_byte_offset + search_start + rel_byte;
            let char_idx = rope.byte_to_char(abs_byte);
            results.push((char_idx, char_idx + needle_chars));
            search_start += rel_byte + needle_len;
        }

        // Keep up to `needle_len - 1` trailing bytes for boundary matching with next chunk
        tail.clear();
        if needle_len > 1 {
            let keep_from = chunk.len().saturating_sub(needle_len - 1);
            let mut valid = keep_from;
            while valid < chunk.len() && !chunk.is_char_boundary(valid) {
                valid += 1;
            }
            tail.push_str(&chunk[valid..]);
        }
        chunk_byte_offset += chunk.len();
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_and_text_object_motions() {
        let rope = Rope::from_str("fn foo(bar: \"hello world\") {}");
        assert_eq!(move_word_forward(&rope, 0, 1, false), 3); // "foo"
        assert_eq!(move_word_end(&rope, 3, 1, false), 5); // end of "foo"
        assert_eq!(move_word_backward(&rope, 7, 1, false), 6); // "("

        // Inner quotes ci"
        let (s, e) = text_object_range(&rope, 15, true, '"').unwrap();
        assert_eq!(rope.slice(s..e).to_string(), "hello world");

        // Inner parens ci(
        let (s, e) = text_object_range(&rope, 15, true, '(').unwrap();
        assert_eq!(rope.slice(s..e).to_string(), "bar: \"hello world\"");

        // Match bracket %
        assert_eq!(match_bracket(&rope, 6), Some(25));
        assert_eq!(match_bracket(&rope, 25), Some(6));
    }
}
