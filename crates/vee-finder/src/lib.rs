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
    /// Whether the indexer already classified this path as a binary file.
    pub is_binary: bool,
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

    /// Returns `(is_scanning, scanned_files_count)` for live scan-progress feedback.
    pub fn scan_progress(&self) -> (bool, usize) {
        let Ok(picker_guard) = self.shared_picker.read() else {
            return (false, 0);
        };
        let Some(picker) = picker_guard.as_ref() else {
            return (false, 0);
        };
        let p = picker.get_scan_progress();
        (p.is_scanning, p.scanned_files_count)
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
                    is_binary: item.is_binary(),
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
            max_file_size: 2 * 1024 * 1024,
            max_matches_per_file: 50,
            page_limit: limit.clamp(1, 200),
            mode: mode.to_fff(),
            time_budget_ms: 80,
            enforce_time_budget: true,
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
                    is_binary: file.is_binary(),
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

const MAX_SNIFF_BYTES: usize = 8192;
const MAX_PREVIEW_SCAN_BYTES: usize = 512 * 1024;
const MAX_PREVIEW_LINE_BYTES: usize = 1024;
const MAX_PREVIEW_FILE_BYTES: u64 = 10 * 1024 * 1024;

/// Formats a byte count into a compact human-readable size string.
fn format_file_size(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.1} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.1} KiB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

/// Fast extension-based binary path check (superset of `fff-search`'s table, case-insensitive).
pub fn is_known_binary_path(path: &Path) -> bool {
    if fff_search::file_picker::is_known_binary_extension(path) {
        return true;
    }
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let lower = ext.to_ascii_lowercase();
    if fff_search::file_picker::is_known_binary_extension(Path::new(&format!("f.{lower}"))) {
        return true;
    }
    matches!(
        lower.as_str(),
        "rlib"
            | "rmeta"
            | "parquet"
            | "arrow"
            | "lmdb"
            | "core"
            | "dmp"
            | "swp"
            | "swo"
            | "epub"
            | "mobi"
            | "djvu"
            | "odt"
            | "ods"
            | "odp"
            | "img"
            | "pb"
            | "pack"
            | "idx"
            | "rev"
            | "dat"
            | "mo"
            | "gmo"
            | "chm"
            | "p12"
            | "pfx"
            | "der"
            | "jks"
            | "keystore"
    )
}

#[inline]
fn is_binary_control_byte(b: u8) -> bool {
    // Allow tab (0x09), LF (0x0A), FF (0x0C), CR (0x0D), and ESC (0x1B, stripped during sanitization).
    // NUL and other C0 controls + DEL strongly indicate binary payloads.
    matches!(b, 0x00..=0x08 | 0x0B | 0x0E..=0x1A | 0x1C..=0x1F | 0x7F)
}

fn has_binary_magic_header(sample: &[u8]) -> bool {
    const PREFIXES: &[&[u8]] = &[
        b"\x89PNG\r\n\x1a\n",
        b"\xff\xd8\xff",
        b"GIF87a",
        b"GIF89a",
        b"%PDF-",
        b"PK\x03\x04",
        b"PK\x05\x06",
        b"\x1f\x8b",
        b"\x28\xb5\x2f\xfd",
        b"\xfd7zXZ\x00",
        b"7z\xbc\xaf\x27\x1c",
        b"Rar!\x1a\x07",
        b"\x7fELF",
        b"\x00asm",
        b"SQLite format 3\x00",
        b"\xfe\xed\xfa\xce",
        b"\xfe\xed\xfa\xcf",
        b"\xce\xfa\xed\xfe",
        b"\xcf\xfa\xed\xfe",
        b"\xca\xfe\xba\xbe",
        b"OggS",
        b"fLaC",
        b"ID3",
    ];
    if PREFIXES.iter().any(|p| sample.starts_with(p)) {
        return true;
    }
    if sample.len() >= 12
        && &sample[..4] == b"RIFF"
        && matches!(&sample[8..12], b"WEBP" | b"WAVE" | b"AVI ")
    {
        return true;
    }
    if sample.len() >= 10
        && &sample[..3] == b"BZh"
        && sample[3].is_ascii_digit()
        && &sample[4..10] == b"\x31\x41\x59\x26\x53\x59"
    {
        return true;
    }
    false
}

