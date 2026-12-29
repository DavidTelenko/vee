use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow};
use unicode_width::UnicodeWidthChar;
use vee_core::{BufferId, DiagnosticSeverity};
use vee_ui::{QuickfixGutterRow, QuickfixViewportData};

/// How to trim leading whitespace from quickfix result lines (mirrors `quicker.nvim`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrimWhitespaceMode {
    #[default]
    Common,
    All,
    None,
}

impl TrimWhitespaceMode {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "all" => Self::All,
            "none" | "false" | "off" => Self::None,
            _ => Self::Common,
        }
    }
}

/// Target backing a quickfix entry for magic editing.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum QuickfixTarget {
    File(PathBuf),
    Buffer(BufferId),
}

/// A single entry in the editor's quickfix list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickfixEntry {
    /// Stable 1-based entry ID used as the concealed `/<id> ` prefix in the quickfix buffer.
    pub id: usize,
    /// Backing file path on disk (None for scratch/temp/virtual buffers).
    pub path: Option<PathBuf>,
    /// Backing open buffer ID (if originating from or matching an open buffer).
    pub buffer_id: Option<BufferId>,
    /// 0-based line index in the target file/buffer.
    pub line: usize,
    /// Optional 0-based column/character offset in the target line.
    pub col: Option<usize>,
    /// Original untrimmed source line text.
    pub text: String,
    /// Leading whitespace stripped when displaying in the quickfix buffer.
    pub trimmed_prefix: String,
    /// Shortened relative display path (or buffer display name).
    pub display_path: String,
    /// Optional diagnostic severity.
    pub severity: Option<DiagnosticSeverity>,
    /// Whether this entry points to a valid navigable location.
    pub valid: bool,
    /// True if this entry originates from an immutable/readonly/special buffer.
    pub immutable: bool,
}

impl QuickfixEntry {
    pub fn target(&self) -> Option<QuickfixTarget> {
        if let Some(p) = &self.path {
            Some(QuickfixTarget::File(p.clone()))
        } else {
            self.buffer_id.map(QuickfixTarget::Buffer)
        }
    }

    pub fn display_text(&self) -> &str {
        self.text
            .strip_prefix(&self.trimmed_prefix)
            .unwrap_or(&self.text)
    }
}

/// A parsed line from an imported quickfix file (`<filepath>:<line>[:<col>]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickfixImportItem {
    pub path: PathBuf,
    /// 0-based line index.
    pub line: usize,
    /// Optional 0-based column index.
    pub col: Option<usize>,
}

/// A single planned source-line edit produced from saving the magic quickfix buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickfixLineEdit {
    pub target: QuickfixTarget,
    /// 0-based line index in the target file/buffer.
    pub line: usize,
    pub expected_old: String,
    pub new_text: String,
}

/// Result of diffing the edited quickfix buffer against the current `QuickfixList`.
#[derive(Debug, Clone)]
pub struct QuickfixEditPlan {
    pub kept_entries: Vec<QuickfixEntry>,
    pub edits: Vec<QuickfixLineEdit>,
}

/// Central quickfix list state owned by `Editor`.
#[derive(Debug, Clone, Default)]
pub struct QuickfixList {
    pub entries: Vec<QuickfixEntry>,
    pub current: Option<usize>,
    next_id: usize,
}

