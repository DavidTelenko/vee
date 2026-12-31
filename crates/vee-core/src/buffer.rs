use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use ropey::Rope;
use serde::{Deserialize, Serialize};

use crate::selection::{Cursor, CursorSet};
use crate::transaction::{Assoc, ByteEdit, Transaction};
use crate::undotree::UndoTree;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BufferId(pub usize);

/// ASCII Record Separator (`0x1E`) prefixing protected section header lines in `BufferKind::Linked`.
pub const LINKED_HEADER_SENTINEL: char = '\u{1e}';

/// Parses a linked-buffer header sentinel line (`\u{1e}<digits>`), returning its 1-based section ID.
pub fn parse_linked_header_line(line: &str) -> Option<usize> {
    let trimmed = line.trim_end_matches(['\r', '\n']);
    let rest = trimmed.strip_prefix(LINKED_HEADER_SENTINEL)?;
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    rest.parse::<usize>().ok()
}

/// Unified buffer classification ("Everything is a buffer").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BufferKind {
    File(PathBuf),
    Image(PathBuf),
    Oil(PathBuf),
    GitStatus(PathBuf),
    GitDiff {
        title: String,
        repo_root: PathBuf,
    },
    GitOutput {
        title: String,
        repo_root: PathBuf,
    },
    GitBlame {
        path: PathBuf,
        repo_root: PathBuf,
        rev: Option<String>,
    },
    GitLog {
        repo_root: PathBuf,
    },
    GitObject {
        spec: String,
        repo_root: PathBuf,
    },
    GitGrep {
        query: String,
        repo_root: PathBuf,
    },
    UndoTree {
        target: BufferId,
    },
    FinderPrompt,
    FinderResults,
    FinderPreview,
    CommandWindow,
    Quickfix,
    Linked,
    Scratch(String),
}

/// Classification of non-regular (special) buffer types that carry dedicated
/// traits and contextual keymap overlays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SpecialBufferType {
    Oil,
    Image,
    UndoTree,
    GitStatus,
    GitDiff,
    GitOutput,
    GitBlame,
    GitLog,
    GitObject,
    GitGrep,
    Finder,
    CommandWindow,
    Quickfix,
    Linked,
}

/// Behavioral traits describing how a buffer integrates with editing, saving,
/// and reloading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BufferTraits {
    /// Whether text edits are permitted by default.
    pub modifiable: bool,
    /// Whether the buffer appears in normal buffer lists/history.
    pub listed: bool,
    /// Whether `:e!` / reload can refresh this buffer.
    pub reloadable: bool,
    /// Whether automatic background saving applies to this buffer.
    pub auto_save: bool,
}

impl BufferKind {
    pub fn special_type(&self) -> Option<SpecialBufferType> {
        match self {
            BufferKind::File(_) | BufferKind::Scratch(_) => None,
            BufferKind::Image(_) => Some(SpecialBufferType::Image),
            BufferKind::Oil(_) => Some(SpecialBufferType::Oil),
            BufferKind::UndoTree { .. } => Some(SpecialBufferType::UndoTree),
            BufferKind::GitStatus(_) => Some(SpecialBufferType::GitStatus),
            BufferKind::GitDiff { .. } => Some(SpecialBufferType::GitDiff),
            BufferKind::GitOutput { .. } => Some(SpecialBufferType::GitOutput),
            BufferKind::GitBlame { .. } => Some(SpecialBufferType::GitBlame),
            BufferKind::GitLog { .. } => Some(SpecialBufferType::GitLog),
            BufferKind::GitObject { .. } => Some(SpecialBufferType::GitObject),
            BufferKind::GitGrep { .. } => Some(SpecialBufferType::GitGrep),
            BufferKind::FinderPrompt | BufferKind::FinderResults | BufferKind::FinderPreview => {
                Some(SpecialBufferType::Finder)
            }
            BufferKind::CommandWindow => Some(SpecialBufferType::CommandWindow),
            BufferKind::Quickfix => Some(SpecialBufferType::Quickfix),
            BufferKind::Linked => Some(SpecialBufferType::Linked),
        }
    }

