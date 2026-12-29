use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::SystemTime;

use ropey::Rope;
use vee_core::{BufferId, Change, LINKED_HEADER_SENTINEL, Transaction, parse_linked_header_line};
use vee_ui::{LinkedHeaderRow, LinkedViewportData};

/// Identifies the backing target of a section inside a `BufferKind::Linked` multibuffer.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum LinkedTarget {
    File(PathBuf),
    Buffer(BufferId),
}

/// Metadata for one file/buffer section inside a linked multibuffer.
#[derive(Debug, Clone)]
pub struct LinkedSection {
    /// Stable 1-based section ID embedded in its protected header sentinel line (`\u{1e}<id>`).
    pub id: usize,
    /// Backing on-disk path (if file-backed).
    pub path: Option<PathBuf>,
    /// Open `BufferId` when currently loaded in `Editor.buffers`.
    pub buffer_id: Option<BufferId>,
    /// Relative or short display path shown in the Zed-style header banner.
    pub display_path: String,
    /// Detected Tree-sitter language identifier (e.g. `"rust"`, `"toml"`).
    pub language: Option<String>,
    /// Whether the backing file uses CRLF (`\r\n`) line endings.
    pub crlf: bool,
    /// Whether the backing file ends with a trailing newline (`\n` / `\r\n`).
    pub trailing_newline: bool,
    /// Whether edits to this section are forbidden.
    pub readonly: bool,
    /// Whether this section currently has unsaved modifications relative to disk/saved state.
    pub dirty: bool,
    /// Normalized `\n` section body (without trailing newline) at last save/load.
    pub saved_text: String,
    /// Last observed file mtime on disk (used for conflict detection on disk-only sections).
    pub disk_mtime: Option<SystemTime>,
    /// 0-based line index of this section's `\u{1e}<id>` header line in the linked buffer rope.
    pub header_line: usize,
    /// Number of content lines in this section (always `>= 1`, excluding the header line).
    pub line_count: usize,
}

impl LinkedSection {
    /// First 0-based content line of this section (immediately after `header_line`).
    #[inline]
    pub fn content_start_line(&self) -> usize {
        self.header_line + 1
    }

    /// Last 0-based content line of this section (inclusive).
    #[inline]
    pub fn end_line(&self) -> usize {
        self.header_line + self.line_count
    }
}

/// Complete state of a single `BufferKind::Linked` multibuffer.
#[derive(Debug, Clone, Default)]
pub struct LinkedBufferState {
    pub sections: Vec<LinkedSection>,
}

impl LinkedBufferState {
    /// Finds the section index containing 0-based `line_idx` (including its header line).
    pub fn section_index_at_line(&self, line_idx: usize) -> Option<usize> {
        let pos = self.sections.partition_point(|s| s.header_line <= line_idx);
        pos.checked_sub(1)
    }

    /// Finds the section containing 0-based `line_idx`.
    pub fn section_at_line(&self, line_idx: usize) -> Option<&LinkedSection> {
        self.section_index_at_line(line_idx)
            .and_then(|i| self.sections.get(i))
    }

    /// Returns `true` if `line_idx` is a protected section header line.
    pub fn is_header_line(&self, line_idx: usize) -> bool {
        self.section_at_line(line_idx)
            .is_some_and(|s| s.header_line == line_idx)
    }

    /// Builds `LinkedViewportData` consumed by `vee-ui` to render Zed-style file banners
    /// and per-file local line numbers.
    pub fn viewport_data(&self) -> LinkedViewportData {
        let mut headers = HashMap::with_capacity(self.sections.len());
        let mut section_starts = Vec::with_capacity(self.sections.len());
        for s in &self.sections {
            section_starts.push((s.header_line, s.id));
            headers.insert(
                s.id,
                LinkedHeaderRow {
                    id: s.id,
                    display_path: s.display_path.clone(),
                    line_count: s.line_count,
                    dirty: s.dirty,
                    readonly: s.readonly,
                },
            );
        }
        LinkedViewportData {
            headers,
            section_starts,
        }
    }
}

/// Splits raw file text into `(normalized_body_without_final_nl, trailing_newline, crlf)`.
/// Guaranteed to round-trip byte-for-byte via [`reconstruct_file_text`].
pub fn split_file_text(raw: &str) -> (String, bool, bool) {
    let crlf = raw.contains("\r\n");
    let normalized = if crlf {
        raw.replace("\r\n", "\n")
    } else {
        raw.to_string()
    };
    let trailing_newline = normalized.ends_with('\n');
    let body = if trailing_newline {
        normalized[..normalized.len() - 1].to_string()
    } else {
        normalized
    };
    (body, trailing_newline, crlf)
}

/// Reconstructs on-disk file content from a linked section body, restoring trailing newline and CRLF.
pub fn reconstruct_file_text(body: &str, trailing_newline: bool, crlf: bool) -> String {
    let mut out = if trailing_newline {
        let mut s = String::with_capacity(body.len() + 1);
        s.push_str(body);
        s.push('\n');
        s
    } else {
        body.to_string()
    };
    if crlf {
        out = out.replace('\n', "\r\n");
    }
    out
}

/// Builds the combined virtual rope string for `sections` + `bodies` and populates each
/// section's `header_line` and `line_count`.
pub fn build_linked_document(sections: &mut [LinkedSection], bodies: &[String]) -> String {
    debug_assert_eq!(sections.len(), bodies.len());
    let mut out = String::new();
    let mut cur_line = 0usize;
    for (idx, (sec, body)) in sections.iter_mut().zip(bodies.iter()).enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        sec.header_line = cur_line;
        out.push(LINKED_HEADER_SENTINEL);
        out.push_str(&sec.id.to_string());
        out.push('\n');
        let sanitized_body = if body.contains(LINKED_HEADER_SENTINEL) {
            body.replace(LINKED_HEADER_SENTINEL, "")
        } else {
            body.clone()
        };
        let content_lines = sanitized_body.bytes().filter(|&b| b == b'\n').count() + 1;
        out.push_str(&sanitized_body);
        sec.line_count = content_lines;
        cur_line += 1 + content_lines;
    }
    out
}

/// Recomputes `header_line` and `line_count` for all `sections` directly from `rope`.
pub fn recompute_section_layout(rope: &Rope, sections: &mut [LinkedSection]) {
    if sections.is_empty() {
        return;
    }
    let total_lines = rope.len_lines();
    let mut id_to_idx: HashMap<usize, usize> = HashMap::with_capacity(sections.len());
    for (i, s) in sections.iter().enumerate() {
        id_to_idx.insert(s.id, i);
    }

    let mut found: Vec<(usize, usize)> = Vec::with_capacity(sections.len());
    for line_idx in 0..total_lines {
        let slice = rope.line(line_idx);
        if slice.len_chars() >= 2 && slice.char(0) == LINKED_HEADER_SENTINEL {
            let text = slice.to_string();
            if let Some(id) = parse_linked_header_line(&text)
                && let Some(&sec_idx) = id_to_idx.get(&id)
            {
                found.push((sec_idx, line_idx));
            }
        }
    }

    for (pos, &(sec_idx, header_line)) in found.iter().enumerate() {
        let next_header = found.get(pos + 1).map(|&(_, nl)| nl).unwrap_or(total_lines);
        let content_lines = next_header.saturating_sub(header_line + 1).max(1);
        sections[sec_idx].header_line = header_line;
        sections[sec_idx].line_count = content_lines;
    }
}

/// Returns the character range `[start, end)` of `sec`'s body inside `rope`
/// (from right after its header line's `\n` up to right before the next section's `\n` or EOF).
pub fn section_body_char_range(rope: &Rope, sec: &LinkedSection, is_last: bool) -> (usize, usize) {
    let start_line = sec.header_line + 1;
    let start = if start_line < rope.len_lines() {
        rope.line_to_char(start_line)
    } else {
        rope.len_chars()
    };
    let end = if is_last {
        rope.len_chars()
    } else {
        let next_header_line = sec.header_line + 1 + sec.line_count;
        if next_header_line < rope.len_lines() {
            rope.line_to_char(next_header_line).saturating_sub(1)
        } else {
            rope.len_chars()
        }
    };
    (start, end.max(start))
}

/// Extracts the normalized `\n` body of `sec` (without the separating trailing newline) from `rope`.
pub fn extract_section_body(rope: &Rope, sec: &LinkedSection, is_last: bool) -> String {
    let (start, end) = section_body_char_range(rope, sec, is_last);
    rope.slice(start..end).to_string()
}