impl QuickfixList {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.current = None;
    }

    /// Returns `true` if the quickfix buffer can be edited as a "magic" buffer.
    /// If any entry originates from an immutable/readonly/special buffer, the
    /// entire quickfix buffer must be immutable (`false`).
    pub fn is_editable(&self) -> bool {
        !self.entries.is_empty()
            && self
                .entries
                .iter()
                .all(|e| !e.immutable && e.valid && e.target().is_some())
    }

    /// Returns `true` if the list can be exported to `<filepath>:<line>[:<col>]`.
    /// Disallowed when empty or when any entry is not located in a file on disk.
    pub fn can_export(&self) -> bool {
        !self.entries.is_empty() && self.entries.iter().all(|e| e.path.is_some())
    }

    /// Replaces all entries, assigning stable concealed IDs, display paths, and
    /// whitespace trimming prefixes.
    pub fn set_entries(
        &mut self,
        mut entries: Vec<QuickfixEntry>,
        root: &Path,
        trim_mode: TrimWhitespaceMode,
    ) {
        for e in &mut entries {
            self.next_id += 1;
            e.id = self.next_id;
            if e.display_path.is_empty()
                && let Some(p) = &e.path
            {
                e.display_path = shorten_display_path(p, root);
            }
            e.text = e.text.trim_end_matches(['\r', '\n']).to_string();
        }
        apply_whitespace_trimming(&mut entries, trim_mode);
        self.current = if entries.is_empty() { None } else { Some(0) };
        self.entries = entries;
    }

    /// Appends a single entry to the quickfix list, deduplicating exact `(target, line)`
    /// locations. Returns `Ok(new_index)` if inserted or `Err(existing_index)` if already present.
    pub fn add_entry(
        &mut self,
        mut entry: QuickfixEntry,
        root: &Path,
        trim_mode: TrimWhitespaceMode,
    ) -> std::result::Result<usize, usize> {
        let new_target = entry.target();
        if let Some(existing) = self
            .entries
            .iter()
            .position(|e| e.target() == new_target && e.line == entry.line)
        {
            self.current = Some(existing);
            return Err(existing);
        }
        self.next_id += 1;
        entry.id = self.next_id;
        if entry.display_path.is_empty()
            && let Some(p) = &entry.path
        {
            entry.display_path = shorten_display_path(p, root);
        }
        entry.text = entry.text.trim_end_matches(['\r', '\n']).to_string();
        self.entries.push(entry);
        apply_whitespace_trimming(&mut self.entries, trim_mode);
        let idx = self.entries.len() - 1;
        self.current = Some(idx);
        Ok(idx)
    }

    /// Removes the entry at `idx`, updating `current` and whitespace trimming.
    pub fn remove_entry(
        &mut self,
        idx: usize,
        trim_mode: TrimWhitespaceMode,
    ) -> Option<QuickfixEntry> {
        if idx >= self.entries.len() {
            return None;
        }
        let removed = self.entries.remove(idx);
        apply_whitespace_trimming(&mut self.entries, trim_mode);
        if self.entries.is_empty() {
            self.current = None;
        } else {
            self.current = Some(match self.current {
                Some(cur) if cur > idx => cur - 1,
                Some(cur) => cur.min(self.entries.len() - 1),
                None => idx.min(self.entries.len() - 1),
            });
        }
        Some(removed)
    }

    /// Advances to the next entry (wrapping around) and returns a reference to it.
    pub fn next_entry(&mut self) -> Option<(usize, &QuickfixEntry)> {
        if self.entries.is_empty() {
            return None;
        }
        let idx = match self.current {
            Some(i) => (i + 1) % self.entries.len(),
            None => 0,
        };
        self.current = Some(idx);
        self.entries.get(idx).map(|e| (idx, e))
    }

    /// Moves to the previous entry (wrapping around) and returns a reference to it.
    pub fn prev_entry(&mut self) -> Option<(usize, &QuickfixEntry)> {
        if self.entries.is_empty() {
            return None;
        }
        let idx = match self.current {
            Some(0) | None => self.entries.len() - 1,
            Some(i) => i - 1,
        };
        self.current = Some(idx);
        self.entries.get(idx).map(|e| (idx, e))
    }

    /// Looks up an entry index by its stable concealed ID.
    pub fn index_of_id(&self, id: usize) -> Option<usize> {
        self.entries.iter().position(|e| e.id == id)
    }

    /// Renders the quickfix buffer's rope content with concealed `/<id> ` prefixes.
    pub fn render_buffer_text(&self) -> String {
        if self.entries.is_empty() {
            return String::new();
        }
        let max_id = self.entries.iter().map(|e| e.id).max().unwrap_or(1);
        let id_width = max_id.to_string().len().max(3);
        let mut out = String::new();
        for (idx, e) in self.entries.iter().enumerate() {
            if idx > 0 {
                out.push('\n');
            }
            out.push_str(&format!(
                "/{:0width$} {}",
                e.id,
                e.display_text(),
                width = id_width
            ));
        }
        out
    }

    /// Builds the `QuickfixViewportData` used by `vee-ui` to render the
    /// `quicker.nvim`-style gutter (`<filename> ┃<lnum>┃`).
    pub fn viewport_data(
        &self,
        max_filename_width: usize,
        vert_border: char,
    ) -> QuickfixViewportData {
        let mut rows = HashMap::with_capacity(self.entries.len());
        let mut filename_col_width = 0usize;
        let mut max_lnum = 99usize;

        for e in &self.entries {
            let trunc = truncate_filename_left(&e.display_path, max_filename_width);
            let w = display_width(&trunc);
            filename_col_width = filename_col_width.max(w);
            let src_lnum = if e.valid { Some(e.line + 1) } else { None };
            if let Some(n) = src_lnum {
                max_lnum = max_lnum.max(n);
            }
            rows.insert(
                e.id,
                QuickfixGutterRow {
                    id: e.id,
                    filename: trunc,
                    src_lnum,
                    valid: e.valid,
                },
            );
        }

        let lnum_col_width = max_lnum.to_string().len().max(2);
        let current_entry_id = self.current.and_then(|i| self.entries.get(i)).map(|e| e.id);

        QuickfixViewportData {
            rows,
            filename_col_width,
            lnum_col_width,
            vert_border,
            current_entry_id,
        }
    }

    /// Exports the quickfix list as `<filepath>:<line>[:<col>]` lines (1-based).
    pub fn export_string(&self, root: &Path) -> Result<String> {
        if self.entries.is_empty() {
            return Err(anyhow!("Quickfix list is empty"));
        }
        if !self.can_export() {
            return Err(anyhow!(
                "Quickfix: cannot export (contains entries not located in files)"
            ));
        }
        let mut out = String::new();
        for (i, e) in self.entries.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            let path = e
                .path
                .as_ref()
                .ok_or_else(|| anyhow!("Quickfix entry has no file path"))?;
            let formatted_path = shorten_display_path(path, root);
            let line_1 = e.line + 1;
            match e.col {
                Some(c) => out.push_str(&format!("{formatted_path}:{line_1}:{}", c + 1)),
                None => out.push_str(&format!("{formatted_path}:{line_1}")),
            }
        }
        out.push('\n');
        Ok(out)
    }

    /// Parses a quickfix export file in `<filepath>:<line>` or `<filepath>:<line>:<col>` format.
    pub fn parse_import_str(content: &str, root: &Path) -> Result<Vec<QuickfixImportItem>> {
        let mut items = Vec::new();
        for (line_no, raw_line) in content.lines().enumerate() {
            let trimmed = raw_line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let item = parse_import_line(trimmed, root).ok_or_else(|| {
                anyhow!(
                    "Quickfix import: invalid entry on line {}: '{}'",
                    line_no + 1,
                    trimmed
                )
            })?;
            items.push(item);
        }
        Ok(items)
    }

    /// Plans source-file edits from the modified quickfix buffer text.
    /// Deleted lines are removed from `kept_entries` (without deleting source lines),
    /// while modified lines produce `QuickfixLineEdit` items.
    pub fn plan_edits(&self, buffer_text: &str) -> Result<QuickfixEditPlan> {
        if !self.is_editable() {
            return Err(anyhow!("Quickfix buffer is immutable"));
        }
        let by_id: HashMap<usize, &QuickfixEntry> =
            self.entries.iter().map(|e| (e.id, e)).collect();
        let trimmed_all = buffer_text.trim_end_matches(['\r', '\n']);
        if trimmed_all.is_empty() {
            return Ok(QuickfixEditPlan {
                kept_entries: Vec::new(),
                edits: Vec::new(),
            });
        }

        let mut kept_entries = Vec::new();
        let mut edits: Vec<QuickfixLineEdit> = Vec::new();
        let mut seen_target_line: HashMap<(QuickfixTarget, usize), String> = HashMap::new();

        for (row_idx, raw_line) in trimmed_all.split('\n').enumerate() {
            let line = raw_line.trim_end_matches('\r');
            let Some((id, prefix_bytes)) = parse_concealed_id(line) else {
                return Err(anyhow!(
                    "Quickfix: line {} has no entry ID (adding new lines is not supported)",
                    row_idx + 1
                ));
            };
            let Some(entry) = by_id.get(&id) else {
                return Err(anyhow!(
                    "Quickfix: line {} references unknown entry ID {}",
                    row_idx + 1,
                    id
                ));
            };

            let edited_display = &line[prefix_bytes..];
            let full_new = format!("{}{}", entry.trimmed_prefix, edited_display);

            let mut updated = (*entry).clone();
            if full_new != entry.text {
                let target = entry.target().ok_or_else(|| {
                    anyhow!("Quickfix: line {} has no editable target", row_idx + 1)
                })?;
                let key = (target.clone(), entry.line);
                if let Some(prev) = seen_target_line.get(&key) {
                    if prev != &full_new {
                        return Err(anyhow!(
                            "Quickfix: conflicting edits on line {} of {}",
                            entry.line + 1,
                            entry.display_path
                        ));
                    }
                } else {
                    seen_target_line.insert(key, full_new.clone());
                    edits.push(QuickfixLineEdit {
                        target,
                        line: entry.line,
                        expected_old: entry.text.clone(),
                        new_text: full_new.clone(),
                    });
                }
                updated.text = full_new;
            }
            kept_entries.push(updated);
        }

        Ok(QuickfixEditPlan {
            kept_entries,
            edits,
        })
    }
}

/// Parses a leading `/<digits> ` concealed entry ID prefix, returning `(id, prefix_bytes)`.
pub fn parse_concealed_id(line: &str) -> Option<(usize, usize)> {
    let rest = line.strip_prefix('/')?;
    let (id_str, _) = rest.split_once(' ')?;
    if id_str.is_empty() || !id_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let id = id_str.parse::<usize>().ok()?;
    Some((id, 1 + id_str.len() + 1))
}

/// Shortens `path` relative to `root` (normalized to forward slashes).
pub fn shorten_display_path(path: &Path, root: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    rel.to_string_lossy().replace('\\', "/")
}

/// Left-truncates `path` with `".."` when its display width exceeds `max_width`.
/// Example: `"lua/plugins/core/conform.lua"` with `max_width = 25` -> `"..lugins/core/conform.lua"`.
pub fn truncate_filename_left(path: &str, max_width: usize) -> String {
    if max_width == 0 {
        return String::new();
    }
    let total = display_width(path);
    if total <= max_width {
        return path.to_string();
    }
    if max_width <= 2 {
        return ".".repeat(max_width);
    }
    let keep_width = max_width - 2;
    let mut acc = 0usize;
    let mut start_byte = path.len();
    for (byte_idx, ch) in path.char_indices().rev() {
        let cw = ch.width().unwrap_or(0);
        if acc + cw > keep_width {
            break;
        }
        acc += cw;
        start_byte = byte_idx;
    }
    format!("..{}", &path[start_byte..])
}

