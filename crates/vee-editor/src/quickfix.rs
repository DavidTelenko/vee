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
