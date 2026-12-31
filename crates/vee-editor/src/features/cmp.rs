use std::collections::HashMap;
use std::path::{Path, PathBuf};

use ropey::{Rope, RopeSlice};
use vee_core::BufferKind;
use vee_lsp::{LspCompletionItem, LspCompletionKind, LspTextEdit};
use vee_ui::{CompletionKind, CompletionOverlayItem};

use crate::config::{CmpConfig, CmpSourceConfig, expand_path_vars, home_dir};

/// Options controlling filesystem path completion via the `cmp` `"path"` source.
#[derive(Debug, Clone, Copy, Default)]
pub struct PathCompletionOptions {
    /// When `true`, only directory entries (including symlinks to directories) are suggested.
    pub dirs_only: bool,
    /// When `true`, prepend the typed directory prefix to each item's `label` and `insert_text`
    /// (used by Ex command-line completion, which replaces the full argument token).
    pub include_dir_prefix: bool,
}

/// Maps an LSP 3.17 `CompletionItemKind` to `vee_ui::CompletionKind`.
pub fn map_lsp_kind(kind: Option<LspCompletionKind>) -> CompletionKind {
    match kind {
        Some(LspCompletionKind::Text) | None => CompletionKind::Text,
        Some(LspCompletionKind::Method) => CompletionKind::Method,
        Some(LspCompletionKind::Function) => CompletionKind::Function,
        Some(LspCompletionKind::Constructor) => CompletionKind::Constructor,
        Some(LspCompletionKind::Field) => CompletionKind::Field,
        Some(LspCompletionKind::Variable) => CompletionKind::Variable,
        Some(LspCompletionKind::Class) => CompletionKind::Class,
        Some(LspCompletionKind::Interface) => CompletionKind::Interface,
        Some(LspCompletionKind::Module) => CompletionKind::Module,
        Some(LspCompletionKind::Property) => CompletionKind::Property,
        Some(LspCompletionKind::Unit) => CompletionKind::Unit,
        Some(LspCompletionKind::Value) => CompletionKind::Value,
        Some(LspCompletionKind::Enum) => CompletionKind::Enum,
        Some(LspCompletionKind::Keyword) => CompletionKind::Keyword,
        Some(LspCompletionKind::Snippet) => CompletionKind::Snippet,
        Some(LspCompletionKind::Color) => CompletionKind::Color,
        Some(LspCompletionKind::File) => CompletionKind::File,
        Some(LspCompletionKind::Reference) => CompletionKind::Reference,
        Some(LspCompletionKind::Folder) => CompletionKind::Folder,
        Some(LspCompletionKind::EnumMember) => CompletionKind::EnumMember,
        Some(LspCompletionKind::Constant) => CompletionKind::Constant,
        Some(LspCompletionKind::Struct) => CompletionKind::Struct,
        Some(LspCompletionKind::Event) => CompletionKind::Event,
        Some(LspCompletionKind::Operator) => CompletionKind::Operator,
        Some(LspCompletionKind::TypeParameter) => CompletionKind::TypeParameter,
    }
}

/// Converts an LSP UTF-16 column offset on `line_slice` into a char column offset (stopping before `\r`/`\n`).
pub(crate) fn utf16_col_to_char_col(line_slice: RopeSlice<'_>, utf16_col: usize) -> usize {
    let mut u16_acc = 0usize;
    let mut char_off = 0usize;
    for ch in line_slice.chars() {
        if ch == '\n' || ch == '\r' || u16_acc >= utf16_col {
            break;
        }
        u16_acc += ch.len_utf16();
        char_off += 1;
    }
    char_off
}

fn slice_from_char(s: &str, char_idx: usize) -> &str {
    match s.char_indices().nth(char_idx) {
        Some((byte_idx, _)) => &s[byte_idx..],
        None => "",
    }
}

/// A single inline completion candidate from a configured `cmp` source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionItem {
    /// Display label shown in the completion menu.
    pub label: String,
    /// Actual text inserted to replace `[cursor - replace_len .. cursor + replace_after]`.
    pub insert_text: String,
    /// Optional detail (e.g. LSP signature/type) displayed after the suggestion.
    pub detail: String,
    /// Semantic kind (LSP entity kind or non-LSP source kind) for icon + colorization.
    pub kind: CompletionKind,
    /// Source name (`"lsp"`, `"path"`, `"buffer"`).
    pub source: &'static str,
    /// Number of characters immediately before the cursor to replace on confirm.
    pub replace_len: usize,
    /// Number of characters immediately after the cursor to replace on confirm (from LSP `textEdit`).
    pub replace_after: usize,
    /// Optional LSP `additionalTextEdits` applied only when confirming the completion.
    pub additional_text_edits: Vec<LspTextEdit>,
    /// Composite ranking key (higher = better).
    pub score: i64,
}