/// Strips protected linked-buffer header sentinel lines from yanked/deleted register text.
pub fn strip_linked_header_lines(text: &str) -> String {
    if !text.contains(LINKED_HEADER_SENTINEL) {
        return text.to_string();
    }
    let trailing_nl = text.ends_with('\n');
    let kept: Vec<&str> = text
        .lines()
        .filter(|line| parse_linked_header_line(line).is_none())
        .collect();
    let mut out = kept.join("\n");
    if trailing_nl && !out.is_empty() {
        out.push('\n');
    }
    out
}

/// Sanitizes a `Transaction` targeting a `BufferKind::Linked` buffer so that:
/// - No header sentinel line (`\u{1e}<id>\n`) or preceding section-boundary `\n` can ever be
///   edited, deleted, merged, or forged.
/// - Read-only sections cannot be modified.
/// - Deleting the last line of a multi-line section cleanly removes the preceding `\n` instead
///   of leaving a stray empty line.
///
/// Returns `(sanitized_transaction, had_blocked_or_clamped_edits)`.
pub fn sanitize_linked_transaction(
    rope: &Rope,
    sections: &[LinkedSection],
    tx: Transaction,
) -> (Transaction, bool) {
    if sections.is_empty() || tx.is_empty() {
        return (tx, false);
    }

    let len_chars = rope.len_chars();
    let total_lines = rope.len_lines();

    // Protected header guards:
    // - Section 0: [0 .. h_end_0] (`\u{1e}1\n`)
    // - Section i > 0: [h_start_i - 1 .. h_end_i] (`\n\u{1e}<id>\n`)
    let mut header_guards: Vec<(usize, usize)> = Vec::with_capacity(sections.len());
    let mut readonly_ranges: Vec<(usize, usize)> = Vec::new();
    for (i, sec) in sections.iter().enumerate() {
        if sec.header_line >= total_lines {
            continue;
        }
        let h_start = rope.line_to_char(sec.header_line);
        let h_end = (h_start + rope.line(sec.header_line).len_chars()).min(len_chars);
        let p_start = if i == 0 { 0 } else { h_start.saturating_sub(1) };
        header_guards.push((p_start, h_end));

        if sec.readonly {
            let is_last = i + 1 == sections.len();
            let (bs, be) = section_body_char_range(rope, sec, is_last);
            readonly_ranges.push((bs, be));
        }
    }

    let mut out_changes: Vec<Change> = Vec::new();
    let mut blocked = false;
    let mut last_emitted_to = 0usize;

    for change in tx.changes() {
        let mut from = change.from.min(len_chars);
        let mut to = change.to.min(len_chars).max(from);
        let mut insert = if change.insert.contains(LINKED_HEADER_SENTINEL) {
            blocked = true;
            change.insert.replace(LINKED_HEADER_SENTINEL, "")
        } else {
            change.insert.clone()
        };

        // Normalize whole-line replacements right before a section-boundary `\n` (e.g. from
        // line-based diffs like `:%s/.../.../g`): replacing `[from..ps+1]` with `"...\n"` is
        // semantically identical to replacing `[from..ps]` with `"..."` without touching `ps`.
        if from < to
            && insert.ends_with('\n')
            && to > 0
            && rope.char(to - 1) == '\n'
            && header_guards.iter().any(|&(ps, _)| ps > 0 && ps == to - 1)
        {
            to -= 1;
            insert.pop();
        }
        // Similarly, if a change starts on a section's trailing `\n` (`from == ps`) and also
        // begins with `\n`, advance past the preserved boundary `\n`.
        if from < to
            && insert.starts_with('\n')
            && rope.char(from) == '\n'
            && header_guards.iter().any(|&(ps, _)| ps > 0 && ps == from)
        {
            from += 1;
            insert.remove(0);
        }

        // Pure insertion
        if from == to {
            if insert.is_empty() {
                continue;
            }
            let in_header = header_guards.iter().any(|&(ps, pe)| {
                if ps == 0 {
                    from < pe
                } else {
                    from > ps && from < pe
                }
            });
            let in_readonly = readonly_ranges
                .iter()
                .any(|&(rs, re)| from >= rs && from <= re);
            if in_header || in_readonly {
                blocked = true;
                continue;
            }
            out_changes.push(Change::new(from, to, insert));
            last_emitted_to = to;
            continue;
        }

        // Deletion / replacement: split `[from..to)` around every header guard & readonly section.
        let mut cur = from;
        let mut pending_insert = Some(insert);
        let mut emitted_any = false;

        // Build unified sorted blocking spans for range clipping (header guards + readonly bodies).
        // Each item: `(start, end, is_header_guard, prev_guard_end)`
        let mut spans: Vec<(usize, usize, bool, usize)> =
            Vec::with_capacity(header_guards.len() + readonly_ranges.len());
        let mut prev_end = 0usize;
        for &(ps, pe) in &header_guards {
            spans.push((ps, pe, true, prev_end));
            prev_end = pe;
        }
        for &(rs, re) in &readonly_ranges {
            if rs < re {
                spans.push((rs, re, false, 0));
            }
        }
        spans.sort_by_key(|&(s, e, _, _)| (s, e));

        for (ps, pe, is_header, prev_guard_end) in spans {
            if pe <= cur {
                continue;
            }
            if ps >= to {
                break;
            }
            blocked = true;
            if cur < ps {
                let ins = pending_insert.take().unwrap_or_default();
                // Clean last-line `dd` adjustment: if deleting an entire line `[cur..ps+1]` right
                // before a section boundary `\n` in a multi-line section, delete `[cur-1..ps]`
                // (the preceding newline + line text) so no stray empty line remains.
                let clean_last_line = is_header
                    && ins.is_empty()
                    && ps > 0
                    && to > ps
                    && cur > prev_guard_end
                    && cur > last_emitted_to
                    && rope.char(ps) == '\n'
                    && rope.char(cur - 1) == '\n';
                let (c_from, c_to) = if clean_last_line {
                    (cur - 1, ps)
                } else {
                    (cur, ps)
                };
                if c_from < c_to || !ins.is_empty() {
                    out_changes.push(Change::new(c_from, c_to, ins));
                    last_emitted_to = c_to;
                    emitted_any = true;
                }
            }
            cur = cur.max(pe);
        }

        if cur < to {
            let ins = pending_insert.take().unwrap_or_default();
            out_changes.push(Change::new(cur, to, ins));
            last_emitted_to = to;
        } else if !emitted_any {
            blocked = true;
        }
    }

    let sanitized = if out_changes.is_empty() {
        Transaction::empty()
    } else {
        Transaction::from_changes(out_changes)
    };
    (sanitized, blocked)
}

/// Returns `true` if `bytes` appears to contain binary (non-UTF-8 text) content.
fn is_binary_content(bytes: &[u8]) -> bool {
    let check_len = bytes.len().min(8192);
    bytes[..check_len].contains(&0)
}

mod editor_impl {
    use super::*;
    use crate::editor::*;

    impl Editor {
        /// Returns the active language at `line` in `buf_id` (section-aware for `BufferKind::Linked`).
        pub(crate) fn language_at_line(&self, buf_id: BufferId, line: usize) -> Option<&str> {
            let buf = self.buffers.get(&buf_id)?;
            if matches!(buf.kind, BufferKind::Linked) {
                return self
                    .linked_views
                    .get(&buf_id)
                    .and_then(|st| st.section_at_line(line))
                    .and_then(|sec| sec.language.as_deref());
            }
            buf.language.as_deref()
        }

        /// Returns `true` if `line` in `buf_id` is a protected linked-buffer section header line.
        pub(crate) fn is_linked_header_line(&self, buf_id: BufferId, line: usize) -> bool {
            self.linked_views
                .get(&buf_id)
                .is_some_and(|st| st.is_header_line(line))
        }