/// Returns `true` when `sample` looks like binary data (magic headers, NUL/C0 controls, or invalid UTF-8).
pub fn is_binary_bytes(sample: &[u8]) -> bool {
    if sample.is_empty() {
        return false;
    }
    if has_binary_magic_header(sample) {
        return true;
    }
    if sample.iter().any(|&b| is_binary_control_byte(b)) {
        return true;
    }
    match std::str::from_utf8(sample) {
        Ok(_) => false,
        Err(err) => {
            // Allow an incomplete trailing UTF-8 sequence split at the sniff buffer boundary.
            !(err.error_len().is_none() && sample.len().saturating_sub(err.valid_up_to()) < 4)
        }
    }
}

/// Strips ANSI escape sequences and non-printable control characters so preview text never renders mojibake.
fn sanitize_preview_line(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    while let Some(c) = chars.next() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        if ch == '\t' {
            out.push_str("    ");
        } else if !ch.is_control() {
            out.push(ch);
        }
    }
    out
}

fn binary_preview(title: String, size_bytes: Option<u64>) -> PreviewData {
    let mut lines = vec!["Binary file (preview disabled)".to_string()];
    if let Some(sz) = size_bytes {
        lines.push(format!("Size: {}", format_file_size(sz)));
    }
    PreviewData {
        title,
        lines,
        start_line: None,
        highlight_line: None,
    }
}

/// Truncates a raw byte slice at `max_bytes` on a valid UTF-8 boundary (without mid-char panic).
fn decode_bounded_utf8_line(raw: &[u8], truncated: bool) -> Option<String> {
    let text = match std::str::from_utf8(raw) {
        Ok(s) => s,
        Err(err) if truncated && err.error_len().is_none() => {
            std::str::from_utf8(&raw[..err.valid_up_to()]).ok()?
        }
        Err(_) => return None,
    };
    let mut clean = sanitize_preview_line(text);
    if truncated {
        clean.push('…');
    }
    Some(clean)
}