fn display_width(s: &str) -> usize {
    s.chars().map(|c| c.width().unwrap_or(0)).sum()
}

fn parse_import_line(line: &str, root: &Path) -> Option<QuickfixImportItem> {
    let (before_last, last_part) = line.rsplit_once(':')?;
    let last_num = last_part.parse::<usize>().ok()?;
    if last_num == 0 {
        return None;
    }
    // Check whether there is a second `:digits` (meaning `<path>:<line>:<col>`).
    if let Some((before_prev, prev_part)) = before_last.rsplit_once(':')
        && !before_prev.is_empty()
        && let Ok(prev_num) = prev_part.parse::<usize>()
        && prev_num > 0
    {
        let path = resolve_import_path(before_prev, root);
        return Some(QuickfixImportItem {
            path,
            line: prev_num - 1,
            col: Some(last_num - 1),
        });
    }
    if before_last.is_empty() {
        return None;
    }
    let path = resolve_import_path(before_last, root);
    Some(QuickfixImportItem {
        path,
        line: last_num - 1,
        col: None,
    })
}

fn resolve_import_path(raw: &str, root: &Path) -> PathBuf {
    let p = PathBuf::from(raw);
    let is_windows_drive = {
        let b = raw.as_bytes();
        b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/')
    };
    if p.is_absolute() || is_windows_drive {
        p
    } else {
        root.join(p)
    }
}

fn apply_whitespace_trimming(entries: &mut [QuickfixEntry], mode: TrimWhitespaceMode) {
    match mode {
        TrimWhitespaceMode::None => {
            for e in entries {
                e.trimmed_prefix.clear();
            }
        }
        TrimWhitespaceMode::All => {
            for e in entries {
                let ws_len = leading_whitespace_bytes(&e.text);
                e.trimmed_prefix = e.text[..ws_len].to_string();
            }
        }
        TrimWhitespaceMode::Common => {
            let mut prefixes: HashMap<Option<QuickfixTarget>, String> = HashMap::new();
            for e in entries.iter() {
                if e.text.trim().is_empty() {
                    continue;
                }
                let ws_len = leading_whitespace_bytes(&e.text);
                let ws = &e.text[..ws_len];
                let key = e.target();
                match prefixes.get_mut(&key) {
                    None => {
                        prefixes.insert(key, ws.to_string());
                    }
                    Some(existing) => {
                        if !ws.starts_with(existing.as_str()) {
                            if existing.starts_with(ws) {
                                *existing = ws.to_string();
                            } else {
                                existing.clear();
                            }
                        }
                    }
                }
            }
            for e in entries.iter_mut() {
                let key = e.target();
                let pref = prefixes.get(&key).map(|s| s.as_str()).unwrap_or("");
                if !pref.is_empty() && e.text.starts_with(pref) {
                    e.trimmed_prefix = pref.to_string();
                } else {
                    e.trimmed_prefix.clear();
                }
            }
        }
    }
}

fn leading_whitespace_bytes(s: &str) -> usize {
    s.bytes().take_while(|b| *b == b' ' || *b == b'\t').count()
}

mod editor_impl {
    use crate::editor::*;

    impl Editor {
        /// Synchronizes the `BufferKind::Quickfix` buffer's rope, readonly flag, and cursor with `self.quickfix`.
        pub fn sync_quickfix_buffer(&mut self) -> BufferId {
            let text = self.quickfix.render_buffer_text();
            let editable = self.quickfix.is_editable();
            let target_line = self
                .quickfix
                .current
                .unwrap_or(0)
                .min(self.quickfix.len().saturating_sub(1));

            if let Some(existing_id) = self.quickfix_buffer
                && self.buffers.contains_key(&existing_id)
            {
                if let Some(b) = self.buffers.get_mut(&existing_id) {
                    b.set_virtual_content(&text);
                    b.readonly = !editable;
                    b.dirty = false;
                    if b.rope.len_lines() > 0 {
                        let line = target_line.min(b.rope.len_lines().saturating_sub(1));
                        let ch =
                            b.rope.line_to_char(line) + Self::oil_line_prefix_len(&b.rope, line);
                        b.cursors = CursorSet::single(Cursor::point(ch.min(b.rope.len_chars())));
                    }
                }
                self.highlight_cache.remove(&existing_id);
                existing_id
            } else {
                let id = self.create_buffer(BufferKind::Quickfix, &text);
                if let Some(b) = self.buffers.get_mut(&id) {
                    b.readonly = !editable;
                    b.dirty = false;
                    if b.rope.len_lines() > 0 {
                        let line = target_line.min(b.rope.len_lines().saturating_sub(1));
                        let ch =
                            b.rope.line_to_char(line) + Self::oil_line_prefix_len(&b.rope, line);
                        b.cursors = CursorSet::single(Cursor::point(ch.min(b.rope.len_chars())));
                    }
                }
                self.quickfix_buffer = Some(id);
                id
            }
        }

        /// Replaces the quickfix list entries and syncs the quickfix and linked buffers.
        pub fn set_quickfix_entries(&mut self, entries: Vec<QuickfixEntry>) {
            let trim_mode =
                TrimWhitespaceMode::parse(&self.config.quickfix.trim_leading_whitespace);
            self.quickfix
                .set_entries(entries, &self.workspace_root, trim_mode);
            self.sync_quickfix_buffer();
            self.sync_linked_with_quickfix();
        }

        /// Opens the quickfix list in a bottom horizontal split (or focuses it if already open).
        pub fn open_quickfix(&mut self) -> BufferId {
            let id = self.sync_quickfix_buffer();
            if let Some(existing_win) = self.windows.find_window(|w| {
                self.buffers
                    .get(&w.buffer)
                    .is_some_and(|b| matches!(b.kind, BufferKind::Quickfix))
            }) {
                self.windows.active = existing_win;
                self.sync_active_buffer_from_window();
                self.clamp_oil_cursors();
                return id;
            }
            let top_ratio =
                (1.0 - self.config.quickfix.height_ratio.clamp(0.1, 0.8)).clamp(0.2, 0.9);
            self.windows.split_root(
                SplitDirection::Horizontal,
                SplitPlacement::After,
                id,
                top_ratio,
            );
            self.record_buffer_switch(id);
            self.clamp_oil_cursors();
            id
        }

        /// Closes the quickfix split window if open.
        pub fn close_quickfix(&mut self) {
            if let Some(existing_win) = self.windows.find_window(|w| {
                self.buffers
                    .get(&w.buffer)
                    .is_some_and(|b| matches!(b.kind, BufferKind::Quickfix))
            }) && self.windows.close_window(existing_win)
            {
                self.sync_active_buffer_from_window();
                return;
            }
            if matches!(self.active().kind, BufferKind::Quickfix)
                && let Some(&other) = self
                    .buffers
                    .keys()
                    .find(|&&bid| !matches!(self.buffers[&bid].kind, BufferKind::Quickfix))
            {
                self.switch_buffer(other);
            }
        }

        /// Toggles the quickfix bottom split (`<leader>q`).
        pub fn toggle_quickfix(&mut self) {
            if self
                .windows
                .find_window(|w| {
                    self.buffers
                        .get(&w.buffer)
                        .is_some_and(|b| matches!(b.kind, BufferKind::Quickfix))
                })
                .is_some()
            {
                self.close_quickfix();
            } else {
                self.open_quickfix();
            }
        }