        /// Builds a `(LinkedSection, body)` for a file path (preferring an already-open buffer).
        pub(crate) fn build_linked_section_for_path(
            &self,
            id: usize,
            abs: &Path,
        ) -> std::result::Result<(LinkedSection, String), String> {
            if is_image_path(abs) || abs.is_dir() {
                return Err(format!("cannot link image or directory {}", abs.display()));
            }
            let open_bid = self
                .buffers
                .iter()
                .find_map(|(&bid, b)| (b.kind.file_path() == Some(abs)).then_some(bid));

            if let Some(bid) = open_bid {
                let b = &self.buffers[&bid];
                let raw = b.text();
                let (body, trailing_newline, crlf) = split_file_text(&raw);
                let saved_text = if b.dirty {
                    std::fs::read_to_string(abs)
                        .map(|disk| split_file_text(&disk).0)
                        .unwrap_or_default()
                } else {
                    body.clone()
                };
                let disk_mtime = self
                    .buffer_mtimes
                    .get(&bid)
                    .copied()
                    .or_else(|| std::fs::metadata(abs).and_then(|m| m.modified()).ok());
                let lang = b
                    .language
                    .clone()
                    .or_else(|| vee_core::detect_language_from_path(abs).map(String::from));
                Ok((
                    LinkedSection {
                        id,
                        path: Some(abs.to_path_buf()),
                        buffer_id: Some(bid),
                        display_path: shorten_display_path(abs, &self.workspace_root),
                        language: lang,
                        crlf,
                        trailing_newline,
                        readonly: b.readonly,
                        dirty: b.dirty,
                        saved_text,
                        disk_mtime,
                        header_line: 0,
                        line_count: 1,
                    },
                    body,
                ))
            } else {
                if !abs.is_file() {
                    return Err(format!("file not found: {}", abs.display()));
                }
                let bytes = std::fs::read(abs)
                    .map_err(|e| format!("failed to read {}: {e}", abs.display()))?;
                if is_binary_content(&bytes) {
                    return Err(format!("cannot link binary file {}", abs.display()));
                }
                let raw = String::from_utf8(bytes)
                    .map_err(|_| format!("cannot link non-UTF-8 file {}", abs.display()))?;
                let (body, trailing_newline, crlf) = split_file_text(&raw);
                let disk_mtime = std::fs::metadata(abs).and_then(|m| m.modified()).ok();
                let lang = vee_core::detect_language_from_path(abs).map(String::from);
                Ok((
                    LinkedSection {
                        id,
                        path: Some(abs.to_path_buf()),
                        buffer_id: None,
                        display_path: shorten_display_path(abs, &self.workspace_root),
                        language: lang,
                        crlf,
                        trailing_newline,
                        readonly: false,
                        dirty: false,
                        saved_text: body.clone(),
                        disk_mtime,
                        header_line: 0,
                        line_count: 1,
                    },
                    body,
                ))
            }
        }

        /// Builds a `(LinkedSection, body)` for an open non-file scratch buffer.
        pub(crate) fn build_linked_section_for_buffer(
            &self,
            id: usize,
            bid: BufferId,
        ) -> std::result::Result<(LinkedSection, String), String> {
            let b = self
                .buffers
                .get(&bid)
                .ok_or_else(|| "buffer no longer exists".to_string())?;
            if b.kind.is_special() {
                return Err(format!(
                    "cannot link special buffer {}",
                    b.kind.display_name()
                ));
            }
            if let Some(p) = b.kind.file_path() {
                return self.build_linked_section_for_path(id, p);
            }
            let raw = b.text();
            let (body, trailing_newline, crlf) = split_file_text(&raw);
            Ok((
                LinkedSection {
                    id,
                    path: None,
                    buffer_id: Some(bid),
                    display_path: b.kind.display_name(),
                    language: b.language.clone(),
                    crlf,
                    trailing_newline,
                    readonly: b.readonly,
                    dirty: b.dirty,
                    saved_text: body.clone(),
                    disk_mtime: None,
                    header_line: 0,
                    line_count: 1,
                },
                body,
            ))
        }

        /// Opens the existing linked buffer if already populated, otherwise builds one from quickfix (`:linked`).
        pub fn open_or_focus_linked(&mut self) -> Option<BufferId> {
            if let Some(lid) = self.linked_buffer
                && self.buffers.contains_key(&lid)
                && self
                    .linked_views
                    .get(&lid)
                    .is_some_and(|st| !st.sections.is_empty())
            {
                if matches!(self.active().kind, BufferKind::Quickfix)
                    && let Some(target_win) = self.windows.find_window(|w| {
                        self.buffers
                            .get(&w.buffer)
                            .is_some_and(|b| !matches!(b.kind, BufferKind::Quickfix))
                    })
                {
                    self.windows.active = target_win;
                    self.sync_active_buffer_from_window();
                }
                self.switch_buffer(lid);
                return Some(lid);
            }
            self.open_quickfix_as_linked()
        }

        /// Dynamically adds a file or buffer to the linked buffer (`:linked add [path]` / `<leader>La`).
        /// Preserves existing unsaved edits and folds if a linked buffer is already active.
        pub fn linked_add(&mut self, arg: Option<&str>) -> Option<BufferId> {
            let trimmed_arg = arg.map(str::trim).filter(|s| !s.is_empty());
            let target: LinkedTarget = if let Some(raw) = trimmed_arg {
                LinkedTarget::File(self.resolve_user_path(Path::new(raw)))
            } else {
                let active_id = self.active_buffer;
                match self.active().kind.clone() {
                    BufferKind::File(p) => LinkedTarget::File(normalize_lexical_path(&p)),
                    BufferKind::Scratch(_) => LinkedTarget::Buffer(active_id),
                    BufferKind::Oil(_) => {
                        if self.archive_views.contains_key(&active_id) {
                            self.status_message =
                                "Linked: cannot add archive entries directly".into();
                            return None;
                        }
                        let (line_idx, _) = self
                            .active()
                            .cursor_line_col(self.active().cursors.primary().head);
                        let buf_text = self.active().text();
                        let Some((path, _)) = self
                            .oil_views
                            .get(&active_id)
                            .and_then(|v| v.path_at_line(&buf_text, line_idx))
                        else {
                            self.status_message = "Linked: no file under cursor in oil".into();
                            return None;
                        };
                        LinkedTarget::File(normalize_lexical_path(&path))
                    }
                    BufferKind::Quickfix => {
                        let Some(idx) = self.quickfix_cursor_index() else {
                            self.status_message = "Linked: no quickfix entry under cursor".into();
                            return None;
                        };
                        let entry = self.quickfix.entries[idx].clone();
                        if let Some(p) = entry.path {
                            let abs = if p.is_absolute() {
                                normalize_lexical_path(&p)
                            } else {
                                self.resolve_user_path(&p)
                            };
                            LinkedTarget::File(abs)
                        } else if let Some(bid) = entry.buffer_id {
                            LinkedTarget::Buffer(bid)
                        } else {
                            self.status_message = "Linked: quickfix entry has no target".into();
                            return None;
                        }
                    }
                    BufferKind::Linked => {
                        self.status_message =
                            "Linked: switch to a file or use :linked add <path>".into();
                        return self.linked_buffer;
                    }
                    other => {
                        self.status_message =
                            format!("Linked: cannot add {}", other.display_name());
                        return None;
                    }
                }
            };

            let existing_lid = self
                .linked_buffer
                .filter(|id| self.buffers.contains_key(id) && self.linked_views.contains_key(id));

            // Deduplicate if already present in the existing linked buffer.
            if let Some(lid) = existing_lid
                && let Some(dup_name) = self.linked_views[&lid].sections.iter().find_map(|s| {
                    let matches = match &target {
                        LinkedTarget::File(p) => s.path.as_ref() == Some(p),
                        LinkedTarget::Buffer(bid) => s.buffer_id == Some(*bid),
                    };
                    matches.then(|| s.display_path.clone())
                })
            {
                self.status_message = format!("Linked: {dup_name} is already in linked buffer");
                return Some(lid);
            }

            let next_id = existing_lid
                .and_then(|lid| self.linked_views[&lid].sections.iter().map(|s| s.id).max())
                .unwrap_or(0)
                + 1;

            let built = match &target {
                LinkedTarget::File(p) => self.build_linked_section_for_path(next_id, p),
                LinkedTarget::Buffer(bid) => self.build_linked_section_for_buffer(next_id, *bid),
            };
            let (sec, body) = match built {
                Ok(v) => v,
                Err(msg) => {
                    self.status_message = format!("Linked: {msg}");
                    return None;
                }
            };
            let display_name = sec.display_path.clone();

            let lid = if let Some(lid) = existing_lid {
                let sanitized_body = body.replace(LINKED_HEADER_SENTINEL, "");
                let append_str = format!("\n{LINKED_HEADER_SENTINEL}{}\n{sanitized_body}", sec.id);
                let eof = self.buffers[&lid].rope.len_chars();
                self.syncing_linked = true;
                if let Some(buf) = self.buffers.get_mut(&lid) {
                    buf.apply_transaction(
                        Transaction::from_changes(vec![Change::insert(eof, append_str)]),
                        "linked add",
                        Assoc::Before,
                    );
                }
                self.syncing_linked = false;

                let linked_rope = self.buffers[&lid].rope.clone();
                let mut any_dirty = false;
                if let Some(st) = self.linked_views.get_mut(&lid) {
                    st.sections.push(sec);
                    recompute_section_layout(&linked_rope, &mut st.sections);
                    any_dirty = st.sections.iter().any(|s| s.dirty);
                }
                if let Some(buf) = self.buffers.get_mut(&lid) {
                    buf.dirty = any_dirty;
                }
                self.mirror_backing_decorations_to_linked(lid);
                self.highlight_cache.remove(&lid);
                lid
            } else {
                let mut sections = vec![sec];
                let doc = build_linked_document(&mut sections, &[body]);
                let any_dirty = sections.iter().any(|s| s.dirty);
                let lid = self.create_buffer(BufferKind::Linked, &doc);
                if let Some(b) = self.buffers.get_mut(&lid) {
                    b.dirty = any_dirty;
                }
                self.linked_buffer = Some(lid);
                self.linked_views
                    .insert(lid, LinkedBufferState { sections });
                self.mirror_backing_decorations_to_linked(lid);
                lid
            };

            let total = self.linked_views[&lid].sections.len();
            let noun = if total == 1 { "file" } else { "files" };
            // If user invoked `:linked add <path>` while already inside the linked buffer,
            // jump straight to the newly appended section.
            if self.active_buffer == lid
                && let Some(new_sec) = self.linked_views[&lid].sections.last()
            {
                let start = new_sec.content_start_line();
                self.jump_to_line_col(start, Some(0));
            }
            self.status_message = format!("Linked: added {display_name} ({total} {noun})");
            Some(lid)
        }