/// Active inline completion popup state.
#[derive(Debug, Clone)]
pub struct CmpState {
    pub items: Vec<CompletionItem>,
    /// Currently selected/preselected item index (starts at `0` so the first item is preselected).
    pub selected: usize,
    /// Whether `<Down>`/`<Up>` has already inserted the currently selected item into the buffer.
    pub inserted: bool,
    /// Original typed prefix before any `<Down>`/`<Up>` inline insertion (for match highlight).
    pub prefix: String,
    /// Exact characters before the original cursor spanning the widest candidate replacement.
    pub original_before: String,
    /// Exact characters after the original cursor spanning the widest candidate replacement.
    pub original_after: String,
    /// Number of characters currently before the cursor belonging to the active completion slot.
    pub active_before_len: usize,
    /// Number of characters currently after the cursor belonging to the active completion slot.
    pub active_after_len: usize,
    /// Buffer line where this completion popup was anchored.
    pub anchor_line: usize,
    /// Buffer character column where the popup's left edge is pinned (start of the token when opened).
    pub anchor_col: usize,
}

impl CmpState {
    pub fn new(
        items: Vec<CompletionItem>,
        prefix: String,
        rope: &Rope,
        cursor_line: usize,
        cursor_col: usize,
    ) -> Self {
        let first_replace_len = items
            .first()
            .map(|it| it.replace_len)
            .unwrap_or_else(|| prefix.chars().count());
        let base_before = items
            .iter()
            .map(|it| it.replace_len)
            .max()
            .unwrap_or(first_replace_len);
        let base_after = items.iter().map(|it| it.replace_after).max().unwrap_or(0);
        let line_chars: Vec<char> = if cursor_line < rope.len_lines() {
            rope.line(cursor_line)
                .chars()
                .take_while(|&c| c != '\n' && c != '\r')
                .collect()
        } else {
            Vec::new()
        };
        let col = cursor_col.min(line_chars.len());
        let before_start = col.saturating_sub(base_before);
        let after_end = (col + base_after).min(line_chars.len());
        let original_before: String = line_chars[before_start..col].iter().collect();
        let original_after: String = line_chars[col..after_end].iter().collect();
        let active_before_len = original_before.chars().count();
        let active_after_len = original_after.chars().count();
        let anchor_col = cursor_col.saturating_sub(first_replace_len);
        Self {
            items,
            selected: 0,
            inserted: false,
            prefix,
            original_before,
            original_after,
            active_before_len,
            active_after_len,
            anchor_line: cursor_line,
            anchor_col,
        }
    }

    /// Computes `(before_cursor_text, after_cursor_text)` to substitute for the active slot
    /// when previewing item `idx`, preserving any prefix/suffix outside that item's edit range.
    pub fn preview_replacement(&self, idx: usize) -> Option<(String, String)> {
        let item = self.items.get(idx)?;
        let base_before = self.original_before.chars().count();
        let keep_before = base_before.saturating_sub(item.replace_len);
        let mut before_text: String = self.original_before.chars().take(keep_before).collect();
        before_text.push_str(&item.insert_text);
        let after_text: String = self
            .original_after
            .chars()
            .skip(item.replace_after)
            .collect();
        Some((before_text, after_text))
    }

    pub fn to_overlay_items(&self) -> Vec<CompletionOverlayItem> {
        self.items
            .iter()
            .map(|it| CompletionOverlayItem {
                label: it.label.clone(),
                detail: it.detail.clone(),
                kind: it.kind,
            })
            .collect()
    }
}