        /// Clears all quickfix entries (`:qf clear[!]`) and closes any open linked buffer.
        pub fn clear_quickfix(&mut self, force: bool) {
            if !force && self.linked_has_unsaved_disk_only() {
                self.status_message =
                    "Quickfix: unsaved changes in linked buffer (save with :w or use :qf clear!)"
                        .into();
                return;
            }
            self.quickfix.clear();
            if self.quickfix_buffer.is_some() {
                self.sync_quickfix_buffer();
            }
            self.sync_linked_with_quickfix();
            self.status_message = "Quickfix: cleared".into();
        }

        /// Resolves the quickfix entry index currently under the cursor inside `BufferKind::Quickfix`.
        pub(crate) fn quickfix_cursor_index(&self) -> Option<usize> {
            if !matches!(self.active().kind, BufferKind::Quickfix) {
                return None;
            }
            let (line_idx, _) = self
                .active()
                .cursor_line_col(self.active().cursors.primary().head);
            if line_idx >= self.active().rope.len_lines() {
                return None;
            }
            let line_str = self.active().rope.line(line_idx).to_string();
            let idx = parse_concealed_id(line_str.trim_end_matches(['\r', '\n']))
                .and_then(|(id, _)| self.quickfix.index_of_id(id))
                .or(Some(line_idx))?;
            (idx < self.quickfix.len()).then_some(idx)
        }

        /// Adds an entry to the quickfix list (`:qf add [path[:line[:col]]]` / `<leader>Qa`).
        /// Without an argument, adds the active file/buffer location under the cursor
        /// (including the active section inside a linked buffer or the file under cursor in Oil).
        pub fn quickfix_add(&mut self, arg: Option<&str>) {
            let trimmed_arg = arg.map(str::trim).filter(|s| !s.is_empty());
            let entry = if let Some(raw) = trimmed_arg {
                let (path, line, col) =
                    if let Some(parsed) = super::parse_import_line(raw, &self.workspace_root) {
                        (
                            normalize_lexical_path(&parsed.path),
                            parsed.line,
                            parsed.col,
                        )
                    } else {
                        (self.resolve_user_path(Path::new(raw)), 0, None)
                    };
                if path.is_dir() {
                    self.status_message =
                        format!("Quickfix: cannot add directory {}", path.display());
                    return;
                }
                let open_match = self.buffers.iter().find_map(|(&bid, b)| {
                    (b.kind.file_path() == Some(path.as_path())).then(|| {
                        let txt = if line < b.rope.len_lines() {
                            b.rope
                                .line(line)
                                .to_string()
                                .trim_end_matches(['\r', '\n'])
                                .to_string()
                        } else {
                            String::new()
                        };
                        (bid, b.readonly, txt)
                    })
                });
                let (buffer_id, immutable, text) = if let Some((bid, ro, txt)) = open_match {
                    (Some(bid), ro, txt)
                } else {
                    let Ok(content) = std::fs::read_to_string(&path) else {
                        self.status_message = format!("Quickfix: cannot read {}", path.display());
                        return;
                    };
                    let txt = content.lines().nth(line).unwrap_or("").to_string();
                    (None, false, txt)
                };
                QuickfixEntry {
                    id: 0,
                    path: Some(path.clone()),
                    buffer_id,
                    line,
                    col,
                    text,
                    trimmed_prefix: String::new(),
                    display_path: shorten_display_path(&path, &self.workspace_root),
                    severity: None,
                    valid: true,
                    immutable,
                }
            } else {
                let active_id = self.active_buffer;
                let (line_idx, col_idx) = self
                    .active()
                    .cursor_line_col(self.active().cursors.primary().head);
                match self.active().kind.clone() {
                    BufferKind::File(path) => {
                        let text = if line_idx < self.active().rope.len_lines() {
                            self.active()
                                .rope
                                .line(line_idx)
                                .to_string()
                                .trim_end_matches(['\r', '\n'])
                                .to_string()
                        } else {
                            String::new()
                        };
                        QuickfixEntry {
                            id: 0,
                            path: Some(path.clone()),
                            buffer_id: Some(active_id),
                            line: line_idx,
                            col: Some(col_idx),
                            text,
                            trimmed_prefix: String::new(),
                            display_path: shorten_display_path(&path, &self.workspace_root),
                            severity: None,
                            valid: true,
                            immutable: self.active().readonly,
                        }
                    }
                    BufferKind::Scratch(name) => {
                        let text = if line_idx < self.active().rope.len_lines() {
                            self.active()
                                .rope
                                .line(line_idx)
                                .to_string()
                                .trim_end_matches(['\r', '\n'])
                                .to_string()
                        } else {
                            String::new()
                        };
                        QuickfixEntry {
                            id: 0,
                            path: None,
                            buffer_id: Some(active_id),
                            line: line_idx,
                            col: Some(col_idx),
                            text,
                            trimmed_prefix: String::new(),
                            display_path: name,
                            severity: None,
                            valid: true,
                            immutable: self.active().readonly,
                        }
                    }
                    BufferKind::Linked => {
                        let Some(sec) = self
                            .linked_views
                            .get(&active_id)
                            .and_then(|st| st.section_at_line(line_idx))
                            .cloned()
                        else {
                            self.status_message = "Quickfix: no linked section under cursor".into();
                            return;
                        };
                        let local_line = line_idx.saturating_sub(sec.content_start_line());
                        let local_col = if line_idx == sec.header_line {
                            0
                        } else {
                            col_idx
                        };
                        let text_line = (sec.content_start_line() + local_line)
                            .min(self.active().rope.len_lines().saturating_sub(1));
                        let text = self
                            .active()
                            .rope
                            .line(text_line)
                            .to_string()
                            .trim_end_matches(['\r', '\n'])
                            .to_string();
                        QuickfixEntry {
                            id: 0,
                            path: sec.path.clone(),
                            buffer_id: sec.buffer_id,
                            line: local_line,
                            col: Some(local_col),
                            text,
                            trimmed_prefix: String::new(),
                            display_path: sec.display_path.clone(),
                            severity: None,
                            valid: true,
                            immutable: sec.readonly,
                        }
                    }
                    BufferKind::Oil(_) => {
                        if self.archive_views.contains_key(&active_id) {
                            self.status_message =
                                "Quickfix: cannot add archive entries directly".into();
                            return;
                        }
                        let buf_text = self.active().text();
                        let Some((path, _)) = self
                            .oil_views
                            .get(&active_id)
                            .and_then(|v| v.path_at_line(&buf_text, line_idx))
                        else {
                            self.status_message = "Quickfix: no file under cursor in oil".into();
                            return;
                        };
                        if !path.is_file() {
                            self.status_message =
                                format!("Quickfix: cannot add directory {}", path.display());
                            return;
                        }
                        let text = std::fs::read_to_string(&path)
                            .ok()
                            .and_then(|s| s.lines().next().map(ToString::to_string))
                            .unwrap_or_default();
                        QuickfixEntry {
                            id: 0,
                            path: Some(path.clone()),
                            buffer_id: None,
                            line: 0,
                            col: None,
                            text,
                            trimmed_prefix: String::new(),
                            display_path: shorten_display_path(&path, &self.workspace_root),
                            severity: None,
                            valid: true,
                            immutable: false,
                        }
                    }
                    other => {
                        self.status_message =
                            format!("Quickfix: cannot add from {}", other.display_name());
                        return;
                    }
                }
            };

            let display_loc = format!("{}:{}", entry.display_path, entry.line + 1);
            let trim_mode =
                TrimWhitespaceMode::parse(&self.config.quickfix.trim_leading_whitespace);
            match self
                .quickfix
                .add_entry(entry, &self.workspace_root, trim_mode)
            {
                Ok(_) => {
                    if self.quickfix_buffer.is_some() {
                        self.sync_quickfix_buffer();
                    }
                    self.sync_linked_with_quickfix();
                    self.status_message = format!(
                        "Quickfix: added {display_loc} ({} total)",
                        self.quickfix.len()
                    );
                }
                Err(_) => {
                    if self.quickfix_buffer.is_some() {
                        self.sync_quickfix_buffer();
                    }
                    self.status_message = format!("Quickfix: already contains {display_loc}");
                }
            }
        }

