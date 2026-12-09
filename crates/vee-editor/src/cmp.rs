use std::collections::HashMap;
use std::path::{Path, PathBuf};

use ropey::Rope;
use vee_core::BufferKind;

use crate::config::{CmpConfig, CmpSourceConfig, expand_tilde};

/// A single inline completion candidate from a configured `cmp` source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionItem {
    /// Display label shown in the completion menu.
    pub label: String,
    /// Actual text inserted to replace the `replace_len` characters before the cursor.
    pub insert_text: String,
    /// Detail / kind / source badge displayed on the right side of the menu.
    pub detail: String,
    /// Source name (`"lsp"`, `"path"`, `"buffer"`).
    pub source: &'static str,
    /// Number of characters immediately before the cursor to replace on confirm.
    pub replace_len: usize,
    /// Composite ranking key (higher = better).
    pub score: i64,
}

/// Active inline completion popup state.
#[derive(Debug, Clone)]
pub struct CmpState {
    pub items: Vec<CompletionItem>,
    pub selected: usize,
}

impl CmpState {
    pub fn to_overlay_items(&self) -> Vec<(String, String)> {
        self.items
            .iter()
            .map(|it| {
                let badge = match it.source {
                    "lsp" => "[LSP]",
                    "path" => "[Path]",
                    "buffer" => "[Buf]",
                    other => other,
                };
                let detail = if it.detail.is_empty() {
                    badge.to_string()
                } else {
                    format!("{} {badge}", it.detail)
                };
                (it.label.clone(), detail)
            })
            .collect()
    }
}

/// Context snapshot at the primary cursor for completion source evaluation & ranking.
pub struct CompletionContext<'a> {
    pub rope: &'a Rope,
    pub buffer_kind: &'a BufferKind,
    pub workspace_root: &'a Path,
    pub cursor_line: usize,
    pub cursor_col: usize,
    pub has_lsp: bool,
    pub manual: bool,
    pub lsp_items: &'a [(String, String)],
}

/// Extracts the identifier prefix immediately before `cursor_col` on `line_text`.
pub fn extract_word_prefix(line_before_cursor: &str) -> &str {
    let bytes = line_before_cursor.as_bytes();
    let mut start = bytes.len();
    for (idx, ch) in line_before_cursor.char_indices().rev() {
        if is_word_char(ch) {
            start = idx;
        } else {
            break;
        }
    }
    &line_before_cursor[start..]
}

/// Detects a filesystem path token immediately before the cursor (e.g. `./src/ma`, `~/Pro`, `/etc/ho`).
/// Returns `(dir_part_including_slash, file_prefix)` if the token looks like a path.
pub fn extract_path_prefix(line_before_cursor: &str) -> Option<(&str, &str)> {
    let mut start = line_before_cursor.len();
    for (idx, ch) in line_before_cursor.char_indices().rev() {
        if is_path_char(ch) {
            start = idx;
        } else {
            break;
        }
    }
    let token = &line_before_cursor[start..];
    if token.is_empty() {
        return None;
    }
    // Must contain `/` (or start with `~/` / `./` / `../` / `/`) to be recognized as a real path
    let slash_pos = token.rfind('/')?;
    let dir_part = &token[..=slash_pos];
    let file_prefix = &token[slash_pos + 1..];
    Some((dir_part, file_prefix))
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn is_path_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '~' | '+')
}