        /// Dynamically removes a section from the linked buffer (`:linked remove[!] [path]` / `<leader>Lr`).
        /// Inside `BufferKind::Linked` (with no arg), removes the section containing the cursor;
        /// outside, removes the section matching the current buffer.
        pub fn linked_remove(&mut self, arg: Option<&str>, force: bool) {
            let Some(lid) = self
                .linked_buffer
                .filter(|id| self.buffers.contains_key(id) && self.linked_views.contains_key(id))
            else {
                self.status_message = "Linked: no active linked buffer".into();
                return;
            };

            let trimmed_arg = arg.map(str::trim).filter(|s| !s.is_empty());
            let sec_idx = if let Some(raw) = trimmed_arg {
                let resolved = self.resolve_user_path(Path::new(raw));
                let raw_norm = raw.replace('\\', "/");
                self.linked_views[&lid].sections.iter().position(|s| {
                    s.path.as_ref() == Some(&resolved)
                        || s.display_path == raw_norm
                        || s.display_path.ends_with(&format!("/{raw_norm}"))
                })
            } else if self.active_buffer == lid {
                let (cur_line, _) = self
                    .active()
                    .cursor_line_col(self.active().cursors.primary().head);
                self.linked_views[&lid].section_index_at_line(cur_line)
            } else {
                let active_id = self.active_buffer;
                let active_path = self.active().kind.file_path().map(normalize_lexical_path);
                self.linked_views[&lid].sections.iter().position(|s| {
                    s.buffer_id == Some(active_id)
                        || (active_path.is_some() && s.path == active_path)
                })
            };

            let Some(sec_idx) = sec_idx else {
                self.status_message = "Linked: buffer not found in linked buffer".into();
                return;
            };

            let sec = self.linked_views[&lid].sections[sec_idx].clone();
            if !force && sec.dirty && sec.buffer_id.is_none() {
                self.status_message = format!(
                    "Linked: {} has unsaved changes (save with :w or use :linked remove!)",
                    sec.display_path
                );
                return;
            }

            let display_name = sec.display_path.clone();
            let total_before = self.linked_views[&lid].sections.len();

            if total_before <= 1 {
                self.close_and_purge_buffer(lid);
                self.linked_buffer = None;
                self.status_message =
                    format!("Linked: removed {display_name} (linked buffer closed)");
                return;
            }

            let (del_start, del_end) = {
                let rope = &self.buffers[&lid].rope;
                let sections = &self.linked_views[&lid].sections;
                if sec_idx == 0 {
                    (0, rope.line_to_char(sections[1].header_line))
                } else {
                    let start = rope
                        .line_to_char(sections[sec_idx].header_line)
                        .saturating_sub(1);
                    let end = if sec_idx + 1 < sections.len() {
                        rope.line_to_char(sections[sec_idx + 1].header_line)
                            .saturating_sub(1)
                    } else {
                        rope.len_chars()
                    };
                    (start, end)
                }
            };

            self.syncing_linked = true;
            if let Some(buf) = self.buffers.get_mut(&lid) {
                buf.apply_transaction(
                    Transaction::from_changes(vec![Change::delete(del_start, del_end)]),
                    "linked remove",
                    Assoc::Before,
                );
                buf.cursors.clamp_all(buf.rope.len_chars());
            }
            self.syncing_linked = false;

            let linked_rope = self.buffers[&lid].rope.clone();
            let mut any_dirty = false;
            if let Some(st) = self.linked_views.get_mut(&lid) {
                st.sections.remove(sec_idx);
                recompute_section_layout(&linked_rope, &mut st.sections);
                any_dirty = st.sections.iter().any(|s| s.dirty);
            }
            if let Some(buf) = self.buffers.get_mut(&lid) {
                buf.dirty = any_dirty;
            }
            self.mirror_backing_decorations_to_linked(lid);
            self.highlight_cache.remove(&lid);

            if self.active_buffer == lid {
                let target_sec = sec_idx.min(self.linked_views[&lid].sections.len() - 1);
                let target_line = self.linked_views[&lid].sections[target_sec].content_start_line();
                self.jump_to_line_col(target_line, Some(0));
            }

            let remaining = self.linked_views[&lid].sections.len();
            self.status_message = format!("Linked: removed {display_name} ({remaining} remaining)");
        }

        /// Resets/clears the active linked buffer (`:linked reset[!]` / `<leader>Lx`).
        pub fn linked_reset(&mut self, force: bool) {
            let Some(lid) = self
                .linked_buffer
                .filter(|id| self.buffers.contains_key(id))
            else {
                self.linked_buffer = None;
                self.linked_views.clear();
                self.status_message = "Linked: already empty".into();
                return;
            };

            if !force
                && let Some(st) = self.linked_views.get(&lid)
                && st.sections.iter().any(|s| s.dirty && s.buffer_id.is_none())
            {
                self.status_message =
                    "Linked: unsaved changes in linked buffer (save with :w or use :linked reset!)"
                        .into();
                return;
            }

            self.close_and_purge_buffer(lid);
            self.linked_buffer = None;
            self.linked_views.clear();
            self.status_message = "Linked: reset".into();
        }