        /// Removes an entry from the quickfix list (`:qf remove[!]` / `<leader>Qr`) and syncs
        /// any open linked buffer (quickfix is the single source of truth).
        /// - Inside `BufferKind::Quickfix`: removes the focused entry under the cursor.
        /// - Inside `BufferKind::Linked`: removes all quickfix entries for the section under the
        ///   cursor (and removes that section from the linked buffer).
        /// - Outside both: removes the entry matching the current file/line (or `quickfix.current`).
        pub fn quickfix_remove(&mut self, force: bool) {
            if self.quickfix.is_empty() {
                self.status_message = "Quickfix list is empty".into();
                return;
            }
            let trim_mode =
                TrimWhitespaceMode::parse(&self.config.quickfix.trim_leading_whitespace);

            // Inside a linked buffer: remove the entire section under the cursor from quickfix
            // (which removes all quickfix entries belonging to that file and syncs the linked buffer).
            if matches!(self.active().kind, BufferKind::Linked) {
                let lid = self.active_buffer;
                let (cur_line, _) = self
                    .active()
                    .cursor_line_col(self.active().cursors.primary().head);
                let Some((sec_idx, sec)) = self.linked_views.get(&lid).and_then(|st| {
                    let idx = st.section_index_at_line(cur_line)?;
                    Some((idx, st.sections[idx].clone()))
                }) else {
                    self.status_message = "Quickfix: no linked section under cursor".into();
                    return;
                };
                if !force && sec.dirty && sec.buffer_id.is_none() {
                    self.status_message = format!(
                        "Quickfix: {} has unsaved changes in linked buffer (save with :w or use :qf remove!)",
                        sec.display_path
                    );
                    return;
                }

                let target = if let Some(ref p) = sec.path {
                    crate::features::linked::LinkedTarget::File(p.clone())
                } else if let Some(bid) = sec.buffer_id {
                    crate::features::linked::LinkedTarget::Buffer(bid)
                } else {
                    return;
                };

                let matching_indices: Vec<usize> = self
                    .quickfix
                    .entries
                    .iter()
                    .enumerate()
                    .filter_map(|(i, e)| {
                        let e_target = if let Some(ref p) = e.path {
                            let abs = if p.is_absolute() {
                                normalize_lexical_path(p)
                            } else {
                                self.resolve_user_path(p)
                            };
                            Some(crate::features::linked::LinkedTarget::File(abs))
                        } else {
                            e.buffer_id
                                .map(crate::features::linked::LinkedTarget::Buffer)
                        };
                        (e_target.as_ref() == Some(&target)).then_some(i)
                    })
                    .rev()
                    .collect();

                for idx in matching_indices {
                    self.quickfix.remove_entry(idx, trim_mode);
                }
                if self.quickfix_buffer.is_some() {
                    self.sync_quickfix_buffer();
                }
                self.sync_linked_with_quickfix();

                if self.linked_buffer == Some(lid)
                    && self.active_buffer == lid
                    && let Some(st) = self.linked_views.get(&lid)
                    && !st.sections.is_empty()
                {
                    let next_sec = sec_idx.min(st.sections.len() - 1);
                    let target_line = st.sections[next_sec].content_start_line();
                    self.jump_to_line_col(target_line, Some(0));
                }

                if self.linked_buffer.is_none() {
                    self.status_message = format!(
                        "Quickfix: removed {} (linked buffer closed)",
                        sec.display_path
                    );
                } else {
                    self.status_message = format!(
                        "Quickfix: removed {} ({} entries left)",
                        sec.display_path,
                        self.quickfix.len()
                    );
                }
                return;
            }

            let target_idx = if matches!(self.active().kind, BufferKind::Quickfix) {
                self.quickfix_cursor_index()
            } else {
                let active_id = self.active_buffer;
                let (cur_line, _) = self
                    .active()
                    .cursor_line_col(self.active().cursors.primary().head);
                let cur_target = match &self.active().kind {
                    BufferKind::File(p) => Some(QuickfixTarget::File(p.clone())),
                    BufferKind::Scratch(_) => Some(QuickfixTarget::Buffer(active_id)),
                    _ => None,
                };

                if let Some(tgt) = cur_target {
                    self.quickfix
                        .entries
                        .iter()
                        .position(|e| e.target().as_ref() == Some(&tgt) && e.line == cur_line)
                        .or_else(|| {
                            self.quickfix.current.filter(|&i| {
                                self.quickfix
                                    .entries
                                    .get(i)
                                    .and_then(QuickfixEntry::target)
                                    .as_ref()
                                    == Some(&tgt)
                            })
                        })
                        .or_else(|| {
                            self.quickfix
                                .entries
                                .iter()
                                .position(|e| e.target().as_ref() == Some(&tgt))
                        })
                        .or(self.quickfix.current)
                } else {
                    self.quickfix.current
                }
            };

            let Some(idx) = target_idx else {
                self.status_message = "Quickfix: no entry selected to remove".into();
                return;
            };

            // Guard: if removing this entry removes the last quickfix reference to a file that has
            // unsaved disk-only changes in the linked buffer, refuse unless `force` (`!`).
            if !force && let Some(entry) = self.quickfix.entries.get(idx) {
                let linked_tgt = if let Some(ref p) = entry.path {
                    let abs = if p.is_absolute() {
                        normalize_lexical_path(p)
                    } else {
                        self.resolve_user_path(p)
                    };
                    Some(crate::features::linked::LinkedTarget::File(abs))
                } else {
                    entry
                        .buffer_id
                        .map(crate::features::linked::LinkedTarget::Buffer)
                };
                if let Some(ref lt) = linked_tgt {
                    let remaining_for_target = self
                        .quickfix
                        .entries
                        .iter()
                        .enumerate()
                        .filter(|&(i, e)| {
                            if i == idx {
                                return false;
                            }
                            let et = if let Some(ref p) = e.path {
                                let abs = if p.is_absolute() {
                                    normalize_lexical_path(p)
                                } else {
                                    self.resolve_user_path(p)
                                };
                                Some(crate::features::linked::LinkedTarget::File(abs))
                            } else {
                                e.buffer_id
                                    .map(crate::features::linked::LinkedTarget::Buffer)
                            };
                            et.as_ref() == Some(lt)
                        })
                        .count();
                    if remaining_for_target == 0
                        && let Some(dirty_name) = self.linked_target_has_unsaved_disk_only(lt)
                    {
                        self.status_message = format!(
                            "Quickfix: {dirty_name} has unsaved changes in linked buffer (save with :w or use :qf remove!)"
                        );
                        return;
                    }
                }
            }

            if let Some(removed) = self.quickfix.remove_entry(idx, trim_mode) {
                if self.quickfix_buffer.is_some() {
                    self.sync_quickfix_buffer();
                }
                self.sync_linked_with_quickfix();
                self.status_message = format!(
                    "Quickfix: removed {}:{} ({} left)",
                    removed.display_path,
                    removed.line + 1,
                    self.quickfix.len()
                );
            }
        }