    pub fn is_special(&self) -> bool {
        self.special_type().is_some()
    }

    pub fn traits(&self) -> BufferTraits {
        match self {
            BufferKind::File(_) => BufferTraits {
                modifiable: true,
                listed: true,
                reloadable: true,
                auto_save: true,
            },
            BufferKind::Image(_) => BufferTraits {
                modifiable: false,
                listed: true,
                reloadable: true,
                auto_save: false,
            },
            BufferKind::Scratch(_) => BufferTraits {
                modifiable: true,
                listed: true,
                reloadable: false,
                auto_save: false,
            },
            BufferKind::Oil(_) => BufferTraits {
                modifiable: true,
                listed: true,
                reloadable: true,
                auto_save: false,
            },
            BufferKind::GitOutput { .. } => BufferTraits {
                modifiable: false,
                listed: false,
                reloadable: false,
                auto_save: false,
            },
            BufferKind::GitStatus(_)
            | BufferKind::GitDiff { .. }
            | BufferKind::GitBlame { .. }
            | BufferKind::GitLog { .. }
            | BufferKind::GitObject { .. }
            | BufferKind::GitGrep { .. } => BufferTraits {
                modifiable: false,
                listed: true,
                reloadable: true,
                auto_save: false,
            },
            BufferKind::UndoTree { .. } => BufferTraits {
                modifiable: false,
                listed: false,
                reloadable: false,
                auto_save: false,
            },
            BufferKind::FinderPrompt | BufferKind::FinderResults | BufferKind::FinderPreview => {
                BufferTraits {
                    modifiable: false,
                    listed: false,
                    reloadable: false,
                    auto_save: false,
                }
            }
            BufferKind::CommandWindow => BufferTraits {
                modifiable: true,
                listed: false,
                reloadable: false,
                auto_save: false,
            },
            BufferKind::Quickfix => BufferTraits {
                modifiable: true,
                listed: false,
                reloadable: true,
                auto_save: false,
            },
            BufferKind::Linked => BufferTraits {
                modifiable: true,
                listed: true,
                reloadable: true,
                auto_save: false,
            },
        }
    }

