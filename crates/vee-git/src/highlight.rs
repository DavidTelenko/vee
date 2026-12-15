use std::borrow::Cow;

use vee_core::HighlightSpan;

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
    let mut spans = Vec::new();
    let mut offset = 0usize;
    let mut section = ActiveSection::None;

    for raw_line in text.split_inclusive('\n') {
        let line = raw_line.trim_end_matches(['\n', '\r']);
        let line_start = offset;
        offset += raw_line.len();

        if line.is_empty() {
            section = ActiveSection::None;
            continue;
        }

        // 1. Top-level headers (`Head:`, `Pull:`, `Rebase:`, `Merge:`, `Push:`, `Help:`, etc.)
        if section == ActiveSection::None {
            if let Some(colon) = line.find(':') {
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
                    push_span(&mut spans, line_start, line_start + colon + 1, hdr_cap);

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
                        push_span(&mut spans, val_start, val_start + val.len(), val_cap);
                    }
                    continue;
                }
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
                    push_span(&mut spans, line_start, line_start + ref_start, heading_cap);
                    let ref_str = &title[ref_start..];
                    let ref_cap = if is_hex_hash(ref_str) {
                        "fugitive.hash"
                    } else {
                        "fugitive.symbolic_ref"
                    };
                    push_span(
                        &mut spans,
                        line_start + ref_start,
                        line_start + title_end,
                        ref_cap,
                    );
                    highlighted_title = true;
                    break;
                }
            }
            if !highlighted_title {
                push_span(&mut spans, line_start, line_start + title_end, heading_cap);
            }
            // Count number inside `(...)`
            push_span(
                &mut spans,
                line_start + count_start,
                line_start + count_end,
                "fugitive.count",
            );
            continue;
        }

        // 3. Inline diff lines (match `syntax/fugitive.vim` fugitiveHunk + diff.vim)
        if line.starts_with("@@ ") || line.starts_with("@@@ ") {
            if let Some(end_markers) = line[2..].find(" @@") {
                let hunk_end = 2 + end_markers + 3;
                push_span(&mut spans, line_start, line_start + hunk_end, "diff.hunk");
                if hunk_end < line.len() {
                    push_span(
                        &mut spans,
                        line_start + hunk_end,
                        line_start + line.len(),
                        "comment",
                    );
                }
            } else {
                push_span(&mut spans, line_start, line_start + line.len(), "diff.hunk");
            }
            continue;
        }
        if line.starts_with("+++ ")
            || line.starts_with("--- ")
            || line.starts_with("diff --git ")
            || line.starts_with("index ")
        {
            push_span(
                &mut spans,
                line_start,
                line_start + line.len(),
                "diff.header",
            );
            continue;
        }
        if line.starts_with('+') {
            push_span(&mut spans, line_start, line_start + line.len(), "diff.plus");
            continue;
        }
        if line.starts_with('-') {
            push_span(
                &mut spans,
                line_start,
                line_start + line.len(),
                "diff.minus",
            );
            continue;
        }
        if line.starts_with("\\ No newline") {
            push_span(&mut spans, line_start, line_start + line.len(), "comment");
            continue;
        }

        // 4. Status modifiers (`? file`, `M file`, `A file`, `D file`, `R a -> b`, `UU file`)
        if let Some(mod_len) = is_status_modifier(line) {
            let mod_cap = match section {
                ActiveSection::Untracked => "fugitive.modifier.untracked",
                ActiveSection::Unstaged => "fugitive.modifier.unstaged",
                ActiveSection::Staged => "fugitive.modifier.staged",
                _ => "fugitive.modifier",
            };
            push_span(&mut spans, line_start, line_start + mod_len, mod_cap);
            continue;
        }

        // 5. Stash entries (`stash@{0} WIP on main: ...`)
        if line.starts_with("stash@{") {
            if let Some(end) = line.find('}') {
                push_span(
                    &mut spans,
                    line_start,
                    line_start + end + 1,
                    "fugitive.symbolic_ref",
                );
                continue;
            }
        }

        // 6. Rebase / sequencer lines (`done <hash> <msg>`, `stop <hash> <msg>`, `pick <hash> <msg>`)
        if let Some(sp1) = line.find(' ') {
            let first = &line[..sp1];
            let rest = &line[sp1 + 1..];
            if is_hex_hash(first) {
                push_span(&mut spans, line_start, line_start + sp1, "fugitive.hash");
                continue;
            }
            if first.len() >= 2 && first.bytes().all(|b| b.is_ascii_lowercase()) {
                let instr_cap = match first {
                    "done" => "fugitive.done",
                    "stop" => "fugitive.stop",
                    _ => "fugitive.instruction",
                };
                push_span(&mut spans, line_start, line_start + sp1, instr_cap);
                let hash_tok = rest.split_whitespace().next().unwrap_or("");
                if is_hex_hash(hash_tok) {
                    let h_start = line_start + sp1 + 1 + (rest.len() - rest.trim_start().len());
                    push_span(
                        &mut spans,
                        h_start,
                        h_start + hash_tok.len(),
                        "fugitive.hash",
                    );
                }
                continue;
            }
        }
    }

    spans
}