        /// Opens all unique editable files/buffers from `self.quickfix` as one unified
        /// Zed-inspired linked multibuffer (`BufferKind::Linked`).
        pub fn open_quickfix_as_linked(&mut self) -> Option<BufferId> {
            if self.quickfix.is_empty() {
                self.status_message = "Linked: quickfix list is empty".into();
                return None;
            }

            let mut seen: HashSet<LinkedTarget> = HashSet::new();
            let mut sections: Vec<LinkedSection> = Vec::new();
            let mut bodies: Vec<String> = Vec::new();
            let mut skipped = 0usize;
            let mut next_id = 0usize;

            let active_qf_entry = self
                .quickfix
                .current
                .and_then(|i| self.quickfix.entries.get(i))
                .cloned();

            let qf_entries = self.quickfix.entries.clone();
            for entry in &qf_entries {
                if !entry.valid {
                    skipped += 1;
                    continue;
                }

                // Resolve canonical target: prefer file path, fall back to open scratch buffer.
                if let Some(raw_path) = &entry.path {
                    let abs = if raw_path.is_absolute() {
                        normalize_lexical_path(raw_path)
                    } else {
                        self.resolve_user_path(raw_path)
                    };
                    let target = LinkedTarget::File(abs.clone());
                    if !seen.insert(target) {
                        continue;
                    }
                    match self.build_linked_section_for_path(next_id + 1, &abs) {
                        Ok((sec, body)) => {
                            next_id += 1;
                            sections.push(sec);
                            bodies.push(body);
                        }
                        Err(_) => skipped += 1,
                    }
                } else if let Some(bid) = entry.buffer_id {
                    let target = LinkedTarget::Buffer(bid);
                    if !seen.insert(target) {
                        continue;
                    }
                    match self.build_linked_section_for_buffer(next_id + 1, bid) {
                        Ok((sec, body)) => {
                            next_id += 1;
                            sections.push(sec);
                            bodies.push(body);
                        }
                        Err(_) => skipped += 1,
                    }
                } else {
                    skipped += 1;
                }
            }

            if sections.is_empty() {
                self.status_message = if skipped > 0 {
                    format!("Linked: no editable text files in quickfix ({skipped} skipped)")
                } else {
                    "Linked: no editable text files in quickfix".into()
                };
                return None;
            }

            let doc = build_linked_document(&mut sections, &bodies);
            let any_dirty = sections.iter().any(|s| s.dirty);
            let file_count = sections.len();

            // Determine initial cursor position from active quickfix entry (if matched).
            let mut initial_line = sections[0].content_start_line();
            let mut initial_col = 0usize;
            if let Some(active_entry) = &active_qf_entry {
                let matched_sec = sections.iter().find(|sec| {
                    if let (Some(sp), Some(ep)) = (&sec.path, &active_entry.path) {
                        let ep_abs = if ep.is_absolute() {
                            normalize_lexical_path(ep)
                        } else {
                            self.resolve_user_path(ep)
                        };
                        *sp == ep_abs
                    } else {
                        sec.buffer_id.is_some() && sec.buffer_id == active_entry.buffer_id
                    }
                });
                if let Some(sec) = matched_sec {
                    let local_line = active_entry.line.min(sec.line_count.saturating_sub(1));
                    initial_line = sec.content_start_line() + local_line;
                    initial_col = active_entry.col.unwrap_or(0);
                }
            }

            // If currently focused in the quickfix split, switch focus to a non-quickfix window
            // so the linked buffer opens in the main editor pane rather than the small bottom split.
            if matches!(self.active().kind, BufferKind::Quickfix)
                && let Some(target_win) = self.windows.find_window(|w| {
                    self.buffers
                        .get(&w.buffer)
                        .is_some_and(|b| !matches!(b.kind, BufferKind::Quickfix))
                })
            {
                self.windows.active = target_win;
                self.sync_active_buffer_from_window();
            }

            let linked_id = if let Some(existing_id) = self.linked_buffer
                && self.buffers.contains_key(&existing_id)
            {
                if let Some(b) = self.buffers.get_mut(&existing_id) {
                    b.set_virtual_content(&doc);
                    b.dirty = any_dirty;
                    b.readonly = false;
                    b.folded_ranges.clear();
                    b.highlights.clear();
                }
                self.highlight_cache.remove(&existing_id);
                existing_id
            } else {
                let id = self.create_buffer(BufferKind::Linked, &doc);
                if let Some(b) = self.buffers.get_mut(&id) {
                    b.dirty = any_dirty;
                }
                self.linked_buffer = Some(id);
                id
            };

            self.linked_views
                .insert(linked_id, LinkedBufferState { sections });
            self.mirror_backing_decorations_to_linked(linked_id);

            self.switch_buffer(linked_id);
            self.jump_to_line_col(initial_line, Some(initial_col));

            let total_content_lines: usize = self
                .linked_views
                .get(&linked_id)
                .map(|st| st.sections.iter().map(|s| s.line_count).sum())
                .unwrap_or(0);
            let file_noun = if file_count == 1 { "file" } else { "files" };
            self.status_message = if skipped > 0 {
                format!(
                    "Linked: {file_count} {file_noun} ({total_content_lines} lines, {skipped} skipped)"
                )
            } else {
                format!("Linked: {file_count} {file_noun} ({total_content_lines} lines)")
            };
            Some(linked_id)
        }

        /// Mirrors `git_signs` and `diagnostics` from any open backing buffers into `linked_id`.
        pub(crate) fn mirror_backing_decorations_to_linked(&mut self, linked_id: BufferId) {
            let Some(sections) = self
                .linked_views
                .get(&linked_id)
                .map(|s| s.sections.clone())
            else {
                return;
            };
            let mut merged_signs: HashMap<usize, vee_core::GitSignKind> = HashMap::new();
            let mut merged_diags: Vec<vee_core::Diagnostic> = Vec::new();
            for sec in &sections {
                let Some(bid) = sec.buffer_id else {
                    continue;
                };
                let Some(src) = self.buffers.get(&bid) else {
                    continue;
                };
                let base_line = sec.content_start_line();
                for (&local_l, &sign) in &src.git_signs {
                    if local_l < sec.line_count {
                        merged_signs.insert(base_line + local_l, sign);
                    }
                }
                for d in &src.diagnostics {
                    if d.line < sec.line_count {
                        let mut mapped = d.clone();
                        mapped.line = base_line + d.line;
                        mapped.end_line =
                            base_line + d.end_line.min(sec.line_count.saturating_sub(1));
                        merged_diags.push(mapped);
                    }
                }
            }
            if let Some(buf) = self.buffers.get_mut(&linked_id) {
                buf.git_signs = merged_signs;
                buf.diagnostics = merged_diags;
            }
        }

        /// Recomputes section layout and propagates edits from a `BufferKind::Linked` buffer
        /// to any currently open backing `BufferId`s (live bidirectional sync).
        pub(crate) fn sync_linked_after_edit(&mut self, linked_id: BufferId) {
            if self.syncing_linked {
                return;
            }
            let Some(linked_rope) = self.buffers.get(&linked_id).map(|b| b.rope.clone()) else {
                return;
            };

            let mut open_updates: Vec<(BufferId, String)> = Vec::new();
            let mut any_dirty = false;

            if let Some(state) = self.linked_views.get_mut(&linked_id) {
                recompute_section_layout(&linked_rope, &mut state.sections);
                let sec_count = state.sections.len();
                for i in 0..sec_count {
                    let is_last = i + 1 == sec_count;
                    let sec = &mut state.sections[i];
                    // Auto-attach if a file was opened after the linked buffer was created.
                    if sec.buffer_id.is_none()
                        && let Some(ref p) = sec.path
                        && let Some((&bid, _)) = self
                            .buffers
                            .iter()
                            .find(|(_, b)| b.kind.file_path() == Some(p.as_path()))
                    {
                        sec.buffer_id = Some(bid);
                    }
                    let body = extract_section_body(&linked_rope, sec, is_last);
                    sec.dirty = body != sec.saved_text;
                    if sec.dirty {
                        any_dirty = true;
                    }
                    if let Some(bid) = sec.buffer_id
                        && let Some(target_buf) = self.buffers.get(&bid)
                    {
                        let reconstructed =
                            reconstruct_file_text(&body, sec.trailing_newline, sec.crlf);
                        if target_buf.text() != reconstructed {
                            open_updates.push((bid, reconstructed));
                        }
                    }
                }
            }

            if !open_updates.is_empty() {
                self.syncing_linked = true;
                for (bid, new_text) in open_updates {
                    let old_text = self.buffers.get(&bid).map(Buffer::text).unwrap_or_default();
                    let tx = diff_to_transaction(&old_text, &new_text);
                    if !tx.is_empty() {
                        self.apply_tx_to_buffer(bid, tx, "linked edit", Assoc::Before);
                    }
                }
                self.syncing_linked = false;
            }

            // Re-check dirty against open buffers as well.
            if let Some(state) = self.linked_views.get_mut(&linked_id) {
                for sec in &mut state.sections {
                    if let Some(bid) = sec.buffer_id
                        && let Some(b) = self.buffers.get(&bid)
                        && b.dirty
                    {
                        sec.dirty = true;
                        any_dirty = true;
                    }
                }
            }

            if let Some(buf) = self.buffers.get_mut(&linked_id) {
                buf.dirty = any_dirty;
            }
            self.mirror_backing_decorations_to_linked(linked_id);
            self.highlight_cache.remove(&linked_id);
        }