/// Loads a bounded preview window for a [`PickerItem`] using safe metadata checks,
/// binary sniffing, and bounded streaming I/O so binary or huge files never stall or render mojibake.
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

    // Check metadata BEFORE opening so FIFOs/sockets/directories never block `File::open`.
    let Ok(meta) = std::fs::metadata(path) else {
        return PreviewData {
            title,
            lines: vec!["(unreadable file)".to_string()],
            start_line: None,
            highlight_line: None,
        };
    };
    if !meta.is_file() {
        return PreviewData {
            title,
            lines: vec!["(not a regular file)".to_string()],
            start_line: None,
            highlight_line: None,
        };
    }
    let file_size = meta.len();

    if item.is_binary || is_known_binary_path(path) {
        return binary_preview(title, Some(file_size));
    }

    let target = item.line.unwrap_or(0);
    let half = max_lines / 2;
    let start = target.saturating_sub(half);
    let end = start + max_lines;

    if file_size > MAX_PREVIEW_FILE_BYTES && start > 2000 {
        return PreviewData {
            title,
            lines: vec![format!(
                "File too large to preview at line {} ({})",
                target + 1,
                format_file_size(file_size)
            )],
            start_line: None,
            highlight_line: None,
        };
    }

    let Ok(mut file) = std::fs::File::open(path) else {
        return PreviewData {
            title,
            lines: vec!["(unreadable file)".to_string()],
            start_line: None,
            highlight_line: None,
        };
    };

    use std::io::{BufRead, BufReader, Cursor, Read};
    let mut sniff = vec![0u8; MAX_SNIFF_BYTES];
    let sniff_len = match file.read(&mut sniff) {
        Ok(n) => n,
        Err(_) => {
            return PreviewData {
                title,
                lines: vec!["(unreadable file)".to_string()],
                start_line: None,
                highlight_line: None,
            };
        }
    };
    sniff.truncate(sniff_len);
    if is_binary_bytes(&sniff) {
        return binary_preview(title, Some(file_size));
    }

    let remaining_budget = MAX_PREVIEW_SCAN_BYTES.saturating_sub(sniff_len) as u64;
    let chained = Cursor::new(sniff).chain(file.take(remaining_budget));
    let mut reader = BufReader::with_capacity(8192, chained);

    let mut lines = Vec::with_capacity(max_lines);
    let mut raw_line = Vec::with_capacity(256);
    let mut line_idx = 0usize;
    let mut hit_scan_budget = false;
    let mut bytes_consumed = 0usize;

    while line_idx < end {
        raw_line.clear();
        let mut line_truncated = false;
        let mut got_any = false;

        loop {
            let chunk = match reader.fill_buf() {
                Ok(c) => c,
                Err(_) => return binary_preview(title, Some(file_size)),
            };
            if chunk.is_empty() {
                if bytes_consumed >= MAX_PREVIEW_SCAN_BYTES && (file_size as usize) > bytes_consumed
                {
                    hit_scan_budget = true;
                }
                break;
            }
            got_any = true;
            let nl_pos = chunk.iter().position(|&b| b == b'\n');
            let take_len = nl_pos.map(|p| p + 1).unwrap_or(chunk.len());
            let slice = &chunk[..take_len];

            if slice.iter().any(|&b| is_binary_control_byte(b)) {
                return binary_preview(title, Some(file_size));
            }

            if line_idx >= start && !line_truncated {
                let content_slice = if nl_pos.is_some() {
                    &slice[..take_len - 1]
                } else {
                    slice
                };
                let avail = MAX_PREVIEW_LINE_BYTES.saturating_sub(raw_line.len());
                if content_slice.len() <= avail {
                    raw_line.extend_from_slice(content_slice);
                } else {
                    raw_line.extend_from_slice(&content_slice[..avail]);
                    line_truncated = true;
                }
            }

            reader.consume(take_len);
            bytes_consumed += take_len;
            if nl_pos.is_some() {
                break;
            }
        }

        if !got_any {
            break;
        }

        if line_idx >= start {
            while raw_line.last() == Some(&b'\r') {
                raw_line.pop();
            }
            match decode_bounded_utf8_line(&raw_line, line_truncated) {
                Some(clean) => lines.push(clean),
                None => return binary_preview(title, Some(file_size)),
            }
        }
        line_idx += 1;
    }

    if lines.is_empty() && hit_scan_budget && start > 0 {
        return PreviewData {
            title,
            lines: vec![format!(
                "Preview skipped (line {} beyond {} scan limit)",
                target + 1,
                format_file_size(MAX_PREVIEW_SCAN_BYTES as u64)
            )],
            start_line: None,
            highlight_line: None,
        };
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

    fn make_item(path: PathBuf, is_binary: bool) -> PickerItem {
        PickerItem {
            display: path.file_name().unwrap().to_string_lossy().into_owned(),
            path: Some(path),
            relative_path: None,
            line: None,
            col: None,
            line_content: None,
            match_ranges: Vec::new(),
            buffer_id: None,
            preview_override: None,
            git_status: None,
            frecency: None,
            is_binary,
        }
    }

    #[test]
    fn preview_rejects_binaries_without_mojibake_and_bounds_huge_lines() {
        let dir = tempdir().unwrap();

        // 1. Extensionless PNG (like ~/.face) -> detected via magic header
        let png = dir.path().join(".face");
        std::fs::write(&png, b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDRbinary").unwrap();
        let data = load_preview_data(&make_item(png, false), 50);
        assert!(data.start_line.is_none());
        assert!(data.lines[0].contains("Binary file"));

        // 2. Binary payload after ASCII line 0 (like PDF/archive wrapper)
        let pdf = dir.path().join("doc.dat_no_ext");
        std::fs::write(
            &pdf,
            b"ASCII header line\n\x01\x02\x03\x00binary payload\xff\xfe\n",
        )
        .unwrap();
        let data = load_preview_data(&make_item(pdf, false), 50);
        assert!(data.start_line.is_none());
        assert!(data.lines[0].contains("Binary file"));

        // 3. Known binary extension (even with ASCII-ish contents)
        let db = dir.path().join("cache.sqlite");
        std::fs::write(&db, b"header").unwrap();
        let data = load_preview_data(&make_item(db, false), 50);
        assert!(data.start_line.is_none());
        assert!(data.lines[0].contains("Binary file"));

        // 4. Huge single-line minified text file is truncated cleanly and fast
        let big = dir.path().join("bundle.min.js");
        let huge_line = "a".repeat(200_000);
        std::fs::write(&big, format!("{huge_line}\nsecond line\n")).unwrap();
        let data = load_preview_data(&make_item(big, false), 50);
        assert_eq!(data.start_line, Some(0));
        assert_eq!(data.lines.len(), 2);
        assert!(data.lines[0].len() <= MAX_PREVIEW_LINE_BYTES + 4);
        assert!(data.lines[0].ends_with('…'));
        assert_eq!(data.lines[1], "second line");

        // 5. ANSI escapes in text logs are stripped cleanly
        let log = dir.path().join("build.log");
        std::fs::write(&log, "\x1b[31mERROR\x1b[0m: boom\n").unwrap();
        let data = load_preview_data(&make_item(log, false), 50);
        assert_eq!(data.start_line, Some(0));
        assert_eq!(data.lines, vec!["ERROR: boom"]);
    }
}