/// Extracts the active completion query prefix (path file prefix or word prefix) at `(cursor_line, cursor_col)`.
pub fn active_completion_prefix(rope: &Rope, cursor_line: usize, cursor_col: usize) -> String {
    if cursor_line >= rope.len_lines() {
        return String::new();
    }
    let line_str = rope.line(cursor_line).to_string();
    let before_cursor: String = line_str
        .chars()
        .take_while(|&c| c != '\n' && c != '\r')
        .take(cursor_col)
        .collect();
    if let Some((_, file_prefix)) = extract_path_prefix(&before_cursor) {
        file_prefix.to_string()
    } else {
        extract_word_prefix(&before_cursor).to_string()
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
    pub lsp_items: &'a [LspCompletionItem],
    pub spell_items: &'a [LspCompletionItem],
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

/// Splits a path argument (e.g. `src/ma`, `~/Pro`, `crates`) at the last path separator
/// into `(dir_part_including_sep, file_prefix)`.
pub fn split_path_partial(partial: &str) -> (&str, &str) {
    match partial.rfind(['/', '\\']) {
        Some(idx) => (&partial[..=idx], &partial[idx + 1..]),
        None => ("", partial),
    }
}

/// Detects a `:cd` / `:chdir` path argument in a `BufferKind::CommandWindow` (`q:`) line,
/// allowing bare relative directory prefixes (before any `/`) to trigger the `cmp` `"path"` source.
fn extract_cmdwin_cd_path_prefix(line_before_cursor: &str) -> Option<(&str, &str)> {
    let trimmed = line_before_cursor.trim_start();
    let rest = trimmed
        .strip_prefix("cd")
        .or_else(|| trimmed.strip_prefix("chdir"))?;
    let after_ws = rest.strip_prefix(|c: char| c.is_whitespace())?.trim_start();
    Some(split_path_partial(after_ws))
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
    if candidate.len() >= prefix.len()
        && candidate.is_char_boundary(prefix.len())
        && candidate[..prefix.len()].eq_ignore_ascii_case(prefix)
    {
        let len_penalty = (candidate.len().saturating_sub(prefix.len())).min(60) as i64;
        return Some(650 - len_penalty);
    }
    // Subsequence fuzzy match with word-boundary bonus (zero heap allocations)
    let mut p_chars = prefix.chars().map(|c| c.to_ascii_lowercase()).peekable();
    let mut score: i64 = 200;
    let mut prev_matched = false;
    let mut prev_ch = '\0';
    for (i, raw_ch) in candidate.chars().enumerate() {
        let ch = raw_ch.to_ascii_lowercase();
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
        "lsp" => {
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
        "spell" => {
            // Spell suggestions are relevant in editable buffers; keep below paths when completing paths
            let bonus = if in_path_context { -100_000 } else { 0 };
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

    let cmdwin_cd_path = if matches!(ctx.buffer_kind, BufferKind::CommandWindow) {
        extract_cmdwin_cd_path_prefix(&before_cursor)
    } else {
        None
    };
    let path_ctx = cmdwin_cd_path.or_else(|| extract_path_prefix(&before_cursor));
    let path_dirs_only = cmdwin_cd_path.is_some();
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
            "lsp" => {
                if !ctx.manual && word_len < min_kw && !before_cursor.ends_with(['.', ':', '>']) {
                    continue;
                }
                collect_lsp_source(ctx, &before_cursor, word_prefix, src_rank)
            }
            "path" => {
                let Some((dir_part, file_prefix)) = path_ctx else {
                    continue;
                };
                collect_path_source(ctx, dir_part, file_prefix, src_rank, path_dirs_only)
            }
            "buffer" => {
                if !ctx.manual && word_len < min_kw {
                    continue;
                }
                if word_prefix.is_empty() && !ctx.manual {
                    continue;
                }
                collect_buffer_source(
                    ctx.rope,
                    ctx.cursor_line,
                    ctx.cursor_col,
                    word_prefix,
                    src_rank,
                )
            }
            "spell" => {
                if !ctx.manual && word_len < min_kw {
                    continue;
                }
                if word_prefix.is_empty() {
                    continue;
                }
                collect_spell_source(ctx.spell_items, word_prefix, src_rank)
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
    ctx: &CompletionContext<'_>,
    before_cursor: &str,
    word_prefix: &str,
    src_rank: i64,
) -> Vec<CompletionItem> {
    let default_replace_len = word_prefix.chars().count();
    let line_slice = ctx.rope.line(ctx.cursor_line);
    let mut out = Vec::new();
    for item in ctx.lsp_items {
        let (insert_text, replace_len, replace_after, edit_prefix) = if let Some(te) =
            &item.text_edit
            && te.start_line == ctx.cursor_line
            && te.end_line == ctx.cursor_line
        {
            let start_char = utf16_col_to_char_col(line_slice, te.start_col);
            let end_char = utf16_col_to_char_col(line_slice, te.end_col);
            if start_char <= ctx.cursor_col {
                (
                    te.new_text.clone(),
                    ctx.cursor_col - start_char,
                    end_char.saturating_sub(ctx.cursor_col),
                    slice_from_char(before_cursor, start_char),
                )
            } else {
                (te.new_text.clone(), default_replace_len, 0, word_prefix)
            }
        } else {
            (
                item.insert_text
                    .clone()
                    .unwrap_or_else(|| item.label.clone()),
                default_replace_len,
                0,
                word_prefix,
            )
        };

        let ms = if word_prefix.is_empty() {
            Some(10)
        } else {
            let filter_target = item.filter_text.as_deref().unwrap_or(&item.label);
            let stripped = filter_target.strip_prefix('.').unwrap_or(filter_target);
            let word_ms = match_score(word_prefix, stripped);
            let edit_ms = if edit_prefix != word_prefix {
                match_score(edit_prefix, filter_target)
            } else {
                None
            };
            match (word_ms, edit_ms) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            }
        };
        let Some(ms) = ms else {
            continue;
        };

        out.push(CompletionItem {
            label: item.label.clone(),
            insert_text,
            detail: item.detail.clone(),
            kind: map_lsp_kind(item.kind),
            source: "lsp",
            replace_len,
            replace_after,
            additional_text_edits: item.additional_text_edits.clone(),
            score: src_rank + ms,
        });
    }
    out
}

fn collect_spell_source(
    spell_items: &[LspCompletionItem],
    word_prefix: &str,
    src_rank: i64,
) -> Vec<CompletionItem> {
    let replace_len = word_prefix.chars().count();
    let mut out = Vec::new();
    for (idx, item) in spell_items.iter().enumerate() {
        // Preserve `vee-spell`'s ranking order (prefix matches first, then edit-distance suggestions).
        let bonus = 1_000 - (idx as i64 * 10);
        out.push(CompletionItem {
            label: item.label.clone(),
            insert_text: item
                .insert_text
                .clone()
                .unwrap_or_else(|| item.label.clone()),
            detail: if item.detail.is_empty() {
                "spell".to_string()
            } else {
                item.detail.clone()
            },
            kind: CompletionKind::Spell,
            source: "spell",
            replace_len,
            replace_after: 0,
            additional_text_edits: Vec::new(),
            score: src_rank + bonus,
        });
    }
    out
}

/// Evaluates the configured `cmp` `"path"` source for an explicit path argument
/// (used by Ex commands such as `:cd`, `:oil`, `:e`, `:w`, `:sp`, `:vs`).
///
/// Honors `cfg.enabled`, `"path"` source enablement, `group_index`/`priority`,
/// and `max_item_count` / `cfg.max_items`.
pub fn collect_path_completions(
    cfg: &CmpConfig,
    base_dir: &Path,
    partial: &str,
    opts: PathCompletionOptions,
) -> Vec<CompletionItem> {
    if !cfg.enabled {
        return Vec::new();
    }
    let Some(src) = cfg.sources.iter().find(|s| s.name == "path" && s.enabled) else {
        return Vec::new();
    };
    let group_base = (10_i64.saturating_sub(src.group_index as i64)) * 100_000;
    let prio_base = src.priority as i64 * 100;
    let src_rank = group_base + prio_base + 300_000;
    let max_items = src.max_item_count.unwrap_or(cfg.max_items);

    let (dir_part, file_prefix) = split_path_partial(partial);
    let mut out = collect_path_entries(base_dir, dir_part, file_prefix, src_rank, opts);
    out.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.label.cmp(&b.label)));
    out.truncate(max_items);
    out
}

fn collect_path_entries(
    base_dir: &Path,
    dir_part: &str,
    file_prefix: &str,
    src_rank: i64,
    opts: PathCompletionOptions,
) -> Vec<CompletionItem> {
    let replace_len = if opts.include_dir_prefix {
        dir_part.chars().count() + file_prefix.chars().count()
    } else {
        file_prefix.chars().count()
    };
    let mut out = Vec::new();

    if dir_part.is_empty() && file_prefix == "~" && home_dir().is_some() {
        out.push(CompletionItem {
            insert_text: "~/".to_string(),
            label: "~/".to_string(),
            detail: String::new(),
            kind: CompletionKind::PathDir,
            source: "path",
            replace_len,
            replace_after: 0,
            additional_text_edits: Vec::new(),
            score: src_rank + 1020,
        });
    }

    if file_prefix == ".." {
        let label = if opts.include_dir_prefix {
            format!("{dir_part}../")
        } else {
            "../".to_string()
        };
        out.push(CompletionItem {
            insert_text: label.clone(),
            label,
            detail: String::new(),
            kind: CompletionKind::PathDir,
            source: "path",
            replace_len,
            replace_after: 0,
            additional_text_edits: Vec::new(),
            score: src_rank + 1020,
        });
    }

    let target_dir = if dir_part.is_empty() {
        base_dir.to_path_buf()
    } else {
        let expanded = expand_path_vars(Path::new(dir_part));
        if expanded.is_absolute() {
            expanded
        } else {
            base_dir.join(expanded)
        }
    };

    let Ok(entries) = std::fs::read_dir(&target_dir) else {
        return out;
    };

    let show_hidden = file_prefix.starts_with('.');

    for entry in entries.flatten().take(256) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        let is_dir = entry
            .file_type()
            .map(|t| t.is_dir() || (t.is_symlink() && entry.path().is_dir()))
            .unwrap_or(false);
        if opts.dirs_only && !is_dir {
            continue;
        }
        let entry_label = if is_dir {
            format!("{name}/")
        } else {
            name.clone()
        };
        let Some(ms) =
            match_score(file_prefix, &name).or_else(|| match_score(file_prefix, &entry_label))
        else {
            continue;
        };
        let label = if opts.include_dir_prefix {
            format!("{dir_part}{entry_label}")
        } else {
            entry_label
        };
        let dir_bonus = if is_dir { 20 } else { 0 };
        out.push(CompletionItem {
            insert_text: label.clone(),
            label,
            detail: String::new(),
            kind: if is_dir {
                CompletionKind::PathDir
            } else {
                CompletionKind::PathFile
            },
            source: "path",
            replace_len,
            replace_after: 0,
            additional_text_edits: Vec::new(),
            score: src_rank + ms + dir_bonus,
        });
    }

    out
}

fn collect_path_source(
    ctx: &CompletionContext<'_>,
    dir_part: &str,
    file_prefix: &str,
    src_rank: i64,
    dirs_only: bool,
) -> Vec<CompletionItem> {
    let base_dir: PathBuf = match ctx.buffer_kind {
        BufferKind::File(p) => p
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| ctx.workspace_root.to_path_buf()),
        BufferKind::Oil(d) => d.clone(),
        _ => ctx.workspace_root.to_path_buf(),
    };

    collect_path_entries(
        &base_dir,
        dir_part,
        file_prefix,
        src_rank,
        PathCompletionOptions {
            dirs_only,
            include_dir_prefix: false,
        },
    )
}

#[inline]
fn ascii_subseq_matches(prefix_low: &[u8], word: &[u8]) -> bool {
    let mut pi = 0usize;
    let plen = prefix_low.len();
    for &b in word {
        if b.to_ascii_lowercase() == prefix_low[pi] {
            pi += 1;
            if pi == plen {
                return true;
            }
        }
    }
    false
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

    let prefix_is_ascii = word_prefix.is_ascii() && !word_prefix.is_empty();
    let prefix_low_bytes: Vec<u8> = if prefix_is_ascii {
        word_prefix
            .bytes()
            .map(|b| b.to_ascii_lowercase())
            .collect()
    } else {
        Vec::new()
    };
    let mut words: HashMap<String, (usize, i64)> = HashMap::new(); // word -> (min_dist, match_score)
    let mut cur = String::with_capacity(64);

    let mut consider_word =
        |word: &str, line_idx: usize, tok_start: usize, tok_end: usize, dist: usize| {
            if word.len() < 2 || word == word_prefix {
                return;
            }
            if prefix_is_ascii && !ascii_subseq_matches(&prefix_low_bytes, word.as_bytes()) {
                return;
            }
            if line_idx == cursor_line && cursor_col >= tok_start && cursor_col <= tok_end {
                return;
            }
            if let Some((min_dist, _)) = words.get_mut(word) {
                if dist < *min_dist {
                    *min_dist = dist;
                }
                return;
            }
            if let Some(ms) = match_score(word_prefix, word) {
                words.insert(word.to_string(), (dist, ms));
            }
        };

    for line_idx in start_line..end_line {
        let dist = line_idx.abs_diff(cursor_line);
        let slice = rope.line(line_idx);
        // Fast path: single contiguous ASCII chunk (covers nearly all source lines)
        if let Some(line_str) = slice.as_str()
            && line_str.is_ascii()
        {
            let bytes = line_str.as_bytes();
            let mut i = 0usize;
            while i < bytes.len() {
                if bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' {
                    let start = i;
                    i += 1;
                    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_')
                    {
                        i += 1;
                    }
                    consider_word(&line_str[start..i], line_idx, start, i, dist);
                } else {
                    i += 1;
                }
            }
            continue;
        }

        cur.clear();
        let mut tok_start: usize = 0;
        for (col, ch) in slice.chars().enumerate() {
            if is_word_char(ch) {
                if cur.is_empty() {
                    tok_start = col;
                }
                cur.push(ch);
            } else if !cur.is_empty() {
                consider_word(&cur, line_idx, tok_start, col, dist);
                cur.clear();
            }
        }
        if !cur.is_empty() {
            let line_len = slice.len_chars();
            consider_word(&cur, line_idx, tok_start, line_len, dist);
            cur.clear();
        }
    }

    let replace_len = word_prefix.chars().count();
    let mut out = Vec::with_capacity(words.len());
    for (word, (dist, ms)) in words {
        // Proximity bonus: closer words rank higher (up to +100)
        let prox_bonus = 100_i64.saturating_sub(dist.min(100) as i64);
        out.push(CompletionItem {
            insert_text: word.clone(),
            label: word,
            detail: String::new(),
            kind: CompletionKind::Buffer,
            source: "buffer",
            replace_len,
            replace_after: 0,
            additional_text_edits: Vec::new(),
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
        let lsp = vec![LspCompletionItem {
            label: "alpha_lsp".to_string(),
            detail: "fn()".to_string(),
            kind: Some(LspCompletionKind::Function),
            insert_text: None,
            filter_text: None,
            text_edit: None,
            additional_text_edits: Vec::new(),
        }];
        let ctx = CompletionContext {
            rope: &rope,
            buffer_kind: &kind,
            workspace_root: root,
            cursor_line: 1,
            cursor_col: 4,
            has_lsp: true,
            manual: false,
            lsp_items: &lsp,
            spell_items: &[],
        };
        let items = collect_completions(&cfg, &ctx);
        assert!(items.len() >= 2);
        assert_eq!(items[0].label, "alpha_lsp");
        assert_eq!(items[0].source, "lsp");
        assert_eq!(items[0].kind, CompletionKind::Function);
        assert_eq!(items[0].replace_len, 4);
        assert_eq!(items[1].label, "alpha_buf");
        assert_eq!(items[1].source, "buffer");
        assert_eq!(items[1].kind, CompletionKind::Buffer);

        // 2. Path context (`./src/m`): real filesystem path completions rank above LSP & buffer!
        let rope_path = Rope::from_str("let p = \"./src/m");
        let lsp_noise = vec![LspCompletionItem {
            label: "main_fn".to_string(),
            detail: "fn".to_string(),
            kind: Some(LspCompletionKind::Function),
            insert_text: None,
            filter_text: None,
            text_edit: None,
            additional_text_edits: Vec::new(),
        }];
        let ctx_path = CompletionContext {
            rope: &rope_path,
            buffer_kind: &kind,
            workspace_root: root,
            cursor_line: 0,
            cursor_col: 16,
            has_lsp: true,
            manual: false,
            lsp_items: &lsp_noise,
            spell_items: &[],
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
            spell_items: &[],
        };
        let items = collect_completions(&cfg, &ctx);
        assert_eq!(items[0].label, "distant_near");
        assert_eq!(items[1].label, "distant_target");
    }

    #[test]
    fn cmp_spell_source_respects_top_n_max_item_count_and_kind() {
        let dir = tempdir().unwrap();
        let rope = Rope::from_str("speling");
        let kind = BufferKind::Scratch("notes.md".into());
        let mut cfg = CmpConfig::default();
        // Default spell source has `max_item_count: Some(5)`.
        let spell: Vec<LspCompletionItem> = [
            "spelling", "spieling", "spiling", "seeling", "selling", "shelling", "smelling",
        ]
        .into_iter()
        .map(|w| LspCompletionItem {
            label: w.to_string(),
            detail: "spell".to_string(),
            kind: Some(LspCompletionKind::Text),
            insert_text: None,
            filter_text: None,
            text_edit: None,
            additional_text_edits: Vec::new(),
        })
        .collect();

        let ctx = CompletionContext {
            rope: &rope,
            buffer_kind: &kind,
            workspace_root: dir.path(),
            cursor_line: 0,
            cursor_col: 7,
            has_lsp: false,
            manual: false,
            lsp_items: &[],
            spell_items: &spell,
        };
        let items = collect_completions(&cfg, &ctx);
        assert_eq!(items.len(), 5, "default spell source should cap at top 5");
        assert!(
            items
                .iter()
                .all(|i| i.source == "spell" && i.kind == CompletionKind::Spell)
        );
        assert_eq!(items[0].label, "spelling");

        // Configurable top N override:
        if let Some(s) = cfg.sources.iter_mut().find(|s| s.name == "spell") {
            s.max_item_count = Some(3);
        }
        let items_3 = collect_completions(&cfg, &ctx);
        assert_eq!(items_3.len(), 3);
    }

    #[test]
    fn cmp_path_completions_dirs_only_symlinks_config_and_special_prefixes() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("alpha")).unwrap();
        std::fs::create_dir_all(root.join("alpha_beta")).unwrap();
        std::fs::create_dir_all(root.join("nested/sub")).unwrap();
        std::fs::create_dir_all(root.join(".hidden_dir")).unwrap();
        std::fs::write(root.join("alpha.txt"), "").unwrap();
        std::fs::write(root.join("README.md"), "").unwrap();

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("nested"), root.join("link_dir")).unwrap();
            std::os::unix::fs::symlink(root.join("README.md"), root.join("link_file")).unwrap();
        }

        let mut cfg = CmpConfig::default();
        let opts = PathCompletionOptions {
            dirs_only: true,
            include_dir_prefix: true,
        };

        // Empty prefix lists non-hidden dirs (including symlinks to dirs), excluding files
        let all_dirs = collect_path_completions(&cfg, root, "", opts);
        let labels: Vec<&str> = all_dirs.iter().map(|i| i.label.as_str()).collect();
        assert!(labels.contains(&"alpha/"));
        assert!(labels.contains(&"alpha_beta/"));
        assert!(labels.contains(&"nested/"));
        #[cfg(unix)]
        {
            assert!(labels.contains(&"link_dir/"));
            assert!(!labels.contains(&"link_file"));
        }
        assert!(!labels.contains(&"alpha.txt"));
        assert!(!labels.contains(&"README.md"));
        assert!(!labels.contains(&".hidden_dir/"));
        assert!(
            all_dirs
                .iter()
                .all(|i| i.source == "path" && i.kind == CompletionKind::PathDir)
        );

        // Exact directory match ranks ahead of longer prefix
        let alpha = collect_path_completions(&cfg, root, "alpha", opts);
        assert_eq!(alpha[0].label, "alpha/");
        assert!(alpha.iter().any(|i| i.label == "alpha_beta/"));

        // Fuzzy subsequence match (`ab` -> `alpha_beta/`)
        let fuzzy = collect_path_completions(&cfg, root, "ab", opts);
        assert!(fuzzy.iter().any(|i| i.label == "alpha_beta/"));

        // Hidden directories shown when prefix starts with `.`
        let hidden = collect_path_completions(&cfg, root, ".", opts);
        assert!(hidden.iter().any(|i| i.label == ".hidden_dir/"));

        // Nested directory prefix preserves dir_part
        let nested = collect_path_completions(&cfg, root, "nested/", opts);
        assert_eq!(nested.len(), 1);
        assert_eq!(nested[0].label, "nested/sub/");

        // Special navigational prefixes `..` and `~`
        let parent = collect_path_completions(&cfg, root, "..", opts);
        assert_eq!(parent[0].label, "../");
        if home_dir().is_some() {
            let tilde = collect_path_completions(&cfg, root, "~", opts);
            assert_eq!(tilde[0].label, "~/");
        }

        // Honors `path` source `max_item_count`
        if let Some(s) = cfg.sources.iter_mut().find(|s| s.name == "path") {
            s.max_item_count = Some(2);
        }
        let capped = collect_path_completions(&cfg, root, "", opts);
        assert_eq!(capped.len(), 2);

        // Disabling `path` source disables completions
        if let Some(s) = cfg.sources.iter_mut().find(|s| s.name == "path") {
            s.enabled = false;
        }
        assert!(collect_path_completions(&cfg, root, "", opts).is_empty());

        // Re-enabling `path` but disabling `cmp` globally disables completions
        if let Some(s) = cfg.sources.iter_mut().find(|s| s.name == "path") {
            s.enabled = true;
        }
        cfg.enabled = false;
        assert!(collect_path_completions(&cfg, root, "", opts).is_empty());
    }

    #[test]
    fn cmp_command_window_cd_triggers_path_dirs_only() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join("alpha")).unwrap();
        std::fs::write(root.join("alpha.txt"), "").unwrap();

        let rope = Rope::from_str("cd al");
        let kind = BufferKind::CommandWindow;
        let cfg = CmpConfig::default();
        let ctx = CompletionContext {
            rope: &rope,
            buffer_kind: &kind,
            workspace_root: root,
            cursor_line: 0,
            cursor_col: 5,
            has_lsp: false,
            manual: false,
            lsp_items: &[],
            spell_items: &[],
        };
        let items = collect_completions(&cfg, &ctx);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].label, "alpha/");
        assert_eq!(items[0].source, "path");
        assert_eq!(items[0].kind, CompletionKind::PathDir);
        assert_eq!(items[0].replace_len, 2);
    }

    #[test]
    fn cmp_lsp_text_edit_handles_ts_optional_chaining_utf16_and_mixed_preview() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("app.ts");
        let kind = BufferKind::File(file);
        let cfg = CmpConfig::default();

        // 1. After `user.` (cursor col 5): textEdit replaces `.` (4..5) with `?.name`
        let rope = Rope::from_str("user.");
        let lsp = vec![LspCompletionItem {
            label: "name?".into(),
            detail: "(property) name?: string".into(),
            kind: Some(LspCompletionKind::Field),
            insert_text: Some("?.name".into()),
            filter_text: Some(".name".into()),
            text_edit: Some(LspTextEdit {
                start_line: 0,
                start_col: 4,
                end_line: 0,
                end_col: 5,
                new_text: "?.name".into(),
            }),
            additional_text_edits: Vec::new(),
        }];
        let ctx = CompletionContext {
            rope: &rope,
            buffer_kind: &kind,
            workspace_root: dir.path(),
            cursor_line: 0,
            cursor_col: 5,
            has_lsp: true,
            manual: false,
            lsp_items: &lsp,
            spell_items: &[],
        };
        let items = collect_completions(&cfg, &ctx);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].insert_text, "?.name");
        assert_eq!(items[0].replace_len, 1);
        assert_eq!(items[0].replace_after, 0);

        // 2. After `user.na` (cursor col 7) with a buffer word `namespace`:
        // LSP item replaces `.na` (len 3), buffer item replaces `na` (len 2).
        // `address?` with `filterText: ".address"` is filtered out.
        let rope_na = Rope::from_str("const namespace = 1;\nuser.na");
        let lsp_na = vec![
            LspCompletionItem {
                label: "name?".into(),
                detail: String::new(),
                kind: Some(LspCompletionKind::Field),
                insert_text: Some("?.name".into()),
                filter_text: Some(".name".into()),
                text_edit: Some(LspTextEdit {
                    start_line: 1,
                    start_col: 4,
                    end_line: 1,
                    end_col: 5, // server end < cursor_col still replaces up to cursor
                    new_text: "?.name".into(),
                }),
                additional_text_edits: Vec::new(),
            },
            LspCompletionItem {
                label: "address?".into(),
                detail: String::new(),
                kind: Some(LspCompletionKind::Field),
                insert_text: Some("?.address".into()),
                filter_text: Some(".address".into()),
                text_edit: Some(LspTextEdit {
                    start_line: 1,
                    start_col: 4,
                    end_line: 1,
                    end_col: 5,
                    new_text: "?.address".into(),
                }),
                additional_text_edits: Vec::new(),
            },
        ];
        let ctx_na = CompletionContext {
            rope: &rope_na,
            buffer_kind: &kind,
            workspace_root: dir.path(),
            cursor_line: 1,
            cursor_col: 7,
            has_lsp: true,
            manual: false,
            lsp_items: &lsp_na,
            spell_items: &[],
        };
        let items_na = collect_completions(&cfg, &ctx_na);
        assert_eq!(items_na.len(), 2);
        assert_eq!(items_na[0].label, "name?");
        assert_eq!(items_na[0].replace_len, 3);
        assert_eq!(items_na[1].label, "namespace");
        assert_eq!(items_na[1].replace_len, 2);

        let cmp_state = CmpState::new(items_na, "na".into(), &rope_na, 1, 7);
        assert_eq!(cmp_state.original_before, ".na");
        assert_eq!(
            cmp_state.preview_replacement(0),
            Some(("?.name".into(), String::new()))
        );
        assert_eq!(
            cmp_state.preview_replacement(1),
            Some((".namespace".into(), String::new()))
        );

        // 3. UTF-16 surrogate pair (`😀` = 1 char, 2 UTF-16 code units):
        // `const s = '😀'; u.` -> `.` is at char col 16, UTF-16 col 17; cursor is at char col 17.
        let rope_u16 = Rope::from_str("const s = '😀'; u.");
        let lsp_u16 = vec![LspCompletionItem {
            label: "opt?".into(),
            detail: String::new(),
            kind: Some(LspCompletionKind::Field),
            insert_text: Some("?.opt".into()),
            filter_text: Some(".opt".into()),
            text_edit: Some(LspTextEdit {
                start_line: 0,
                start_col: 17,
                end_line: 0,
                end_col: 18,
                new_text: "?.opt".into(),
            }),
            additional_text_edits: Vec::new(),
        }];
        let ctx_u16 = CompletionContext {
            rope: &rope_u16,
            buffer_kind: &kind,
            workspace_root: dir.path(),
            cursor_line: 0,
            cursor_col: 17,
            has_lsp: true,
            manual: false,
            lsp_items: &lsp_u16,
            spell_items: &[],
        };
        let items_u16 = collect_completions(&cfg, &ctx_u16);
        assert_eq!(items_u16.len(), 1);
        assert_eq!(items_u16[0].replace_len, 1);
        assert_eq!(items_u16[0].insert_text, "?.opt");
    }
}