        /// Propagates edits/reloads/saves from a standalone backing buffer (`file_buf_id`)
        /// into every `BufferKind::Linked` buffer that links to it.
        pub(crate) fn sync_open_buffer_to_linked(&mut self, file_buf_id: BufferId) {
            if self.syncing_linked || self.linked_views.is_empty() {
                return;
            }
            let Some((file_path, new_raw, is_dirty, is_ro)) =
                self.buffers.get(&file_buf_id).map(|b| {
                    (
                        b.kind.file_path().map(PathBuf::from),
                        b.text(),
                        b.dirty,
                        b.readonly,
                    )
                })
            else {
                return;
            };
            let (new_body, new_trailing_nl, new_crlf) = split_file_text(&new_raw);
            let linked_ids: Vec<BufferId> = self.linked_views.keys().copied().collect();

            self.syncing_linked = true;
            for linked_id in linked_ids {
                if linked_id == file_buf_id || !self.buffers.contains_key(&linked_id) {
                    continue;
                }
                let mut matched_idx = None;
                if let Some(state) = self.linked_views.get_mut(&linked_id) {
                    for (idx, sec) in state.sections.iter_mut().enumerate() {
                        let matches_id = sec.buffer_id == Some(file_buf_id);
                        let matches_path = file_path
                            .as_ref()
                            .is_some_and(|p| sec.path.as_ref() == Some(p));
                        if matches_id || matches_path {
                            sec.buffer_id = Some(file_buf_id);
                            matched_idx = Some(idx);
                            break;
                        }
                    }
                }
                let Some(sec_idx) = matched_idx else {
                    continue;
                };

                let (body_start, body_end, cur_body) = {
                    let rope = &self.buffers[&linked_id].rope;
                    let state = &self.linked_views[&linked_id];
                    let is_last = sec_idx + 1 == state.sections.len();
                    let sec = &state.sections[sec_idx];
                    let (s, e) = section_body_char_range(rope, sec, is_last);
                    (s, e, rope.slice(s..e).to_string())
                };

                if cur_body != new_body {
                    let sanitized_body = new_body.replace(LINKED_HEADER_SENTINEL, "");
                    let tx = Transaction::from_changes(vec![Change::new(
                        body_start,
                        body_end,
                        sanitized_body,
                    )]);
                    if let Some(linked_buf) = self.buffers.get_mut(&linked_id) {
                        linked_buf.apply_transaction(tx, "sync backing buffer", Assoc::Before);
                    }
                    let linked_rope = self.buffers[&linked_id].rope.clone();
                    if let Some(state) = self.linked_views.get_mut(&linked_id) {
                        recompute_section_layout(&linked_rope, &mut state.sections);
                    }
                }

                let mut any_dirty = false;
                if let Some(state) = self.linked_views.get_mut(&linked_id) {
                    let sec = &mut state.sections[sec_idx];
                    sec.trailing_newline = new_trailing_nl;
                    sec.crlf = new_crlf;
                    sec.readonly = is_ro;
                    if !is_dirty {
                        sec.saved_text = new_body.clone();
                        sec.dirty = false;
                    } else {
                        sec.dirty = true;
                    }
                    any_dirty = state.sections.iter().any(|s| s.dirty);
                }
                if let Some(linked_buf) = self.buffers.get_mut(&linked_id) {
                    linked_buf.dirty = any_dirty;
                }
                self.mirror_backing_decorations_to_linked(linked_id);
                self.highlight_cache.remove(&linked_id);
            }
            self.syncing_linked = false;
        }

        /// Saves all modified sections inside a `BufferKind::Linked` buffer back to their
        /// backing files/buffers (`:w` / `:w!` / `:wa`). Returns the number of files written.
        pub(crate) fn save_linked_buffer_by_id(
            &mut self,
            linked_id: BufferId,
            force: bool,
        ) -> (usize, usize, Vec<String>) {
            let Some(linked_rope) = self.buffers.get(&linked_id).map(|b| b.rope.clone()) else {
                return (0, 0, Vec::new());
            };
            if let Some(state) = self.linked_views.get_mut(&linked_id) {
                recompute_section_layout(&linked_rope, &mut state.sections);
            }
            if self.config.trim_trailing_whitespace {
                self.trim_trailing_whitespace_in_buffer(linked_id);
            }

            let Some(linked_rope) = self.buffers.get(&linked_id).map(|b| b.rope.clone()) else {
                return (0, 0, Vec::new());
            };
            let Some(sections_snapshot) = self
                .linked_views
                .get(&linked_id)
                .map(|st| st.sections.clone())
            else {
                return (0, 0, Vec::new());
            };

            let sec_count = sections_snapshot.len();
            let mut written = 0usize;
            let mut conflicts = 0usize;
            let mut errors: Vec<String> = Vec::new();
            let mut saved_updates: Vec<(usize, String, Option<SystemTime>)> = Vec::new();

            self.syncing_linked = true;
            for (i, sec) in sections_snapshot.iter().enumerate() {
                let is_last = i + 1 == sec_count;
                let body = extract_section_body(&linked_rope, sec, is_last);
                let body_changed = body != sec.saved_text;

                if let Some(ref path) = sec.path {
                    // Resolve open buffer by ID or path.
                    let open_bid = sec
                        .buffer_id
                        .filter(|bid| self.buffers.contains_key(bid))
                        .or_else(|| {
                            self.buffers.iter().find_map(|(&bid, b)| {
                                (b.kind.file_path() == Some(path.as_path())).then_some(bid)
                            })
                        });

                    if let Some(bid) = open_bid {
                        let reconstructed =
                            reconstruct_file_text(&body, sec.trailing_newline, sec.crlf);
                        let cur_open = self.buffers[&bid].text();
                        if cur_open != reconstructed {
                            let tx = diff_to_transaction(&cur_open, &reconstructed);
                            if !tx.is_empty() {
                                self.apply_tx_to_buffer(bid, tx, "linked save", Assoc::Before);
                            }
                        }
                        let needs_write = body_changed || self.buffers[&bid].dirty;
                        if !needs_write {
                            continue;
                        }
                        match self.save_file_buffer(bid, path, None, force) {
                            SaveFileOutcome::Written { .. } => {
                                written += 1;
                                let mtime = self.buffer_mtimes.get(&bid).copied();
                                saved_updates.push((i, body, mtime));
                            }
                            SaveFileOutcome::Conflict => {
                                conflicts += 1;
                            }
                            SaveFileOutcome::Error(e) => {
                                errors.push(format!("{}: {e}", sec.display_path));
                            }
                        }
                    } else {
                        if !body_changed {
                            continue;
                        }
                        if sec.readonly {
                            errors.push(format!("{}: read-only", sec.display_path));
                            continue;
                        }
                        if !force
                            && let Some(seen) = sec.disk_mtime
                            && let Ok(meta) = std::fs::metadata(path)
                            && let Ok(disk) = meta.modified()
                            && disk != seen
                        {
                            conflicts += 1;
                            continue;
                        }
                        let reconstructed =
                            reconstruct_file_text(&body, sec.trailing_newline, sec.crlf);
                        match std::fs::write(path, &reconstructed) {
                            Ok(()) => {
                                written += 1;
                                let mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
                                self.refresh_clean_oil_buffers_for_parent(path);
                                saved_updates.push((i, body, mtime));
                            }
                            Err(e) => {
                                errors.push(format!("{}: {e}", sec.display_path));
                            }
                        }
                    }
                } else if let Some(bid) = sec.buffer_id
                    && self.buffers.contains_key(&bid)
                    && body_changed
                {
                    let reconstructed =
                        reconstruct_file_text(&body, sec.trailing_newline, sec.crlf);
                    let cur_open = self.buffers[&bid].text();
                    if cur_open != reconstructed {
                        let tx = diff_to_transaction(&cur_open, &reconstructed);
                        if !tx.is_empty() {
                            self.apply_tx_to_buffer(bid, tx, "linked save", Assoc::Before);
                        }
                    }
                    saved_updates.push((i, body, None));
                }
            }
            self.syncing_linked = false;

            let mut still_dirty = false;
            if let Some(state) = self.linked_views.get_mut(&linked_id) {
                for (idx, body, mtime) in saved_updates {
                    if let Some(sec) = state.sections.get_mut(idx) {
                        sec.saved_text = body;
                        sec.dirty = false;
                        if mtime.is_some() {
                            sec.disk_mtime = mtime;
                        }
                    }
                }
                still_dirty = state.sections.iter().any(|s| s.dirty);
            }
            if let Some(buf) = self.buffers.get_mut(&linked_id) {
                if !still_dirty {
                    buf.mark_saved();
                } else {
                    buf.dirty = true;
                }
            }
            self.mirror_backing_decorations_to_linked(linked_id);
            (written, conflicts, errors)
        }

        /// Saves the active `BufferKind::Linked` buffer and updates `self.status_message`.
        pub(crate) fn save_linked_buffer(&mut self, force: bool) {
            let linked_id = self.active_buffer;
            let (written, conflicts, errors) = self.save_linked_buffer_by_id(linked_id, force);

            let mut parts = Vec::new();
            if written > 0 {
                let noun = if written == 1 { "file" } else { "files" };
                parts.push(format!("wrote {written} {noun}"));
            }
            if conflicts > 0 {
                parts.push(format!("{conflicts} changed on disk (use :w! to override)"));
            }
            if !errors.is_empty() {
                parts.push(format!("{} error(s): {}", errors.len(), errors[0]));
            }
            self.status_message = if parts.is_empty() {
                "Linked: no modified files".into()
            } else {
                format!("Linked: {}", parts.join("; "))
            };
        }