/// Highlights unified diffs (`:Gdiffsplit`, `:Git diff`, `:Git show`).
pub fn highlight_git_diff(text: &str) -> Vec<HighlightSpan> {
    let mut spans = Vec::new();
    let mut offset = 0usize;

    for raw_line in text.split_inclusive('\n') {
        let line = raw_line.trim_end_matches(['\n', '\r']);
        let line_start = offset;
        offset += raw_line.len();

        if line.is_empty() {
            continue;
        }

        if line.starts_with("commit ") {
            push_span(&mut spans, line_start, line_start + 6, "fugitive.header");
            let rest = &line[7..];
            let hash_end = rest.find(' ').unwrap_or(rest.len());
            push_span(
                &mut spans,
                line_start + 7,
                line_start + 7 + hash_end,
                "fugitive.hash",
            );
            if hash_end < rest.len() {
                push_span(
                    &mut spans,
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
                    &mut spans,
                    line_start,
                    line_start + colon + 1,
                    "fugitive.header",
                );
                if line.starts_with("Date:")
                    || line.starts_with("AuthorDate:")
                    || line.starts_with("CommitDate:")
                {
                    push_span(
                        &mut spans,
                        line_start + colon + 1,
                        line_start + line.len(),
                        "attribute",
                    );
                } else {
                    push_span(
                        &mut spans,
                        line_start + colon + 1,
                        line_start + line.len(),
                        "string",
                    );
                }
            } else if let Some(sp) = line.find(' ') {
                push_span(&mut spans, line_start, line_start + sp, "fugitive.header");
                push_span(
                    &mut spans,
                    line_start + sp + 1,
                    line_start + line.len(),
                    "fugitive.hash",
                );
            }
        } else if line.starts_with("diff --git ")
            || line.starts_with("index ")
            || line.starts_with("--- ")
            || line.starts_with("+++ ")
            || line.starts_with("new file mode ")
            || line.starts_with("deleted file mode ")
            || line.starts_with("old mode ")
            || line.starts_with("new mode ")
            || line.starts_with("rename from ")
            || line.starts_with("rename to ")
            || line.starts_with("similarity index ")
            || line.starts_with("Binary files ")
        {
            push_span(
                &mut spans,
                line_start,
                line_start + line.len(),
                "diff.header",
            );
        } else if line.starts_with("@@ ") || line.starts_with("@@@ ") {
            if let Some(end_markers) = line[2..].find(" @@") {
                let hunk_end = 2 + end_markers + 3;
                push_span(&mut spans, line_start, line_start + hunk_end, "diff.hunk");
                if hunk_end < line.len() {
                    push_span(
                        &mut spans,
                        line_start + hunk_end,
                        line_start + line.len(),
                        "comment",
                    );
                }
            } else {
                push_span(&mut spans, line_start, line_start + line.len(), "diff.hunk");
            }
        } else if line.starts_with('+') {
            push_span(&mut spans, line_start, line_start + line.len(), "diff.plus");
        } else if line.starts_with('-') {
            push_span(
                &mut spans,
                line_start,
                line_start + line.len(),
                "diff.minus",
            );
        } else if line.starts_with("\\ No newline") {
            push_span(&mut spans, line_start, line_start + line.len(), "comment");
        }
    }

    spans
}