/// Computes fuzzy/prefix match score between `prefix` and `candidate`.
/// Returns `None` if `candidate` does not match `prefix`.
pub fn match_score(prefix: &str, candidate: &str) -> Option<i64> {
    if prefix.is_empty() {
        return Some(10);
    }
    if candidate == prefix {
        return Some(1000);
    }
    if candidate.starts_with(prefix) {
        let len_penalty = (candidate.len().saturating_sub(prefix.len())).min(60) as i64;
        return Some(800 - len_penalty);
    }
    let p_low = prefix.to_ascii_lowercase();
    let c_low = candidate.to_ascii_lowercase();
    if c_low.starts_with(&p_low) {
        let len_penalty = (candidate.len().saturating_sub(prefix.len())).min(60) as i64;
        return Some(650 - len_penalty);
    }
    // Subsequence fuzzy match with word-boundary bonus
    let mut p_chars = p_low.chars().peekable();
    let mut score: i64 = 200;
    let mut prev_matched = false;
    let mut prev_ch = '\0';
    for (i, ch) in c_low.chars().enumerate() {
        if p_chars.peek() == Some(&ch) {
            p_chars.next();
            if prev_matched {
                score += 25;
            }
            if i == 0 || matches!(prev_ch, '_' | '-' | '/' | '.') {
                score += 35;
            }
            prev_matched = true;
        } else {
            prev_matched = false;
        }
        prev_ch = ch;
    }
    if p_chars.peek().is_none() {
        let len_penalty = (candidate.len().saturating_sub(prefix.len())).min(80) as i64;
        Some(score - len_penalty)
    } else {
        None
    }
}

/// Computes a context-aware relevance bonus for a completion source based on buffer kind & cursor context.
fn source_context_bonus(
    src: &CmpSourceConfig,
    ctx: &CompletionContext<'_>,
    in_path_context: bool,
) -> Option<i64> {
    if !src.enabled {
        return None;
    }
    // Group index: lower group_index = higher priority (matching nvim-cmp)
    let group_base = (10_i64.saturating_sub(src.group_index as i64)) * 100_000;
    let prio_base = src.priority as i64 * 100;

    match src.name.as_str() {
        "lsp" | "nvim_lsp" => {
            if !ctx.has_lsp || !matches!(ctx.buffer_kind, BufferKind::File(_)) {
                return None;
            }
            // If user is explicitly typing a filesystem path, let `path` rank above `lsp`
            let bonus = if in_path_context { -250_000 } else { 150_000 };
            Some(group_base + prio_base + bonus)
        }
        "path" => {
            if !in_path_context && !matches!(ctx.buffer_kind, BufferKind::Oil(_)) {
                return None;
            }
            // Path completions are highly relevant when typing a real path or editing an Oil buffer
            let bonus = if in_path_context { 300_000 } else { 100_000 };
            Some(group_base + prio_base + bonus)
        }
        "buffer" => {
            // Buffer words are relevant in all editable buffers; slightly lower than LSP/Path when those apply
            let bonus = if in_path_context { -50_000 } else { 0 };
            Some(group_base + prio_base + bonus)
        }
        _ => None,
    }
}

/// Collects, ranks, and deduplicates inline completion items across all configured sources.
pub fn collect_completions(cfg: &CmpConfig, ctx: &CompletionContext<'_>) -> Vec<CompletionItem> {
    if !cfg.enabled || ctx.cursor_line >= ctx.rope.len_lines() {
        return Vec::new();
    }

    let line_str = ctx.rope.line(ctx.cursor_line).to_string();
    let before_cursor: String = line_str
        .chars()
        .take_while(|&c| c != '\n' && c != '\r')
        .take(ctx.cursor_col)
        .collect();

    let path_ctx = extract_path_prefix(&before_cursor);
    let in_path_context = path_ctx.is_some();
    let word_prefix = extract_word_prefix(&before_cursor);
    let word_len = word_prefix.chars().count();

    let mut best_by_label: HashMap<String, CompletionItem> = HashMap::new();

    for src in &cfg.sources {
        let Some(src_rank) = source_context_bonus(src, ctx, in_path_context) else {
            continue;
        };
        let min_kw = src.keyword_length.unwrap_or(cfg.min_keyword_length);
        let max_src = src.max_item_count.unwrap_or(cfg.max_items);

        let mut produced: Vec<CompletionItem> = match src.name.as_str() {
            "lsp" | "nvim_lsp" => {
                if !ctx.manual && word_len < min_kw && !before_cursor.ends_with(['.', ':', '>']) {
                    continue;
                }
                collect_lsp_source(ctx.lsp_items, word_prefix, src_rank)
            }
            "path" => {
                let Some((dir_part, file_prefix)) = path_ctx else {
                    continue;
                };
                collect_path_source(ctx, dir_part, file_prefix, src_rank)
            }
            "buffer" => {
                if !ctx.manual && word_len < min_kw {
                    continue;
                }
                if word_prefix.is_empty() && !ctx.manual {
                    continue;
                }
                collect_buffer_source(ctx.rope, ctx.cursor_line, ctx.cursor_col, word_prefix, src_rank)
            }
            _ => continue,
        };

        produced.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.label.cmp(&b.label)));
        produced.truncate(max_src);

        for item in produced {
            best_by_label
                .entry(item.label.clone())
                .and_modify(|existing| {
                    if item.score > existing.score {
                        *existing = item.clone();
                    }
                })
                .or_insert(item);
        }
    }

    let mut out: Vec<CompletionItem> = best_by_label.into_values().collect();
    out.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.label.cmp(&b.label)));
    out.truncate(cfg.max_items);
    out
}