        /// Reloads all sections in a `BufferKind::Linked` buffer from their open buffers / disk (`:e` / `:e!`).
        pub(crate) fn reload_linked_buffer(&mut self, id: BufferId, force: bool) -> bool {
            let Some(buf) = self.buffers.get(&id) else {
                return false;
            };
            if !force && buf.dirty {
                self.status_message = "No write since last change (add ! to override)".into();
                return false;
            }
            let Some(old_sections) = self.linked_views.get(&id).map(|s| s.sections.clone()) else {
                return false;
            };

            let mut sections = Vec::with_capacity(old_sections.len());
            let mut bodies = Vec::with_capacity(old_sections.len());
            for mut sec in old_sections {
                if let Some(bid) = sec.buffer_id.filter(|b| self.buffers.contains_key(b)) {
                    let b = &self.buffers[&bid];
                    let (body, trailing_nl, crlf) = split_file_text(&b.text());
                    sec.trailing_newline = trailing_nl;
                    sec.crlf = crlf;
                    sec.readonly = b.readonly;
                    sec.dirty = b.dirty;
                    if !b.dirty {
                        sec.saved_text = body.clone();
                    }
                    sections.push(sec);
                    bodies.push(body);
                } else if let Some(ref path) = sec.path
                    && let Ok(raw) = std::fs::read_to_string(path)
                {
                    let (body, trailing_nl, crlf) = split_file_text(&raw);
                    sec.trailing_newline = trailing_nl;
                    sec.crlf = crlf;
                    sec.dirty = false;
                    sec.saved_text = body.clone();
                    sec.disk_mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
                    sections.push(sec);
                    bodies.push(body);
                }
            }

            if sections.is_empty() {
                self.status_message = "Linked: no backing files available to reload".into();
                return false;
            }

            let doc = build_linked_document(&mut sections, &bodies);
            let any_dirty = sections.iter().any(|s| s.dirty);
            let count = sections.len();
            if let Some(buf) = self.buffers.get_mut(&id) {
                buf.set_virtual_content(&doc);
                buf.dirty = any_dirty;
                buf.folded_ranges.clear();
                buf.highlights.clear();
            }
            self.linked_views.insert(id, LinkedBufferState { sections });
            self.mirror_backing_decorations_to_linked(id);
            self.highlight_cache.remove(&id);
            self.status_message = format!("Linked: reloaded {count} file(s)");
            true
        }

        /// Opens the standalone file/buffer for the linked section under the cursor (`<CR>` in `[keys.linked]`),
        /// preserving any unsaved in-memory edits from the linked section and jumping to the exact local `(line, col)`.
        pub async fn linked_open_section_file(&mut self) {
            let linked_id = self.active_buffer;
            if !matches!(self.active().kind, BufferKind::Linked) {
                return;
            }
            let (cur_line, cur_col) = self
                .active()
                .cursor_line_col(self.active().cursors.primary().head);
            let Some((sec_idx, sec, is_last)) = self.linked_views.get(&linked_id).and_then(|st| {
                let idx = st.section_index_at_line(cur_line)?;
                Some((idx, st.sections[idx].clone(), idx + 1 == st.sections.len()))
            }) else {
                return;
            };
            let local_line = cur_line.saturating_sub(sec.content_start_line());
            let local_col = if cur_line == sec.header_line {
                0
            } else {
                cur_col
            };
            let unsaved_text = if sec.dirty {
                let body = extract_section_body(&self.active().rope, &sec, is_last);
                Some(reconstruct_file_text(&body, sec.trailing_newline, sec.crlf))
            } else {
                None
            };

            self.record_current_jump();
            let opened_id = if let Some(bid) = sec.buffer_id
                && self.buffers.contains_key(&bid)
            {
                self.switch_buffer(bid);
                Some(bid)
            } else if let Some(ref path) = sec.path {
                match self.open_path(path).await {
                    Ok(bid) => {
                        if let Some(st) = self.linked_views.get_mut(&linked_id)
                            && let Some(s) = st.sections.get_mut(sec_idx)
                        {
                            s.buffer_id = Some(bid);
                        }
                        if let Some(new_text) = unsaved_text {
                            let cur = self.buffers[&bid].text();
                            if cur != new_text {
                                self.syncing_linked = true;
                                let tx = diff_to_transaction(&cur, &new_text);
                                if !tx.is_empty() {
                                    self.apply_tx_to_buffer(
                                        bid,
                                        tx,
                                        "linked sync on open",
                                        Assoc::Before,
                                    );
                                }
                                self.syncing_linked = false;
                            }
                        }
                        Some(bid)
                    }
                    Err(e) => {
                        self.set_status_error(format!(
                            "Linked: failed to open {}: {e}",
                            path.display()
                        ));
                        None
                    }
                }
            } else {
                None
            };

            if opened_id.is_some() {
                self.jump_to_line_col(local_line, Some(local_col));
            }
        }

        /// Jumps to the next (`forward = true`, `]]`) or previous (`[[`) file section header
        /// inside a `BufferKind::Linked` buffer.
        pub fn linked_jump_section(&mut self, forward: bool) {
            let linked_id = self.active_buffer;
            let Some(sections) = self
                .linked_views
                .get(&linked_id)
                .map(|st| st.sections.clone())
            else {
                return;
            };
            if sections.is_empty() {
                return;
            }
            let (cur_line, _) = self
                .active()
                .cursor_line_col(self.active().cursors.primary().head);
            let cur_idx = self
                .linked_views
                .get(&linked_id)
                .and_then(|st| st.section_index_at_line(cur_line))
                .unwrap_or(0);

            let target_idx = if forward {
                (cur_idx + 1) % sections.len()
            } else if cur_line > sections[cur_idx].header_line {
                cur_idx
            } else if cur_idx == 0 {
                sections.len() - 1
            } else {
                cur_idx - 1
            };

            let target_line = sections[target_idx].header_line;
            self.record_current_jump();
            let buf = self.active_mut();
            let pos = motion::line_start_char(&buf.rope, target_line);
            buf.cursors = CursorSet::single(Cursor::point(pos.min(buf.rope.len_chars())));
            self.status_message = format!(
                "Linked [{}/{}]: {}",
                target_idx + 1,
                sections.len(),
                sections[target_idx].display_path
            );
        }

