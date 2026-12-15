use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Result, anyhow};
use fff_search::file_picker::FilePicker;
use fff_search::frecency::FrecencyTracker;
use fff_search::grep::{GrepMode, GrepSearchOptions};
use fff_search::query_tracker::QueryTracker;
use fff_search::{
    FFFMode, FilePickerOptions, FuzzySearchOptions, PaginationArgs, QueryParser, SharedFilePicker,
    SharedFrecency, SharedQueryTracker,
};
use vee_core::BufferId;

/// Live grep mode cycling order matching `fff.nvim` (`plain` -> `regex` -> `fuzzy`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FinderGrepMode {
    #[default]
    Plain,
    Regex,
    Fuzzy,
}

impl FinderGrepMode {
    pub fn cycle(self) -> Self {
        match self {
            Self::Plain => Self::Regex,
            Self::Regex => Self::Fuzzy,
            Self::Fuzzy => Self::Plain,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Regex => "regex",
            Self::Fuzzy => "fuzzy",
        }
    }

    fn to_fff(self) -> GrepMode {
        match self {
            Self::Plain => GrepMode::PlainText,
            Self::Regex => GrepMode::Regex,
            Self::Fuzzy => GrepMode::Fuzzy,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerKind {
    FindFiles,
    LiveGrep,
    Buffers,
    Diagnostics,
    Errors,
    LspSymbols,
    GitCommits,
    CurrentBuffer,
    TreeSitter,
}

impl PickerKind {
    pub fn title(&self) -> &'static str {
        match self {
            PickerKind::FindFiles => "Find Files (fff)",
            PickerKind::LiveGrep => "Live Grep (fff)",
            PickerKind::Buffers => "Buffers",
            PickerKind::Diagnostics => "Diagnostics",
            PickerKind::Errors => "Errors",
            PickerKind::LspSymbols => "LSP Symbols",
            PickerKind::GitCommits => "Git Commits",
            PickerKind::CurrentBuffer => "Current Buffer",
            PickerKind::TreeSitter => "Tree-sitter Languages",
        }
    }
}

#[derive(Debug, Clone)]
pub struct PickerItem {
    pub display: String,
    pub path: Option<PathBuf>,
    /// Relative path from project root (e.g. `"runtime/config.toml"`), when available.
    pub relative_path: Option<String>,
    pub line: Option<usize>, // 0-based
    pub col: Option<usize>,
    /// Raw matched line content (untrimmed) for live grep display.
    pub line_content: Option<String>,
    /// Byte ranges `(start, end)` within `line_content` for matched spans.
    pub match_ranges: Vec<(usize, usize)>,
    pub buffer_id: Option<BufferId>,
    pub preview_override: Option<Vec<String>>,
    pub git_status: Option<String>,
    /// Optional `fff.nvim`-style frecency indicator `(emoji, total_score)`.
    pub frecency: Option<(char, i32)>,
}

fn compute_frecency(
    total_frec: i32,
    modification_frec: i16,
    access_frec: i16,
) -> Option<(char, i32)> {
    if total_frec > 0 {
        let indicator = if modification_frec >= 6 {
            '🔥'
        } else if access_frec >= 4 {
            '⭐'
        } else if total_frec >= 3 {
            '✨'
        } else {
            '•'
        };
        Some((indicator, total_frec))
    } else {
        None
    }
}

/// Persistent pre-indexed finder engine built directly on `fff-search`.
pub struct FffEngine {
    pub root: PathBuf,
    shared_picker: SharedFilePicker,
    shared_frecency: SharedFrecency,
    shared_query_tracker: SharedQueryTracker,
}

impl FffEngine {
    pub fn new(root: impl AsRef<Path>, db_dir: Option<&Path>) -> Result<Self> {
        let root = root
            .as_ref()
            .canonicalize()
            .unwrap_or_else(|_| root.as_ref().to_path_buf());
        let shared_picker = SharedFilePicker::default();
        let shared_frecency = SharedFrecency::default();
        let shared_query_tracker = SharedQueryTracker::default();

        if let Some(base_db) = db_dir {
            let _ = std::fs::create_dir_all(base_db);
            if let Ok(frec) = FrecencyTracker::open(base_db.join("frecency")) {
                let _ = shared_frecency.init(frec);
            }
            if let Ok(qt) = QueryTracker::open(base_db.join("queries")) {
                let _ = shared_query_tracker.init(qt);
            }
        }

        FilePicker::new_with_shared_state(
            shared_picker.clone(),
            shared_frecency.clone(),
            FilePickerOptions {
                base_path: root.to_string_lossy().into_owned(),
                mode: FFFMode::Neovim,
                ..Default::default()
            },
        )
        .map_err(|e| anyhow!("fff FilePicker init failed: {e}"))?;

        Ok(Self {
            root,
            shared_picker,
            shared_frecency,
            shared_query_tracker,
        })
    }

    pub fn wait_for_initial_scan(&self, timeout: Duration) -> bool {
        self.shared_picker.wait_for_scan(timeout)
    }

    pub fn wait_for_git_status(&self, timeout: Duration) -> bool {
        self.shared_picker.wait_for_git_status(timeout)
    }

    /// Performs fuzzy + frecency + git-status-boosted file search via `fff-search`.
    pub fn find_files(
        &self,
        query_str: &str,
        current_file: Option<&str>,
        limit: usize,
    ) -> Vec<PickerItem> {
        let Ok(picker_guard) = self.shared_picker.read() else {
            return Vec::new();
        };
        let Some(picker) = picker_guard.as_ref() else {
            return Vec::new();
        };
        let qt_guard = self.shared_query_tracker.read().ok();

        let parser = QueryParser::default();
        let query = parser.parse(query_str);

        let results = picker.fuzzy_search(
            &query,
            qt_guard.as_ref().and_then(|g| g.as_ref()),
            FuzzySearchOptions {
                max_threads: 0,
                current_file,
                pagination: PaginationArgs { offset: 0, limit },
                ..Default::default()
            },
        );

        results
            .items
            .iter()
            .map(|item| {
                let rel = item.relative_path(picker);
                let full = self.root.join(&rel);
                let git_status = fff_search::git::format_git_status_opt(item.git_status)
                    .filter(|s| !matches!(*s, "clean" | "ignored"))
                    .map(str::to_string);
                let frecency = compute_frecency(
                    item.total_frecency_score(),
                    item.modification_frecency_score,
                    item.access_frecency_score,
                );
                PickerItem {
                    display: rel.clone(),
                    path: Some(full),
                    relative_path: Some(rel),
                    line: None,
                    col: None,
                    line_content: None,
                    match_ranges: Vec::new(),
                    buffer_id: None,
                    preview_override: None,
                    git_status,
                    frecency,
                }
            })
            .collect()
    }

    /// Performs SIMD-accelerated live grep across indexed files via `fff-search`
    /// using the selected [`FinderGrepMode`] (`Plain`, `Regex`, or `Fuzzy`).
    /// Returns `(matches, regex_fallback_error)`.
    pub fn live_grep_with_mode(
        &self,
        query_str: &str,
        mode: FinderGrepMode,
        limit: usize,
    ) -> (Vec<PickerItem>, Option<String>) {
        if query_str.trim().is_empty() {
            return (Vec::new(), None);
        }
        let Ok(picker_guard) = self.shared_picker.read() else {
            return (Vec::new(), None);
        };
        let Some(picker) = picker_guard.as_ref() else {
            return (Vec::new(), None);
        };

        let parser = QueryParser::default();
        let query = parser.parse(query_str);
        let opts = GrepSearchOptions {
            max_matches_per_file: 50,
            mode: mode.to_fff(),
            ..Default::default()
        };

        let res = picker.grep(&query, &opts);
        let fallback_err = res.regex_fallback_error.clone();
        let items = res
            .matches
            .into_iter()
            .take(limit)
            .filter_map(|m| {
                let file = res.files.get(m.file_index)?;
                let rel = file.relative_path(picker);
                let full = self.root.join(&rel);
                let line_0 = m.line_number.saturating_sub(1) as usize;
                let snippet = m.line_content.trim();
                let git_status = fff_search::git::format_git_status_opt(file.git_status)
                    .filter(|s| !matches!(*s, "clean" | "ignored"))
                    .map(str::to_string);
                let frecency = compute_frecency(
                    file.total_frecency_score(),
                    file.modification_frecency_score,
                    file.access_frecency_score,
                );
                let match_ranges = m
                    .match_byte_offsets
                    .iter()
                    .map(|&(s, e)| (s as usize, e as usize))
                    .collect();
                Some(PickerItem {
                    display: format!("{rel}:{}: {snippet}", m.line_number),
                    path: Some(full),
                    relative_path: Some(rel),
                    line: Some(line_0),
                    col: Some(m.col),
                    line_content: Some(m.line_content),
                    match_ranges,
                    buffer_id: None,
                    preview_override: None,
                    git_status,
                    frecency,
                })
            })
            .collect();
        (items, fallback_err)
    }

    /// Performs SIMD-accelerated plain-text live grep across indexed files via `fff-search`.
    pub fn live_grep(&self, query_str: &str, limit: usize) -> Vec<PickerItem> {
        self.live_grep_with_mode(query_str, FinderGrepMode::Plain, limit)
            .0
    }

    /// Records file access into LMDB frecency tracker so frequently opened files rank higher.
    pub fn record_file_open(&self, path: &Path) {
        if let Ok(guard) = self.shared_frecency.read() {
            if let Some(frec) = guard.as_ref() {
                let _ = frec.track_access(path);
            }
        }
    }
}

/// Simple case-insensitive subsequence fuzzy filter for in-memory pickers
/// (buffers, diagnostics, LSP symbols, git commits).
pub fn filter_items(items: &[PickerItem], query: &str) -> Vec<PickerItem> {
    if query.trim().is_empty() {
        return items.to_vec();
    }
    let needle: Vec<char> = query.to_lowercase().chars().collect();
    let mut scored: Vec<(i64, PickerItem)> = items
        .iter()
        .filter_map(|item| {
            let hay = item.display.to_lowercase();
            let mut ni = 0usize;
            let mut score = 0i64;
            let mut consecutive = 0i64;
            for ch in hay.chars() {
                if ni < needle.len() && ch == needle[ni] {
                    ni += 1;
                    consecutive += 1;
                    score += 10 + consecutive * 5;
                } else {
                    consecutive = 0;
                }
            }
            if ni == needle.len() {
                Some((score - hay.len() as i64, item.clone()))
            } else {
                None
            }
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    scored.into_iter().map(|(_, item)| item).collect()
}

/// Loads preview lines for a `PickerItem`, returning `(title, lines, highlight_row_idx)`.
/// Structured preview payload returned by [`load_preview_data`].
#[derive(Debug, Clone)]
pub struct PreviewData {
    pub title: String,
    /// Raw source lines (without line-number prefixes) for clean Tree-sitter highlighting.
    pub lines: Vec<String>,
    /// 0-based line index of `lines[0]` in the file, or `None` for non-file/override previews.
    pub start_line: Option<usize>,
    /// 0-based index into `lines` to highlight as the matched line.
    pub highlight_line: Option<usize>,
}

/// Loads a bounded preview window for a [`PickerItem`] using streaming `BufReader` I/O
/// so large files never need to be read past `start + max_lines`.
pub fn load_preview_data(item: &PickerItem, max_lines: usize) -> PreviewData {
    if let Some(lines) = &item.preview_override {
        return PreviewData {
            title: item.display.clone(),
            lines: lines.iter().take(max_lines).cloned().collect(),
            start_line: None,
            highlight_line: None,
        };
    }
    let Some(path) = &item.path else {
        return PreviewData {
            title: item.display.clone(),
            lines: Vec::new(),
            start_line: None,
            highlight_line: None,
        };
    };
    let base_title = item.relative_path.clone().unwrap_or_else(|| {
        path.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned())
    });
    let title = if let Some(l) = item.line {
        format!("{base_title}:{}", l + 1)
    } else {
        base_title
    };

    let Ok(file) = std::fs::File::open(path) else {
        return PreviewData {
            title,
            lines: vec!["(binary or unreadable file)".to_string()],
            start_line: None,
            highlight_line: None,
        };
    };

    use std::io::{BufRead, BufReader};
    let target = item.line.unwrap_or(0);
    let half = max_lines / 2;
    let start = target.saturating_sub(half);
    let end = start + max_lines;

    let mut reader = BufReader::with_capacity(8192, file);
    let mut lines = Vec::with_capacity(max_lines);
    let mut raw_buf = Vec::with_capacity(256);
    let mut line_idx = 0usize;

    while line_idx < end {
        raw_buf.clear();
        match reader.read_until(b'\n', &mut raw_buf) {
            Ok(0) => break,
            Ok(_) => {
                if line_idx == 0 && raw_buf.contains(&0) {
                    return PreviewData {
                        title,
                        lines: vec!["(binary file)".to_string()],
                        start_line: None,
                        highlight_line: None,
                    };
                }
                if line_idx >= start {
                    while matches!(raw_buf.last(), Some(b'\n' | b'\r')) {
                        raw_buf.pop();
                    }
                    match std::str::from_utf8(&raw_buf) {
                        Ok(s) => lines.push(s.to_string()),
                        Err(_) => {
                            return PreviewData {
                                title,
                                lines: vec!["(binary or unreadable file)".to_string()],
                                start_line: None,
                                highlight_line: None,
                            };
                        }
                    }
                }
                line_idx += 1;
            }
            Err(_) => {
                return PreviewData {
                    title,
                    lines: vec!["(binary or unreadable file)".to_string()],
                    start_line: None,
                    highlight_line: None,
                };
            }
        }
    }

    let hl = item.line.map(|l| l.saturating_sub(start));
    PreviewData {
        title,
        lines,
        start_line: Some(start),
        highlight_line: hl,
    }
}

pub fn load_preview(item: &PickerItem, max_lines: usize) -> (String, Vec<String>, Option<usize>) {
    let data = load_preview_data(item, max_lines);
    let formatted = if let Some(start) = data.start_line {
        data.lines
            .into_iter()
            .enumerate()
            .map(|(i, l)| format!("{:>4} │ {l}", start + i + 1))
            .collect()
    } else {
        data.lines
    };
    (data.title, formatted, data.highlight_line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn fff_find_files_and_live_grep() {
        let dir = tempdir().unwrap();
        let db = tempdir().unwrap();
        std::fs::write(dir.path().join("alpha.rs"), "fn alpha_func() {}\n").unwrap();
        std::fs::write(dir.path().join("beta.rs"), "fn beta_magic_needle() {}\n").unwrap();

        let engine = FffEngine::new(dir.path(), Some(db.path())).unwrap();
        assert!(engine.wait_for_initial_scan(Duration::from_secs(5)));

        let files = engine.find_files("alpha", None, 20);
        assert!(files.iter().any(|f| f.display.ends_with("alpha.rs")));

        let grep = engine.live_grep("magic_needle", 20);
        assert!(grep.iter().any(|m| m.display.contains("beta.rs")));

        // Plain mode treats `beta_\w+_needle` literally (0 matches), while Regex mode matches `beta.rs`!
        let (plain_re, _) =
            engine.live_grep_with_mode(r"beta_\w+_needle", FinderGrepMode::Plain, 20);
        assert!(plain_re.is_empty());
        let (regex_re, err) =
            engine.live_grep_with_mode(r"beta_\w+_needle", FinderGrepMode::Regex, 20);
        assert!(err.is_none());
        assert!(regex_re.iter().any(|m| m.display.contains("beta.rs")));
    }
}