        /// Steps to the next (`forward = true`, `:qnext` / `]q`) or previous (`:qprev` / `[q`) entry.
        pub async fn quickfix_step(&mut self, forward: bool) {
            let next = if forward {
                self.quickfix.next_entry().map(|(i, _)| i)
            } else {
                self.quickfix.prev_entry().map(|(i, _)| i)
            };
            let Some(idx) = next else {
                self.status_message = "Quickfix list is empty".into();
                return;
            };
            self.quickfix_jump_to_index(idx).await;
        }

        /// Jumps to the quickfix entry under the cursor in the quickfix buffer (`<CR>`).
        pub async fn quickfix_jump_at_cursor(&mut self) {
            if let Some(i) = self.quickfix_cursor_index() {
                self.quickfix_jump_to_index(i).await;
            }
        }

        pub(crate) async fn quickfix_jump_to_index(&mut self, idx: usize) {
            let Some(entry) = self.quickfix.entries.get(idx).cloned() else {
                return;
            };
            self.quickfix.current = Some(idx);

            // Keep quickfix buffer cursor in sync with the active entry.
            if let Some(qf_bid) = self.quickfix_buffer
                && let Some(qf_buf) = self.buffers.get_mut(&qf_bid)
                && idx < qf_buf.rope.len_lines()
            {
                let ch =
                    qf_buf.rope.line_to_char(idx) + Self::oil_line_prefix_len(&qf_buf.rope, idx);
                qf_buf.cursors = CursorSet::single(Cursor::point(ch.min(qf_buf.rope.len_chars())));
            }

            // If currently focused in the quickfix window, focus a non-quickfix window first
            // so the quickfix split stays open at the bottom while the target opens above it.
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

            self.record_current_jump();
            if let Some(bid) = entry.buffer_id
                && self.buffers.contains_key(&bid)
            {
                self.switch_buffer(bid);
            } else if let Some(path) = &entry.path {
                if let Err(e) = self.open_path(path).await {
                    self.set_status_error(format!(
                        "Quickfix: failed to open {}: {e}",
                        path.display()
                    ));
                    return;
                }
            } else {
                self.status_message = "Quickfix: entry has no file or buffer target".into();
                return;
            }

            let buf = self.active_mut();
            let max_line = buf.line_count().saturating_sub(1);
            let target_line = entry.line.min(max_line);
            let pos = motion::line_start_char(&buf.rope, target_line) + entry.col.unwrap_or(0);
            let clamped = pos.min(buf.rope.len_chars());
            buf.cursors = CursorSet::single(Cursor::point(clamped));
            self.status_message = format!(
                "Quickfix [{}/{}]: {}:{}",
                idx + 1,
                self.quickfix.len(),
                entry.display_path,
                entry.line + 1
            );
        }

        /// Exports the quickfix list in `<filepath>:<line>[:<col>]` format (`:qexport` / `<leader>Qs`).
        pub fn export_quickfix(&mut self, path_arg: Option<&str>) {
            let content = match self.quickfix.export_string(&self.workspace_root) {
                Ok(s) => s,
                Err(e) => {
                    self.status_message = e.to_string();
                    return;
                }
            };
            let raw = path_arg
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(self.config.quickfix.export_path.as_str());
            let target = {
                let p = PathBuf::from(raw);
                if p.is_absolute() {
                    p
                } else {
                    self.workspace_root.join(p)
                }
            };
            if let Some(parent) = target.parent()
                && !parent.as_os_str().is_empty()
            {
                let _ = std::fs::create_dir_all(parent);
            }
            match std::fs::write(&target, content) {
                Ok(()) => {
                    let disp = shorten_display_path(&target, &self.workspace_root);
                    self.status_message = format!(
                        "Quickfix: exported {} entries to {disp}",
                        self.quickfix.len()
                    );
                }
                Err(e) => {
                    self.set_status_error(format!("Quickfix export failed: {e}"));
                }
            }
        }

        /// Imports a quickfix list from `<filepath>:<line>[:<col>]` format (`:qimport` / `<leader>Ql`).
        pub fn import_quickfix(&mut self, path_arg: Option<&str>) {
            let raw = path_arg
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(self.config.quickfix.export_path.as_str());
            let target = {
                let p = PathBuf::from(raw);
                if p.is_absolute() {
                    p
                } else {
                    self.workspace_root.join(p)
                }
            };
            let content = match std::fs::read_to_string(&target) {
                Ok(s) => s,
                Err(e) => {
                    self.set_status_error(format!("Quickfix import failed: {e}"));
                    return;
                }
            };
            let items = match QuickfixList::parse_import_str(&content, &self.workspace_root) {
                Ok(v) => v,
                Err(e) => {
                    self.status_message = e.to_string();
                    return;
                }
            };

            let mut file_cache: HashMap<PathBuf, Vec<String>> = HashMap::new();
            let mut entries = Vec::with_capacity(items.len());
            for item in items {
                // Prefer open buffer text if the file is already loaded.
                let open_match = self.buffers.iter().find_map(|(&bid, b)| {
                    let p = b.kind.file_path()?;
                    if p == item.path {
                        let line_text = if item.line < b.rope.len_lines() {
                            b.rope
                                .line(item.line)
                                .to_string()
                                .trim_end_matches(['\r', '\n'])
                                .to_string()
                        } else {
                            String::new()
                        };
                        Some((bid, b.readonly, line_text))
                    } else {
                        None
                    }
                });

                let (buffer_id, immutable, text) = if let Some((bid, ro, txt)) = open_match {
                    (Some(bid), ro, txt)
                } else {
                    let lines = file_cache.entry(item.path.clone()).or_insert_with(|| {
                        std::fs::read_to_string(&item.path)
                            .map(|s| s.lines().map(ToString::to_string).collect())
                            .unwrap_or_default()
                    });
                    let txt = lines.get(item.line).cloned().unwrap_or_default();
                    (None, false, txt)
                };

                let display_path = shorten_display_path(&item.path, &self.workspace_root);
                entries.push(QuickfixEntry {
                    id: 0,
                    path: Some(item.path),
                    buffer_id,
                    line: item.line,
                    col: item.col,
                    text,
                    trimmed_prefix: String::new(),
                    display_path,
                    severity: None,
                    valid: true,
                    immutable,
                });
            }

            let count = entries.len();
            self.set_quickfix_entries(entries);
            self.open_quickfix();
            let disp = shorten_display_path(&target, &self.workspace_root);
            self.status_message = format!("Quickfix: imported {count} entries from {disp}");
        }