fn collect_lsp_source(
    lsp_items: &[(String, String)],
    word_prefix: &str,
    src_rank: i64,
) -> Vec<CompletionItem> {
    let replace_len = word_prefix.chars().count();
    let mut out = Vec::new();
    for (label, detail) in lsp_items {
        let Some(ms) = match_score(word_prefix, label) else {
            continue;
        };
        out.push(CompletionItem {
            label: label.clone(),
            insert_text: label.clone(),
            detail: detail.clone(),
            source: "lsp",
            replace_len,
            score: src_rank + ms,
        });
    }
    out
}

fn collect_path_source(
    ctx: &CompletionContext<'_>,
    dir_part: &str,
    file_prefix: &str,
    src_rank: i64,
) -> Vec<CompletionItem> {
    let base_dir: PathBuf = match ctx.buffer_kind {
        BufferKind::File(p) => p
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| ctx.workspace_root.to_path_buf()),
        BufferKind::Oil(d) => d.clone(),
        _ => ctx.workspace_root.to_path_buf(),
    };

    let target_dir = if dir_part.starts_with("~/") {
        expand_tilde(Path::new(dir_part))
    } else if dir_part.starts_with('/') {
        PathBuf::from(dir_part)
    } else {
        base_dir.join(dir_part)
    };

    let Ok(entries) = std::fs::read_dir(&target_dir) else {
        return Vec::new();
    };

    let show_hidden = file_prefix.starts_with('.');
    let replace_len = file_prefix.chars().count();
    let mut out = Vec::new();

    for entry in entries.flatten().take(256) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        let label = if is_dir { format!("{name}/") } else { name };
        let Some(ms) = match_score(file_prefix, &label) else {
            continue;
        };
        let dir_bonus = if is_dir { 20 } else { 0 };
        out.push(CompletionItem {
            insert_text: label.clone(),
            label,
            detail: if is_dir { "dir".into() } else { "file".into() },
            source: "path",
            replace_len,
            score: src_rank + ms + dir_bonus,
        });
    }

    out
}