/// Highlights `:Git commit` message buffers (including `#` comments and `-v` verbose diffs).
pub fn highlight_git_commit(text: &str) -> Vec<HighlightSpan> {
    let mut spans = Vec::new();
    let mut offset = 0usize;
    let mut in_diff = false;
    let mut line_no = 0usize;

    for raw_line in text.split_inclusive('\n') {
        let line = raw_line.trim_end_matches(['\n', '\r']);
        let line_start = offset;
        offset += raw_line.len();
        line_no += 1;

        if line.starts_with("# ------------------------ >8 ------------------------") {
            in_diff = true;
            push_span(&mut spans, line_start, line_start + line.len(), "comment");
            continue;
        }
        if line.starts_with("diff --git ") {
            in_diff = true;
        }

        if in_diff {
            if line.starts_with("diff --git ")
                || line.starts_with("index ")
                || line.starts_with("--- ")
                || line.starts_with("+++ ")
            {
                push_span(
                    &mut spans,
                    line_start,
                    line_start + line.len(),
                    "diff.header",
                );
            } else if line.starts_with("@@ ") {
                push_span(&mut spans, line_start, line_start + line.len(), "diff.hunk");
            } else if line.starts_with('+') {
                push_span(&mut spans, line_start, line_start + line.len(), "diff.plus");
            } else if line.starts_with('-') {
                push_span(
                    &mut spans,
                    line_start,
                    line_start + line.len(),
                    "diff.minus",
                );
            }
            continue;
        }

        if line.starts_with('#') {
            push_span(&mut spans, line_start, line_start + line.len(), "comment");
        } else if line_no == 1 && !line.is_empty() {
            // Summary line: highlight over-50-char overflow softly or highlight summary cleanly
            let summary_len = line.len().min(72);
            push_span(
                &mut spans,
                line_start,
                line_start + summary_len,
                "fugitive.heading",
            );
            if line.len() > 72 {
                push_span(
                    &mut spans,
                    line_start + 72,
                    line_start + line.len(),
                    "diagnostic.warning",
                );
            }
        }
    }

    spans
}

/// Highlights `:Gclog` / `:Git log` buffers.
pub fn highlight_git_log(text: &str) -> Vec<HighlightSpan> {
    let mut spans = Vec::new();
    let mut offset = 0usize;

    for raw_line in text.split_inclusive('\n') {
        let line = raw_line.trim_end_matches(['\n', '\r']);
        let line_start = offset;
        offset += raw_line.len();

        if line.is_empty() {
            continue;
        }

        if line.starts_with("commit ") {
            push_span(&mut spans, line_start, line_start + 6, "fugitive.header");
            let rest = &line[7..];
            let hash_end = rest.find(' ').unwrap_or(rest.len());
            push_span(
                &mut spans,
                line_start + 7,
                line_start + 7 + hash_end,
                "fugitive.hash",
            );
            if hash_end < rest.len() {
                push_span(
                    &mut spans,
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
                    &mut spans,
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
                    &mut spans,
                    line_start + colon + 1,
                    line_start + line.len(),
                    cap,
                );
            }
        } else if line.starts_with("diff --git ")
            || line.starts_with("index ")
            || line.starts_with("--- ")
            || line.starts_with("+++ ")
        {
            push_span(
                &mut spans,
                line_start,
                line_start + line.len(),
                "diff.header",
            );
        } else if line.starts_with("@@ ") {
            push_span(&mut spans, line_start, line_start + line.len(), "diff.hunk");
        } else if line.starts_with('+') && !line.starts_with("+++") {
            push_span(&mut spans, line_start, line_start + line.len(), "diff.plus");
        } else if line.starts_with('-') && !line.starts_with("---") {
            push_span(
                &mut spans,
                line_start,
                line_start + line.len(),
                "diff.minus",
            );
        } else if let Some(sp) = line.find(' ') {
            // `--oneline` format: `<hash> <subject>`
            let tok = &line[..sp];
            if is_hex_hash(tok) {
                push_span(&mut spans, line_start, line_start + sp, "fugitive.hash");
            } else if line.starts_with(' ') && line.contains(" | ") {
                // `--stat` line: ` path/to/file | 10 +++---`
                if let Some(bar) = line.find(" | ") {
                    let graph = &line[bar + 3..];
                    for (i, ch) in graph.char_indices() {
                        if ch == '+' {
                            push_span(
                                &mut spans,
                                line_start + bar + 3 + i,
                                line_start + bar + 3 + i + 1,
                                "diff.plus",
                            );
                        } else if ch == '-' {
                            push_span(
                                &mut spans,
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

    spans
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