        /// Applies edits made in the magic quickfix buffer back to the backing files/buffers (`:w`).
        pub fn save_quickfix_buffer(&mut self) {
            if !self.quickfix.is_editable() {
                self.status_message = "Quickfix: buffer is immutable".into();
                return;
            }
            let buf_text = self.active().text();
            let plan = match self.quickfix.plan_edits(&buf_text) {
                Ok(p) => p,
                Err(e) => {
                    self.status_message = e.to_string();
                    return;
                }
            };

            let autosave = self.config.quickfix.autosave.trim().to_ascii_lowercase();
            let mut by_target: HashMap<QuickfixTarget, Vec<(usize, String, String)>> =
                HashMap::new();
            for edit in plan.edits {
                by_target.entry(edit.target).or_default().push((
                    edit.line,
                    edit.expected_old,
                    edit.new_text,
                ));
            }

            let mut applied_edits = 0usize;
            let mut touched_targets = 0usize;
            let mut errors: Vec<String> = Vec::new();

            for (target, mut line_edits) in by_target {
                line_edits.sort_by_key(|(l, _, _)| *l);
                match target {
                    QuickfixTarget::Buffer(bid) => {
                        if let Some(buf) = self.buffers.get_mut(&bid) {
                            if buf.readonly || buf.kind.is_special() {
                                errors.push(format!("{} is immutable", buf.kind.display_name()));
                                continue;
                            }
                            let mut changes = Vec::new();
                            for (line_idx, _old, new_text) in &line_edits {
                                if *line_idx >= buf.rope.len_lines() {
                                    continue;
                                }
                                let start = buf.rope.line_to_char(*line_idx);
                                let slice = buf.rope.line(*line_idx);
                                let raw_len = slice.len_chars();
                                let nl_len = if raw_len >= 2
                                    && slice.char(raw_len - 2) == '\r'
                                    && slice.char(raw_len - 1) == '\n'
                                {
                                    2
                                } else if raw_len >= 1
                                    && matches!(slice.char(raw_len - 1), '\n' | '\r')
                                {
                                    1
                                } else {
                                    0
                                };
                                let end = start + raw_len - nl_len;
                                changes.push(Change::new(start, end, new_text.clone()));
                            }
                            if !changes.is_empty() {
                                let tx = Transaction::from_changes(changes);
                                buf.apply_transaction(tx, "quickfix edit", Assoc::After);
                                applied_edits += line_edits.len();
                                touched_targets += 1;
                                self.resync_buffer_after_undo(bid);
                            }
                        }
                    }
                    QuickfixTarget::File(path) => {
                        let open_bid = self.buffers.iter().find_map(|(&bid, b)| {
                            (b.kind.file_path() == Some(path.as_path())).then_some(bid)
                        });
                        if let Some(bid) = open_bid {
                            let was_dirty = self.buffers[&bid].dirty;
                            let is_ro = self.buffers[&bid].readonly;
                            if is_ro {
                                errors.push(format!("{} is read-only", path.display()));
                                continue;
                            }
                            let mut changes = Vec::new();
                            if let Some(buf) = self.buffers.get(&bid) {
                                for (line_idx, _old, new_text) in &line_edits {
                                    if *line_idx >= buf.rope.len_lines() {
                                        continue;
                                    }
                                    let start = buf.rope.line_to_char(*line_idx);
                                    let slice = buf.rope.line(*line_idx);
                                    let raw_len = slice.len_chars();
                                    let nl_len = if raw_len >= 2
                                        && slice.char(raw_len - 2) == '\r'
                                        && slice.char(raw_len - 1) == '\n'
                                    {
                                        2
                                    } else if raw_len >= 1
                                        && matches!(slice.char(raw_len - 1), '\n' | '\r')
                                    {
                                        1
                                    } else {
                                        0
                                    };
                                    let end = start + raw_len - nl_len;
                                    changes.push(Change::new(start, end, new_text.clone()));
                                }
                            }
                            if !changes.is_empty() {
                                let tx = Transaction::from_changes(changes);
                                if let Some(buf) = self.buffers.get_mut(&bid) {
                                    buf.apply_transaction(tx, "quickfix edit", Assoc::After);
                                }
                                self.resync_buffer_after_undo(bid);
                                applied_edits += line_edits.len();
                                touched_targets += 1;
                                let should_save = autosave == "always"
                                    || autosave == "true"
                                    || (autosave == "unmodified" && !was_dirty);
                                if should_save && let Some(buf) = self.buffers.get_mut(&bid) {
                                    let content = buf.text();
                                    if std::fs::write(&path, &content).is_ok() {
                                        buf.dirty = false;
                                        if let Ok(meta) = std::fs::metadata(&path)
                                            && let Ok(m) = meta.modified()
                                        {
                                            self.buffer_mtimes.insert(bid, m);
                                        }
                                    }
                                }
                            }
                        } else {
                            let raw = match std::fs::read_to_string(&path) {
                                Ok(s) => s,
                                Err(e) => {
                                    errors.push(format!("{}: {e}", path.display()));
                                    continue;
                                }
                            };
                            let crlf = raw.contains("\r\n");
                            let trailing_nl = raw.ends_with('\n');
                            let mut lines: Vec<String> = raw
                                .split('\n')
                                .map(|l| l.trim_end_matches('\r').to_string())
                                .collect();
                            if trailing_nl && lines.last().is_some_and(|l| l.is_empty()) {
                                lines.pop();
                            }
                            let mut file_applied = 0usize;
                            for (line_idx, expected_old, new_text) in &line_edits {
                                if let Some(slot) = lines.get_mut(*line_idx) {
                                    if *slot != *expected_old
                                        && slot.trim_start() != expected_old.trim_start()
                                    {
                                        errors.push(format!(
                                            "{}:{}: source changed on disk",
                                            path.display(),
                                            line_idx + 1
                                        ));
                                        continue;
                                    }
                                    *slot = new_text.clone();
                                    file_applied += 1;
                                }
                            }
                            if file_applied > 0 {
                                let sep = if crlf { "\r\n" } else { "\n" };
                                let mut out = lines.join(sep);
                                if trailing_nl {
                                    out.push_str(sep);
                                }
                                match std::fs::write(&path, out) {
                                    Ok(()) => {
                                        applied_edits += file_applied;
                                        touched_targets += 1;
                                    }
                                    Err(e) => errors.push(format!("{}: {e}", path.display())),
                                }
                            }
                        }
                    }
                }
            }

            // Update quickfix list with kept/updated entries and refresh buffer.
            let trim_mode =
                TrimWhitespaceMode::parse(&self.config.quickfix.trim_leading_whitespace);
            let prev_cur = self.quickfix.current;
            self.quickfix
                .set_entries(plan.kept_entries, &self.workspace_root, trim_mode);
            if let Some(c) = prev_cur
                && !self.quickfix.is_empty()
            {
                self.quickfix.current = Some(c.min(self.quickfix.len() - 1));
            }
            self.sync_quickfix_buffer();
            self.sync_linked_with_quickfix();

            if !errors.is_empty() {
                self.status_message = format!(
                    "Quickfix: applied {applied_edits} change(s), {} error(s): {}",
                    errors.len(),
                    errors[0]
                );
            } else if applied_edits > 0 {
                self.status_message = format!(
                    "Quickfix: applied {applied_edits} change(s) in {touched_targets} file(s)"
                );
            } else {
                self.status_message =
                    format!("Quickfix: updated ({} entries)", self.quickfix.len());
            }
        }