fn collect_buffer_source(
    rope: &Rope,
    cursor_line: usize,
    cursor_col: usize,
    word_prefix: &str,
    src_rank: i64,
) -> Vec<CompletionItem> {
    // Bounded window around cursor (up to 4000 lines) for sub-millisecond latency on 50k-line files
    let total = rope.len_lines();
    let half_window = 2000usize;
    let start_line = cursor_line.saturating_sub(half_window);
    let end_line = (cursor_line + half_window).min(total);

    let mut words: HashMap<String, usize> = HashMap::new(); // word -> min line distance
    for line_idx in start_line..end_line {
        let dist = line_idx.abs_diff(cursor_line);
        let slice = rope.line(line_idx);
        let mut cur = String::new();
        let mut tok_start: usize = 0;
        for (col, ch) in slice.chars().enumerate() {
            if is_word_char(ch) {
                if cur.is_empty() {
                    tok_start = col;
                }
                cur.push(ch);
            } else if !cur.is_empty() {
                let is_cursor_token =
                    line_idx == cursor_line && cursor_col >= tok_start && cursor_col <= col;
                if !is_cursor_token && cur.len() >= 2 && cur != word_prefix {
                    words
                        .entry(std::mem::take(&mut cur))
                        .and_modify(|d| *d = (*d).min(dist))
                        .or_insert(dist);
                } else {
                    cur.clear();
                }
            }
        }
        if !cur.is_empty() {
            let line_len = slice.len_chars();
            let is_cursor_token =
                line_idx == cursor_line && cursor_col >= tok_start && cursor_col <= line_len;
            if !is_cursor_token && cur.len() >= 2 && cur != word_prefix {
                words
                    .entry(cur)
                    .and_modify(|d| *d = (*d).min(dist))
                    .or_insert(dist);
            }
        }
    }

    let replace_len = word_prefix.chars().count();
    let mut out = Vec::new();
    for (word, dist) in words {
        let Some(ms) = match_score(word_prefix, &word) else {
            continue;
        };
        // Proximity bonus: closer words rank higher (up to +100)
        let prox_bonus = 100_i64.saturating_sub(dist.min(100) as i64);
        out.push(CompletionItem {
            insert_text: word.clone(),
            label: word,
            detail: String::new(),
            source: "buffer",
            replace_len,
            score: src_rank + ms + prox_bonus,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn cmp_ranks_lsp_above_buffer_in_code_and_path_above_all_in_path_context() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join("src")).unwrap();
        std::fs::write(root.join("src/main.rs"), "").unwrap();
        std::fs::write(root.join("src/mod.rs"), "").unwrap();
        let file = root.join("lib.rs");

        let cfg = CmpConfig::default();

        // 1. Code context with LSP attached: LSP item ranks above buffer word
        let rope = Rope::from_str("let alpha_buf = 1;\nalph");
        let kind = BufferKind::File(file.clone());
        let lsp = vec![("alpha_lsp".to_string(), "fn()".to_string())];
        let ctx = CompletionContext {
            rope: &rope,
            buffer_kind: &kind,
            workspace_root: root,
            cursor_line: 1,
            cursor_col: 4,
            has_lsp: true,
            manual: false,
            lsp_items: &lsp,
        };
        let items = collect_completions(&cfg, &ctx);
        assert!(items.len() >= 2);
        assert_eq!(items[0].label, "alpha_lsp");
        assert_eq!(items[0].source, "lsp");
        assert_eq!(items[0].replace_len, 4);
        assert_eq!(items[1].label, "alpha_buf");
        assert_eq!(items[1].source, "buffer");

        // 2. Path context (`./src/m`): real filesystem path completions rank above LSP & buffer!
        let rope_path = Rope::from_str("let p = \"./src/m");
        let lsp_noise = vec![("main_fn".to_string(), "fn".to_string())];
        let ctx_path = CompletionContext {
            rope: &rope_path,
            buffer_kind: &kind,
            workspace_root: root,
            cursor_line: 0,
            cursor_col: 16,
            has_lsp: true,
            manual: false,
            lsp_items: &lsp_noise,
        };
        let path_items = collect_completions(&cfg, &ctx_path);
        assert!(!path_items.is_empty());
        assert_eq!(path_items[0].source, "path");
        assert!(path_items.iter().any(|i| i.label == "main.rs"));
        assert!(path_items.iter().any(|i| i.label == "mod.rs"));
        assert_eq!(path_items[0].replace_len, 1); // replaces `"m"` -> `"main.rs"`
    }

    #[test]
    fn cmp_buffer_source_ranks_closer_words_higher() {
        let dir = tempdir().unwrap();
        let mut src = String::from("let distant_target = 1;\n");
        for _ in 0..80 {
            src.push_str("let filler = 0;\n");
        }
        src.push_str("let distant_near = 2;\ndist");
        let rope = Rope::from_str(&src);
        let kind = BufferKind::Scratch("notes.md".into());
        let cfg = CmpConfig::default();
        let ctx = CompletionContext {
            rope: &rope,
            buffer_kind: &kind,
            workspace_root: dir.path(),
            cursor_line: 82,
            cursor_col: 4,
            has_lsp: false,
            manual: false,
            lsp_items: &[],
        };
        let items = collect_completions(&cfg, &ctx);
        assert_eq!(items[0].label, "distant_near");
        assert_eq!(items[1].label, "distant_target");
    }
}