    pub fn display_name(&self) -> String {
        match self {
            BufferKind::File(p) | BufferKind::Image(p) => p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.to_string_lossy().into_owned()),
            BufferKind::Oil(p) => format!("oil://{}", crate::path::display_path(p)),
            BufferKind::GitStatus(_) => "fugitive://status".to_string(),
            BufferKind::GitDiff { title, .. } => format!("fugitive://diff/{title}"),
            BufferKind::GitOutput { title, .. } => format!("fugitive://output/{title}"),
            BufferKind::GitBlame { path, rev, .. } => match rev {
                Some(r) => format!("fugitive://blame/{r}:{}", crate::path::display_path(path)),
                None => format!("fugitive://blame/{}", crate::path::display_path(path)),
            },
            BufferKind::GitLog { .. } => "fugitive://log".to_string(),
            BufferKind::GitObject { spec, .. } => format!("fugitive://{spec}"),
            BufferKind::GitGrep { query, .. } => format!("fugitive://grep/{query}"),
            BufferKind::UndoTree { target } => format!("undotree://buf-{}", target.0),
            BufferKind::FinderPrompt => "finder://prompt".to_string(),
            BufferKind::FinderResults => "finder://results".to_string(),
            BufferKind::FinderPreview => "finder://preview".to_string(),
            BufferKind::CommandWindow => "[Command Line]".to_string(),
            BufferKind::Quickfix => "[Quickfix]".to_string(),
            BufferKind::Linked => "[Linked]".to_string(),
            BufferKind::Scratch(name) => name.clone(),
        }
    }

    pub fn file_path(&self) -> Option<&Path> {
        match self {
            BufferKind::File(p) => Some(p.as_path()),
            _ => None,
        }
    }

    /// Returns the underlying on-disk file path for both text files and image buffers.
    pub fn disk_path(&self) -> Option<&Path> {
        match self {
            BufferKind::File(p) | BufferKind::Image(p) => Some(p.as_path()),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DiagnosticSeverity {
    Error,
    Warning,
    Info,
    Hint,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub line: usize,
    pub col: usize,
    pub end_line: usize,
    pub end_col: usize,
    pub severity: DiagnosticSeverity,
    pub message: String,
    pub source: Option<String>,
    pub code: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitSignKind {
    Added,
    Modified,
    Deleted,
    TopDeleted,
    ChangeDelete,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HighlightSpan {
    pub start_byte: usize,
    pub end_byte: usize,
    pub capture: Cow<'static, str>,
}

/// Full-line diff background classification for GitHub-style diff rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLineKind {
    /// Added line (`+...`): subtle green alpha-tinted full-line background.
    Added,
    /// Deleted line (`-...`): subtle red alpha-tinted full-line background.
    Deleted,
    /// Hunk header line (`@@ ... @@`): subtle blue/aqua alpha-tinted full-line background.
    HunkHeader,
}

/// Intraline byte range carrying stronger diff emphasis background tint
/// (changed words/substrings inside paired `-` / `+` diff lines) while
/// preserving Tree-sitter syntax foreground colors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiffEmphasisSpan {
    pub start_byte: usize,
    pub end_byte: usize,
    pub kind: DiffLineKind,
}

/// A resolved color span from LSP `textDocument/documentColor` (0-based char columns).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocumentColor {
    pub line: usize,
    pub col: usize,
    pub end_line: usize,
    pub end_col: usize,
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

/// The central unified buffer structure.
#[derive(Debug, Clone)]
pub struct Buffer {
    pub id: BufferId,
    pub kind: BufferKind,
    pub rope: Rope,
    pub cursors: CursorSet,
    pub undo_tree: UndoTree,
    pub dirty: bool,
    pub readonly: bool,
    pub version: u64,
    pub language: Option<String>,
    pub diagnostics: Vec<Diagnostic>,
    pub document_colors: Vec<DocumentColor>,
    pub git_signs: HashMap<usize, GitSignKind>,
    pub highlights: Vec<HighlightSpan>,
    /// Per-line full-width diff background tint (0-based line index -> `DiffLineKind`).
    pub diff_lines: HashMap<usize, DiffLineKind>,
    /// Sorted, non-overlapping byte ranges for stronger intraline diff emphasis.
    pub diff_emphasis: Vec<DiffEmphasisSpan>,
    pub scroll_line: usize,
    pub scroll_sub_row: usize,
    pub scroll_col: usize,
    /// Closed folds as sorted, non-overlapping inclusive `(start_line, end_line)` pairs
    /// (`start_line < end_line`). Lines `start_line + 1..=end_line` are hidden when rendering.
    pub folded_ranges: Vec<(usize, usize)>,
}

impl Buffer {
    pub fn new(id: BufferId, kind: BufferKind, text: &str) -> Self {
        let language = kind
            .file_path()
            .and_then(detect_language_from_path)
            .map(String::from);
        let readonly = !kind.traits().modifiable;
        Self {
            id,
            kind,
            rope: Rope::from_str(text),
            cursors: CursorSet::single(Cursor::point(0)),
            undo_tree: UndoTree::new(),
            dirty: false,
            readonly,
            version: 0,
            language,
            diagnostics: Vec::new(),
            document_colors: Vec::new(),
            git_signs: HashMap::new(),
            highlights: Vec::new(),
            diff_lines: HashMap::new(),
            diff_emphasis: Vec::new(),
            scroll_line: 0,
            scroll_sub_row: 0,
            scroll_col: 0,
            folded_ranges: Vec::new(),
        }
    }

    /// Returns `true` if `line` is hidden inside a closed fold (`start_line < line <= end_line`).
    #[inline]
    pub fn is_line_hidden_by_fold(&self, line: usize) -> bool {
        self.folded_ranges
            .iter()
            .any(|&(s, e)| s < line && line <= e)
    }

    /// Returns `Some(end_line)` if `line` is the header line of a closed fold.
    #[inline]
    pub fn fold_end_at(&self, line: usize) -> Option<usize> {
        self.folded_ranges
            .iter()
            .find(|&&(s, _)| s == line)
            .map(|&(_, e)| e)
    }

    /// Returns the closed fold `(start_line, end_line)` containing `line` (including header), if any.
    #[inline]
    pub fn fold_containing(&self, line: usize) -> Option<(usize, usize)> {
        self.folded_ranges
            .iter()
            .copied()
            .find(|&(s, e)| s <= line && line <= e)
    }

    /// Adds a closed fold `(start_line, end_line)`, keeping `folded_ranges` sorted and non-overlapping.
    pub fn add_fold(&mut self, start_line: usize, end_line: usize) {
        if end_line <= start_line {
            return;
        }
        self.folded_ranges
            .retain(|&(s, e)| e < start_line || s > end_line);
        self.folded_ranges.push((start_line, end_line));
        self.folded_ranges.sort_unstable();
    }

    /// Opens any closed fold containing `line`. Returns `true` if a fold was opened.
    pub fn unfold_line(&mut self, line: usize) -> bool {
        let before = self.folded_ranges.len();
        self.folded_ranges
            .retain(|&(s, e)| !(s <= line && line <= e));
        self.folded_ranges.len() != before
    }

    /// Opens all closed folds in this buffer.
    pub fn clear_folds(&mut self) {
        self.folded_ranges.clear();
    }

    /// Expands an inclusive line range `(start_line, end_line)` so that if either endpoint
    /// falls on a closed fold (header or hidden body), the entire fold is included.
    #[inline]
    pub fn expand_line_range_for_folds(
        &self,
        start_line: usize,
        end_line: usize,
    ) -> (usize, usize) {
        let s = self
            .fold_containing(start_line)
            .map_or(start_line, |(fs, _)| fs);
        let e = self
            .fold_containing(end_line)
            .map_or(end_line, |(_, fe)| fe);
        (s, e)
    }

    /// Updates `folded_ranges` for the line-level effects of `tx` using the pre-edit rope.
    fn adjust_folds_for_transaction(&mut self, tx: &Transaction) {
        if self.folded_ranges.is_empty() {
            return;
        }
        // Apply changes in reverse order so each earlier change's pre-edit offsets stay valid.
        for change in tx.changes().iter().rev() {
            let from = change.from.min(self.rope.len_chars());
            let to = change.to.min(self.rope.len_chars());
            let old_nl = self
                .rope
                .slice(from..to)
                .chars()
                .filter(|&c| c == '\n')
                .count();
            let new_nl = change.insert.chars().filter(|&c| c == '\n').count();
            let delta = new_nl as isize - old_nl as isize;
            let is_pure_insert = from == to;

            let mut updated = Vec::with_capacity(self.folded_ranges.len());
            for &(s, e) in &self.folded_ranges {
                let fold_start_char = self.rope.line_to_char(s);
                let fold_end_last_char = crate::motion::line_last_char(&self.rope, e, true);

                // Strictly before fold (or inserting whole line(s) right at fold start, e.g. `O` / `P`).
                if to < fold_start_char
                    || (is_pure_insert && from == fold_start_char && change.insert.ends_with('\n'))
                {
                    let ns = s as isize + delta;
                    let ne = e as isize + delta;
                    if ns >= 0 && ne > ns {
                        updated.push((ns as usize, ne as usize));
                    }
                    continue;
                }

                // Strictly after fold (or appending new line(s) right after `fold_end`, e.g. `o` / `]space`).
                if from > fold_end_last_char
                    || (is_pure_insert
                        && from == fold_end_last_char
                        && change.insert.starts_with('\n'))
                {
                    updated.push((s, e));
                    continue;
                }

                // Edit deletes/replaces the entire fold (e.g. `dd`, `cc` on a fold): drop fold.
                if from <= fold_start_char && to >= fold_end_last_char {
                    continue;
                }

                // Edit inside fold: preserve fold if line count unchanged (e.g. indent/comment),
                // or adjust end line if lines were added/removed inside.
                let ne = e as isize + delta;
                if ne > s as isize {
                    updated.push((s, ne as usize));
                }
            }
            self.folded_ranges = updated;
        }
    }

    /// Returns `true` if user edits are allowed in this buffer (`!readonly` and
    /// `kind.traits().modifiable`).
    pub fn is_modifiable(&self) -> bool {
        !self.readonly && self.kind.traits().modifiable
    }

    /// Applies a `Transaction` atomically, synchronously updates all cursors,
    /// records a node in the non-linear `UndoTree`, and returns byte edits.
    pub fn apply_transaction(
        &mut self,
        tx: Transaction,
        label: impl Into<String>,
        assoc: Assoc,
    ) -> Vec<ByteEdit> {
        if tx.is_empty()
            || tx
                .changes()
                .iter()
                .all(|c| self.rope.slice(c.from..c.to) == c.insert.as_str())
        {
            return Vec::new();
        }
        let cursors_before = self.cursors.clone();
        self.adjust_folds_for_transaction(&tx);
        let (inverse, byte_edits) = tx.apply(&mut self.rope);
        let max_pos = self.rope.len_chars();
        self.cursors.map_through(&tx, assoc, max_pos);
        let cursors_after = self.cursors.clone();

        self.undo_tree
            .record(tx, inverse, cursors_before, cursors_after, label);
        self.version += 1;
        self.dirty = !self.undo_tree.is_at_saved();
        if !self.folded_ranges.is_empty() {
            let max_line = self.rope.len_lines().saturating_sub(1);
            self.folded_ranges.retain(|&(s, e)| s < e && e <= max_line);
        }
        byte_edits
    }

    /// Replaces the entire contents of a virtual/special buffer without recording undo history.
    pub fn set_virtual_content(&mut self, text: &str) {
        self.rope = Rope::from_str(text);
        self.cursors.clamp_all(self.rope.len_chars());
        self.diff_lines.clear();
        self.diff_emphasis.clear();
        self.version += 1;
        self.dirty = false;
    }

    pub fn undo(&mut self) -> bool {
        if let Some(cursors) = self.undo_tree.undo(&mut self.rope) {
            self.cursors = cursors;
            self.cursors.clamp_all(self.rope.len_chars());
            self.version += 1;
            self.dirty = !self.undo_tree.is_at_saved();
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self) -> bool {
        if let Some(cursors) = self.undo_tree.redo(&mut self.rope) {
            self.cursors = cursors;
            self.cursors.clamp_all(self.rope.len_chars());
            self.version += 1;
            self.dirty = !self.undo_tree.is_at_saved();
            true
        } else {
            false
        }
    }

    pub fn earlier(&mut self, count: usize) -> bool {
        if let Some(cursors) = self.undo_tree.earlier(&mut self.rope, count) {
            self.cursors = cursors;
            self.cursors.clamp_all(self.rope.len_chars());
            self.version += 1;
            self.dirty = !self.undo_tree.is_at_saved();
            true
        } else {
            false
        }
    }

    pub fn later(&mut self, count: usize) -> bool {
        if let Some(cursors) = self.undo_tree.later(&mut self.rope, count) {
            self.cursors = cursors;
            self.cursors.clamp_all(self.rope.len_chars());
            self.version += 1;
            self.dirty = !self.undo_tree.is_at_saved();
            true
        } else {
            false
        }
    }

    pub fn mark_saved(&mut self) {
        self.undo_tree.mark_saved();
        self.dirty = false;
    }

    pub fn begin_undo_group(&mut self) {
        self.undo_tree.begin_group();
    }

    pub fn break_undo_group(&mut self) {
        self.undo_tree.break_group();
    }

    pub fn end_undo_group(&mut self) {
        self.undo_tree.end_group();
    }

    pub fn set_current_undo_cursors_before(&mut self, cursors: CursorSet) {
        self.undo_tree.set_current_cursors_before(cursors);
    }

    pub fn line_count(&self) -> usize {
        crate::motion::effective_line_count(&self.rope)
    }

    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    pub fn cursor_line_col(&self, char_pos: usize) -> (usize, usize) {
        let clamped = char_pos.min(self.rope.len_chars());
        let line = self.rope.char_to_line(clamped);
        let col = clamped - self.rope.line_to_char(line);
        (line, col)
    }
}

pub use crate::language::detect_language_from_path;