        /// Computes Tree-sitter syntax highlights for visible lines of the quickfix buffer.
        pub(crate) fn refresh_quickfix_highlights(
            &mut self,
            buf_id: BufferId,
            start_line: usize,
            end_line: usize,
        ) {
            let Some(buf) = self.buffers.get(&buf_id) else {
                return;
            };
            let total = buf.rope.len_lines();
            let clamped_end = end_line.min(total);
            if start_line >= clamped_end {
                if let Some(b) = self.buffers.get_mut(&buf_id) {
                    b.highlights.clear();
                }
                return;
            }

            let by_id: HashMap<usize, &QuickfixEntry> =
                self.quickfix.entries.iter().map(|e| (e.id, e)).collect();

            // Collect `(lang, buf_code_start_byte, code_text)` per visible line.
            let mut by_lang: HashMap<&'static str, Vec<(usize, String)>> = HashMap::new();
            for line_idx in start_line..clamped_end {
                let line_start_byte = buf.rope.line_to_byte(line_idx);
                let line_str = buf.rope.line(line_idx).to_string();
                let trimmed = line_str.trim_end_matches(['\r', '\n']);
                let Some((id, prefix_bytes)) = parse_concealed_id(trimmed) else {
                    continue;
                };
                let Some(entry) = by_id.get(&id) else {
                    continue;
                };
                let lang = entry
                    .path
                    .as_deref()
                    .and_then(vee_core::buffer::detect_language_from_path)
                    .or_else(|| {
                        entry.buffer_id.and_then(|bid| {
                            self.buffers
                                .get(&bid)
                                .and_then(|b| b.kind.file_path())
                                .and_then(vee_core::buffer::detect_language_from_path)
                        })
                    });
                let Some(lang) = lang else {
                    continue;
                };
                let code = &trimmed[prefix_bytes..];
                if code.is_empty() {
                    continue;
                }
                by_lang
                    .entry(lang)
                    .or_default()
                    .push((line_start_byte + prefix_bytes, code.to_string()));
            }

            let mut spans: Vec<HighlightSpan> = Vec::new();
            for (lang, items) in by_lang {
                let mut combined = String::new();
                let mut ranges: Vec<(usize, usize, usize)> = Vec::with_capacity(items.len());
                for (buf_offset, code) in &items {
                    if !combined.is_empty() {
                        combined.push('\n');
                    }
                    let s = combined.len();
                    combined.push_str(code);
                    let e = combined.len();
                    ranges.push((*buf_offset, s, e));
                }
                if combined.is_empty() {
                    continue;
                }
                let rope = ropey::Rope::from_str(&combined);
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
                st.parse_full(&rope);
                let batch_spans =
                    st.highlights_in_range(&rope, &self.syntax_registry, 0..combined.len());
                let mut r_idx = 0usize;
                for sp in batch_spans {
                    while r_idx < ranges.len() && ranges[r_idx].2 <= sp.start_byte {
                        r_idx += 1;
                    }
                    if r_idx >= ranges.len() {
                        break;
                    }
                    let (buf_offset, s, e) = ranges[r_idx];
                    if sp.end_byte <= s {
                        continue;
                    }
                    let rel_start = sp.start_byte.saturating_sub(s);
                    let rel_end = sp.end_byte.min(e).saturating_sub(s);
                    if rel_start < rel_end {
                        spans.push(HighlightSpan {
                            start_byte: buf_offset + rel_start,
                            end_byte: buf_offset + rel_end,
                            capture: sp.capture,
                        });
                    }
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

    fn make_file_entry(path: &str, line: usize, col: Option<usize>, text: &str) -> QuickfixEntry {
        QuickfixEntry {
            id: 0,
            path: Some(PathBuf::from(path)),
            buffer_id: None,
            line,
            col,
            text: text.to_string(),
            trimmed_prefix: String::new(),
            display_path: String::new(),
            severity: None,
            valid: true,
            immutable: false,
        }
    }

    #[test]
    fn truncate_filename_left_matches_quicker_layout() {
        assert_eq!(
            truncate_filename_left("lua/configs/options.lua", 30),
            "lua/configs/options.lua"
        );
        assert_eq!(
            truncate_filename_left("xx/lua/plugins/core/conform.lua", 30),
            "..lua/plugins/core/conform.lua"
        );
        assert_eq!(
            truncate_filename_left("a/b/lua/plugins/menus/quicker.lua", 30),
            "..ua/plugins/menus/quicker.lua"
        );
    }

    #[test]
    fn export_and_import_round_trip_with_optional_col() {
        let root = PathBuf::from("/workspace");
        let mut qf = QuickfixList::default();
        qf.set_entries(
            vec![
                make_file_entry("/workspace/src/main.rs", 17, None, "fn main() {}"),
                make_file_entry("/workspace/src/lib.rs", 41, Some(4), "    let x = 1;"),
            ],
            &root,
            TrimWhitespaceMode::Common,
        );
        assert!(qf.can_export());
        let exported = qf.export_string(&root).unwrap();
        assert_eq!(exported, "src/main.rs:18\nsrc/lib.rs:42:5\n");

        let parsed = QuickfixList::parse_import_str(&exported, &root).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].path, root.join("src/main.rs"));
        assert_eq!(parsed[0].line, 17);
        assert_eq!(parsed[0].col, None);
        assert_eq!(parsed[1].path, root.join("src/lib.rs"));
        assert_eq!(parsed[1].line, 41);
        assert_eq!(parsed[1].col, Some(4));
    }

    #[test]
    fn import_handles_windows_drive_paths() {
        let root = PathBuf::from(r"C:\proj");
        let content = "C:\\proj\\src\\main.rs:10:3\nC:/proj/src/lib.rs:25\n";
        let parsed = QuickfixList::parse_import_str(content, &root).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].path, PathBuf::from(r"C:\proj\src\main.rs"));
        assert_eq!(parsed[0].line, 9);
        assert_eq!(parsed[0].col, Some(2));
        assert_eq!(parsed[1].path, PathBuf::from("C:/proj/src/lib.rs"));
        assert_eq!(parsed[1].line, 24);
        assert_eq!(parsed[1].col, None);
    }

    #[test]
    fn cannot_export_when_temp_buffer_entry_present() {
        let root = PathBuf::from("/workspace");
        let mut qf = QuickfixList::default();
        let mut scratch = make_file_entry("", 0, None, "temp line");
        scratch.path = None;
        scratch.buffer_id = Some(BufferId(7));
        scratch.display_path = "[Scratch]".to_string();
        qf.set_entries(
            vec![
                make_file_entry("/workspace/a.rs", 0, None, "let a = 1;"),
                scratch,
            ],
            &root,
            TrimWhitespaceMode::Common,
        );
        assert!(!qf.can_export());
        assert!(qf.export_string(&root).is_err());
    }

    #[test]
    fn immutable_entry_makes_whole_quickfix_immutable() {
        let root = PathBuf::from("/workspace");
        let mut qf = QuickfixList::default();
        let mut imm = make_file_entry("/workspace/b.rs", 2, None, "readonly");
        imm.immutable = true;
        qf.set_entries(
            vec![make_file_entry("/workspace/a.rs", 0, None, "editable"), imm],
            &root,
            TrimWhitespaceMode::Common,
        );
        assert!(!qf.is_editable());
        assert!(qf.plan_edits(&qf.render_buffer_text()).is_err());
    }

    #[test]
    fn magic_edit_plan_restores_common_whitespace_and_handles_deletions() {
        let root = PathBuf::from("/workspace");
        let mut qf = QuickfixList::default();
        qf.set_entries(
            vec![
                make_file_entry("/workspace/a.rs", 10, None, "    let alpha = 1;"),
                make_file_entry("/workspace/a.rs", 20, None, "        let beta = 2;"),
                make_file_entry("/workspace/a.rs", 30, None, "    let gamma = 3;"),
            ],
            &root,
            TrimWhitespaceMode::Common,
        );
        let rendered = qf.render_buffer_text();
        assert_eq!(
            rendered,
            "/001 let alpha = 1;\n/002     let beta = 2;\n/003 let gamma = 3;"
        );

        // Edit line 1, delete line 2, leave line 3 unchanged
        let edited = "/001 let alpha = 42;\n/003 let gamma = 3;";
        let plan = qf.plan_edits(edited).unwrap();
        assert_eq!(plan.kept_entries.len(), 2);
        assert_eq!(plan.edits.len(), 1);
        assert_eq!(plan.edits[0].line, 10);
        assert_eq!(plan.edits[0].expected_old, "    let alpha = 1;");
        assert_eq!(plan.edits[0].new_text, "    let alpha = 42;");
    }
}