        /// Computes viewport-scoped per-section Tree-sitter syntax highlights for `BufferKind::Linked`.
        /// Only parses sections overlapping `[start_line .. end_line)` and reuses open backing
        /// buffers' existing `SyntaxState`s when available.
        pub(crate) fn refresh_linked_highlights(
            &mut self,
            buf_id: BufferId,
            start_line: usize,
            end_line: usize,
        ) {
            let Some(buf) = self.buffers.get(&buf_id) else {
                return;
            };
            let total_lines = buf.rope.len_lines();
            let clamped_end = end_line.min(total_lines);
            if start_line >= clamped_end {
                if let Some(b) = self.buffers.get_mut(&buf_id) {
                    b.highlights.clear();
                }
                return;
            }
            let Some(sections) = self.linked_views.get(&buf_id).map(|st| st.sections.clone())
            else {
                return;
            };

            let linked_rope = buf.rope.clone();
            let sec_count = sections.len();
            let mut spans: Vec<HighlightSpan> = Vec::new();

            for (i, sec) in sections.iter().enumerate() {
                let sec_start = sec.content_start_line();
                let sec_end_excl = (sec.end_line() + 1).min(total_lines);
                if sec_end_excl <= start_line || sec_start >= clamped_end {
                    continue;
                }
                let Some(lang) = sec.language.as_deref() else {
                    continue;
                };

                let is_last = i + 1 == sec_count;
                let (body_char_start, body_char_end) =
                    section_body_char_range(&linked_rope, sec, is_last);
                let body_byte_offset = linked_rope.char_to_byte(body_char_start);

                let vis_start_line = start_line.max(sec_start);
                let vis_end_line = clamped_end.min(sec_end_excl);
                let vis_rel_start_byte = linked_rope
                    .line_to_byte(vis_start_line)
                    .saturating_sub(body_byte_offset);
                let vis_rel_end_byte = if vis_end_line < total_lines {
                    linked_rope
                        .line_to_byte(vis_end_line)
                        .saturating_sub(body_byte_offset)
                } else {
                    linked_rope.len_bytes().saturating_sub(body_byte_offset)
                };

                // Fast path: reuse an open backing buffer's already-parsed SyntaxState if unmodified
                // or already synced.
                let body_text = linked_rope
                    .slice(body_char_start..body_char_end)
                    .to_string();
                let sec_rope = Rope::from_str(&body_text);
                let clamped_rel_end = vis_rel_end_byte.min(sec_rope.len_bytes());
                if vis_rel_start_byte >= clamped_rel_end {
                    continue;
                }

                let state = match self.quickfix_syntax_states.entry(lang.to_string()) {
                    std::collections::hash_map::Entry::Occupied(e) => Some(e.into_mut()),
                    std::collections::hash_map::Entry::Vacant(e) => {
                        SyntaxState::new(lang, &self.syntax_registry)
                            .ok()
                            .map(|st| e.insert(st))
                    }
                };
                let Some(st) = state else {
                    continue;
                };
                st.parse_full(&sec_rope);
                let sec_spans = st.highlights_in_range(
                    &sec_rope,
                    &self.syntax_registry,
                    vis_rel_start_byte..clamped_rel_end,
                );
                for sp in sec_spans {
                    spans.push(HighlightSpan {
                        start_byte: body_byte_offset + sp.start_byte,
                        end_byte: body_byte_offset + sp.end_byte,
                        capture: sp.capture,
                    });
                }
            }

            spans.sort_by_key(|s| (s.start_byte, s.end_byte));
            if let Some(b) = self.buffers.get_mut(&buf_id) {
                b.highlights = spans;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn make_section(id: usize, name: &str, readonly: bool) -> LinkedSection {
        LinkedSection {
            id,
            path: Some(PathBuf::from(format!("/ws/{name}"))),
            buffer_id: None,
            display_path: name.to_string(),
            language: vee_core::detect_language_from_path(Path::new(name)).map(String::from),
            crlf: false,
            trailing_newline: true,
            readonly,
            dirty: false,
            saved_text: String::new(),
            disk_mtime: None,
            header_line: 0,
            line_count: 1,
        }
    }

    #[test]
    fn split_and_reconstruct_preserves_lf_crlf_and_trailing_newline() {
        for sample in ["", "\n", "abc", "abc\n", "abc\n\n", "a\r\nb\r\n", "a\r\nb"] {
            let (body, trailing_nl, crlf) = split_file_text(sample);
            let roundtrip = reconstruct_file_text(&body, trailing_nl, crlf);
            assert_eq!(roundtrip, sample, "round-trip failed for {sample:?}");
        }
    }

    #[test]
    fn build_and_extract_round_trips_multiple_sections() {
        let mut secs = vec![
            make_section(1, "a.rs", false),
            make_section(2, "empty.rs", false),
            make_section(3, "b.toml", false),
        ];
        let bodies = vec![
            "fn a() {\n    1\n}".to_string(),
            String::new(),
            "key = \"val\"".to_string(),
        ];
        let doc = build_linked_document(&mut secs, &bodies);
        let rope = Rope::from_str(&doc);

        assert_eq!(secs[0].header_line, 0);
        assert_eq!(secs[0].line_count, 3);
        assert_eq!(secs[1].header_line, 4);
        assert_eq!(secs[1].line_count, 1);
        assert_eq!(secs[2].header_line, 6);
        assert_eq!(secs[2].line_count, 1);

        assert_eq!(extract_section_body(&rope, &secs[0], false), bodies[0]);
        assert_eq!(extract_section_body(&rope, &secs[1], false), bodies[1]);
        assert_eq!(extract_section_body(&rope, &secs[2], true), bodies[2]);

        let mut recomputed = secs.clone();
        for s in &mut recomputed {
            s.header_line = 999;
            s.line_count = 999;
        }
        recompute_section_layout(&rope, &mut recomputed);
        for (a, b) in secs.iter().zip(recomputed.iter()) {
            assert_eq!(a.header_line, b.header_line);
            assert_eq!(a.line_count, b.line_count);
        }
    }

    #[test]
    fn sanitize_blocks_header_edits_and_preserves_clean_section_edits() {
        let mut secs = vec![
            make_section(1, "a.rs", false),
            make_section(2, "b.rs", false),
        ];
        let bodies = vec!["a1\na2".to_string(), "b1".to_string()];
        let doc = build_linked_document(&mut secs, &bodies);
        let rope = Rope::from_str(&doc);

        // 1. Deleting header 0 is completely blocked.
        let h0_end = rope.line(0).len_chars();
        let (tx, blocked) = sanitize_linked_transaction(
            &rope,
            &secs,
            Transaction::from_changes(vec![Change::delete(0, h0_end)]),
        );
        assert!(blocked);
        assert!(tx.is_empty());

        // 2. Clean `dd` on last line ("a2\n") of section 0 deletes "\na2" cleanly.
        let a2_start = rope.line_to_char(2);
        let a2_end = a2_start + rope.line(2).len_chars();
        let (tx, blocked) = sanitize_linked_transaction(
            &rope,
            &secs,
            Transaction::from_changes(vec![Change::delete(a2_start, a2_end)]),
        );
        assert!(blocked);
        let mut r2 = rope.clone();
        for c in tx.changes().iter().rev() {
            r2.remove(c.from..c.to);
        }
        assert_eq!(
            r2.to_string(),
            format!("{LINKED_HEADER_SENTINEL}1\na1\n{LINKED_HEADER_SENTINEL}2\nb1")
        );

        // 3. Visual delete spanning from "a2" across header 2 into "b1" deletes both content parts
        //    while keeping header 2 intact.
        let (tx, blocked) = sanitize_linked_transaction(
            &rope,
            &secs,
            Transaction::from_changes(vec![Change::delete(a2_start, rope.len_chars())]),
        );
        assert!(blocked);
        let mut r3 = rope.clone();
        for c in tx.changes().iter().rev() {
            r3.remove(c.from..c.to);
        }
        assert_eq!(
            r3.to_string(),
            format!("{LINKED_HEADER_SENTINEL}1\na1\n{LINKED_HEADER_SENTINEL}2\n")
        );

        // 4. Inserting sentinel character is stripped.
        let body_pos = rope.line_to_char(1);
        let (tx, blocked) = sanitize_linked_transaction(
            &rope,
            &secs,
            Transaction::from_changes(vec![Change::insert(
                body_pos,
                format!("x{LINKED_HEADER_SENTINEL}y"),
            )]),
        );
        assert!(blocked);
        assert_eq!(tx.changes()[0].insert, "xy");

        // 5. Whole-line replacement (including trailing `\n` right before next header, as emitted
        //    by `:%s` / line-diff) does not duplicate the section-boundary newline.
        let (tx, blocked) = sanitize_linked_transaction(
            &rope,
            &secs,
            Transaction::from_changes(vec![Change::new(a2_start, a2_end, "A2_NEW\n")]),
        );
        assert!(!blocked);
        let mut r5 = rope.clone();
        for c in tx.changes().iter().rev() {
            r5.remove(c.from..c.to);
            r5.insert(c.from, &c.insert);
        }
        assert_eq!(
            r5.to_string(),
            format!("{LINKED_HEADER_SENTINEL}1\na1\nA2_NEW\n{LINKED_HEADER_SENTINEL}2\nb1")
        );
    }

    #[test]
    fn sanitize_blocks_edits_in_readonly_section_while_allowing_writable_section() {
        let mut secs = vec![
            make_section(1, "ro.rs", true),
            make_section(2, "rw.rs", false),
        ];
        let bodies = vec!["immutable".to_string(), "editable".to_string()];
        let doc = build_linked_document(&mut secs, &bodies);
        let rope = Rope::from_str(&doc);

        let ro_pos = rope.line_to_char(1);
        let rw_pos = rope.line_to_char(3);
        let (tx, blocked) = sanitize_linked_transaction(
            &rope,
            &secs,
            Transaction::from_changes(vec![
                Change::insert(ro_pos, "bad"),
                Change::insert(rw_pos, "ok_"),
            ]),
        );
        assert!(blocked);
        assert_eq!(tx.changes().len(), 1);
        assert_eq!(tx.changes()[0].from, rw_pos);
        assert_eq!(tx.changes()[0].insert, "ok_");
    }

    #[test]
    fn strip_linked_header_lines_removes_sentinels_from_yanks() {
        let raw = format!("line1\n{LINKED_HEADER_SENTINEL}2\nline2\n");
        assert_eq!(strip_linked_header_lines(&raw), "line1\nline2\n");
    }
}
