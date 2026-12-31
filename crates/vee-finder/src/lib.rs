use std::collections::VecDeque;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use fff_search::file_picker::FilePicker;
use fff_search::frecency::FrecencyTracker;
use fff_search::grep::{GrepMode, GrepSearchOptions};
use fff_search::query_tracker::QueryTracker;
use fff_search::types::ContentCacheBudget;
use fff_search::{
    FFFMode, FilePickerOptions, FuzzySearchOptions, PaginationArgs, QueryParser, SharedFilePicker,
    SharedFrecency, SharedQueryTracker,
};
use vee_core::BufferId;

pub mod zoxide;
pub use zoxide::{
    ZoxideEntry, filter_zoxide_items, find_zoxide_binary, find_zoxide_binary_in_path,
    is_zoxide_installed, parse_zoxide_list, query_zoxide_entries, record_zoxide_visit,
    zoxide_entries_to_picker_items,
};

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
    Spell,
    Zoxide,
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
            PickerKind::Spell => "Spell Dictionaries",
            PickerKind::Zoxide => "Zoxide",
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

const MAX_BROAD_ROOT_FILES: usize = 250_000;
const BROAD_ROOT_BATCH_SIZE: usize = 512;
const BROAD_ROOT_GREP_BUDGET_MS: u64 = 80;
const BROAD_ROOT_MAX_GREP_FILE_SIZE: u64 = 2 * 1024 * 1024;
const BROAD_ROOT_MAX_MATCHES_PER_FILE: usize = 50;

/// Returns `true` when `path` is a filesystem root (`/` or `C:\`).
fn is_fs_root(path: &Path) -> bool {
    path.parent().is_none()
}

/// Returns `true` when `path` matches the current user's home directory (`~`).
fn is_home_dir(path: &Path) -> bool {
    let Some(home) = vee_core::path::home_dir() else {
        return false;
    };
    let canon_home = vee_core::path::canonicalize_path(&home);
    vee_core::path::paths_equal(path, &canon_home)
}

#[derive(Debug, Clone)]
struct BroadEntry {
    rel: String,
    rel_lower: String,
    basename_start: usize,
    is_binary: bool,
}

/// Lightweight, virtual-FS-safe background BFS index used for filesystem roots (`/`, `C:\`)
/// where walking `/proc`, `/sys`, `/dev`, or registering recursive OS watchers would stall.
struct BroadRootIndex {
    root: PathBuf,
    entries: Arc<RwLock<Vec<BroadEntry>>>,
    is_scanning: Arc<AtomicBool>,
    scanned_count: Arc<AtomicUsize>,
    cancel: Arc<AtomicBool>,
    done_signal: Arc<(Mutex<bool>, Condvar)>,
}

impl Drop for BroadRootIndex {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn should_prune_broad_dir(rel: &str, name: &str, depth: usize) -> bool {
    // Top-level virtual/kernel/mount filesystems
    if depth == 1
        && matches!(
            name,
            "proc"
                | "sys"
                | "dev"
                | "run"
                | "lost+found"
                | "mnt"
                | "media"
                | "snap"
                | "Volumes"
                | "System"
                | "$Recycle.Bin"
                | "System Volume Information"
        )
    {
        return true;
    }

    // Heavy VCS / cache / build / container directories anywhere
    if matches!(
        name,
        ".git"
            | "node_modules"
            | "__pycache__"
            | ".venv"
            | "venv"
            | ".cache"
            | ".cargo"
            | ".rustup"
            | ".gradle"
            | ".m2"
            | ".npm"
            | ".pub-cache"
            | "WinSxS"
    ) {
        return true;
    }

    // Skip deeper hidden directories (keeping top-level dot-config dirs like `~/.config` reachable)
    if depth > 2 && name.starts_with('.') {
        return true;
    }

    let rel_norm = rel.trim_matches('/');
    matches!(
        rel_norm,
        "var/cache"
            | "var/lib/docker"
            | "var/lib/containerd"
            | "var/log"
            | "var/tmp"
            | "tmp"
            | "target/debug"
            | "target/release"
            | "target/rust-analyzer"
            | "target/criterion"
    ) || rel_norm.ends_with("/target/debug")
        || rel_norm.ends_with("/target/release")
        || rel_norm.ends_with("/go/pkg/mod")
        || rel_norm.ends_with("/.local/state")
        || rel_norm.ends_with("/.local/share/Trash")
}

impl BroadRootIndex {
    fn spawn(root: PathBuf) -> Self {
        let entries = Arc::new(RwLock::new(Vec::new()));
        let is_scanning = Arc::new(AtomicBool::new(true));
        let scanned_count = Arc::new(AtomicUsize::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let done_signal = Arc::new((Mutex::new(false), Condvar::new()));

        let t_root = root.clone();
        let t_entries = Arc::clone(&entries);
        let t_scanning = Arc::clone(&is_scanning);
        let t_count = Arc::clone(&scanned_count);
        let t_cancel = Arc::clone(&cancel);
        let t_done = Arc::clone(&done_signal);

        let _ = std::thread::Builder::new()
            .name("vee-broad-finder".into())
            .spawn(move || {
                Self::walk_bfs(
                    &t_root,
                    &t_entries,
                    &t_count,
                    &t_cancel,
                    MAX_BROAD_ROOT_FILES,
                );
                t_scanning.store(false, Ordering::Release);
                let (lock, cvar) = &*t_done;
                if let Ok(mut done) = lock.lock() {
                    *done = true;
                    cvar.notify_all();
                }
            });

        Self {
            root,
            entries,
            is_scanning,
            scanned_count,
            cancel,
            done_signal,
        }
    }

    fn walk_bfs(
        root: &Path,
        entries: &Arc<RwLock<Vec<BroadEntry>>>,
        scanned_count: &Arc<AtomicUsize>,
        cancel: &Arc<AtomicBool>,
        max_files: usize,
    ) {
        let mut queue: VecDeque<(PathBuf, String, usize)> = VecDeque::new();
        queue.push_back((root.to_path_buf(), String::new(), 0));
        let mut batch: Vec<BroadEntry> = Vec::with_capacity(BROAD_ROOT_BATCH_SIZE);
        let mut total = 0usize;

        while let Some((dir, rel_prefix, depth)) = queue.pop_front() {
            if cancel.load(Ordering::Relaxed) || total >= max_files {
                break;
            }
            let Ok(read_dir) = std::fs::read_dir(&dir) else {
                continue;
            };
            for dirent in read_dir.flatten() {
                if cancel.load(Ordering::Relaxed) || total >= max_files {
                    break;
                }
                let Ok(ft) = dirent.file_type() else {
                    continue;
                };
                // Never follow symlinks to avoid cycles across system mounts.
                if ft.is_symlink() {
                    continue;
                }
                let name_os = dirent.file_name();
                let name = name_os.to_string_lossy();
                let rel = if rel_prefix.is_empty() {
                    name.to_string()
                } else {
                    format!("{rel_prefix}/{name}")
                };

                if ft.is_dir() {
                    if !should_prune_broad_dir(&rel, &name, depth + 1) {
                        queue.push_back((dirent.path(), rel, depth + 1));
                    }
                } else if ft.is_file() {
                    let path = dirent.path();
                    let is_binary = is_known_binary_path(&path);
                    let rel_lower = rel.to_ascii_lowercase();
                    let basename_start = rel_lower.rfind('/').map_or(0, |i| i + 1);
                    batch.push(BroadEntry {
                        rel,
                        rel_lower,
                        basename_start,
                        is_binary,
                    });
                    total += 1;
                    scanned_count.store(total, Ordering::Relaxed);
                    if batch.len() >= BROAD_ROOT_BATCH_SIZE {
                        if let Ok(mut guard) = entries.write() {
                            guard.append(&mut batch);
                        } else {
                            batch.clear();
                        }
                    }
                }
            }
        }
        if !batch.is_empty()
            && let Ok(mut guard) = entries.write()
        {
            guard.append(&mut batch);
        }
    }

    fn wait_for_initial_scan(&self, timeout: Duration) -> bool {
        let (lock, cvar) = &*self.done_signal;
        let Ok(guard) = lock.lock() else {
            return false;
        };
        if *guard {
            return true;
        }
        cvar.wait_timeout_while(guard, timeout, |done| !*done)
            .map(|(g, _)| *g)
            .unwrap_or(false)
    }

    fn scan_progress(&self) -> (bool, usize) {
        (
            self.is_scanning.load(Ordering::Acquire),
            self.scanned_count.load(Ordering::Relaxed),
        )
    }

    fn find_files(&self, query_str: &str, limit: usize) -> Vec<PickerItem> {
        let Ok(guard) = self.entries.read() else {
            return Vec::new();
        };
        let q = query_str.trim().to_ascii_lowercase();
        if q.is_empty() {
            return guard
                .iter()
                .take(limit)
                .map(|e| self.entry_to_picker_item(e))
                .collect();
        }
        let needle: Vec<u8> = q.bytes().collect();
        let mut scored: Vec<(i64, usize)> = Vec::new();
        for (idx, e) in guard.iter().enumerate() {
            if let Some(score) = fuzzy_path_score(&e.rel_lower, e.basename_start, &needle) {
                scored.push((score, idx));
            }
        }
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        scored
            .into_iter()
            .take(limit)
            .map(|(_, idx)| self.entry_to_picker_item(&guard[idx]))
            .collect()
    }

    fn entry_to_picker_item(&self, e: &BroadEntry) -> PickerItem {
        PickerItem {
            display: e.rel.clone(),
            path: Some(vee_core::path::join_path(&self.root, &e.rel)),
            relative_path: Some(e.rel.clone()),
            line: None,
            col: None,
            line_content: None,
            match_ranges: Vec::new(),
            buffer_id: None,
            preview_override: None,
            git_status: None,
            frecency: None,
            is_binary: e.is_binary,
        }
    }

    fn live_grep_with_mode(
        &self,
        query_str: &str,
        mode: FinderGrepMode,
        limit: usize,
    ) -> (Vec<PickerItem>, Option<String>) {
        self.live_grep_with_budget(
            query_str,
            mode,
            limit,
            Duration::from_millis(BROAD_ROOT_GREP_BUDGET_MS),
        )
    }

    fn live_grep_with_budget(
        &self,
        query_str: &str,
        mode: FinderGrepMode,
        limit: usize,
        budget: Duration,
    ) -> (Vec<PickerItem>, Option<String>) {
        let trimmed = query_str.trim();
        if trimmed.is_empty() {
            return (Vec::new(), None);
        }
        let mut fallback_err = None;
        let compiled_regex = if mode == FinderGrepMode::Regex {
            match regex::RegexBuilder::new(trimmed)
                .case_insensitive(!trimmed.chars().any(char::is_uppercase))
                .build()
            {
                Ok(re) => Some(re),
                Err(e) => {
                    fallback_err = Some(e.to_string());
                    None
                }
            }
        } else {
            None
        };
        let query_lower = trimmed.to_ascii_lowercase();
        let fuzzy_needle: Vec<char> = query_lower.chars().collect();
        let deadline = Instant::now() + budget;

        // Snapshot non-binary candidate relative paths quickly so we don't hold the read lock during I/O.
        let candidates: Vec<String> = {
            let Ok(guard) = self.entries.read() else {
                return (Vec::new(), fallback_err);
            };
            guard
                .iter()
                .filter(|e| !e.is_binary)
                .map(|e| e.rel.clone())
                .collect()
        };

        let mut results = Vec::new();
        let mut sniff = vec![0u8; MAX_SNIFF_BYTES];
        for rel in candidates {
            if results.len() >= limit || Instant::now() >= deadline {
                break;
            }
            let full = vee_core::path::join_path(&self.root, &rel);
            let Ok(meta) = std::fs::metadata(&full) else {
                continue;
            };
            if !meta.is_file() || meta.len() == 0 || meta.len() > BROAD_ROOT_MAX_GREP_FILE_SIZE {
                continue;
            }
            let Ok(mut file) = std::fs::File::open(&full) else {
                continue;
            };
            let Ok(n) = file.read(&mut sniff) else {
                continue;
            };
            if n == 0 || is_binary_bytes(&sniff[..n]) {
                continue;
            }
            let mut content_bytes = Vec::with_capacity(meta.len() as usize);
            content_bytes.extend_from_slice(&sniff[..n]);
            if (n as u64) < meta.len() && file.read_to_end(&mut content_bytes).is_err() {
                continue;
            }
            let Ok(text) = std::str::from_utf8(&content_bytes) else {
                continue;
            };

            let mut file_matches = 0usize;
            for (line_idx, line) in text.lines().enumerate() {
                if results.len() >= limit
                    || file_matches >= BROAD_ROOT_MAX_MATCHES_PER_FILE
                    || Instant::now() >= deadline
                {
                    break;
                }
                let ranges = if let Some(re) = &compiled_regex {
                    re.find_iter(line)
                        .map(|m| (m.start(), m.end()))
                        .collect::<Vec<_>>()
                } else if mode == FinderGrepMode::Fuzzy {
                    fuzzy_line_match_ranges(line, &fuzzy_needle)
                } else {
                    plain_line_match_ranges(line, &query_lower)
                };
                if ranges.is_empty() {
                    continue;
                }
                let col = ranges[0].0;
                let snippet = line.trim();
                results.push(PickerItem {
                    display: format!("{rel}:{}: {snippet}", line_idx + 1),
                    path: Some(full.clone()),
                    relative_path: Some(rel.clone()),
                    line: Some(line_idx),
                    col: Some(col),
                    line_content: Some(line.to_string()),
                    match_ranges: ranges,
                    buffer_id: None,
                    preview_override: None,
                    git_status: None,
                    frecency: None,
                    is_binary: false,
                });
                file_matches += 1;
            }
        }
        (results, fallback_err)
    }
}

fn fuzzy_path_score(rel_lower: &str, basename_start: usize, needle: &[u8]) -> Option<i64> {
    let hay = rel_lower.as_bytes();
    let mut ni = 0usize;
    let mut score = 0i64;
    let mut consecutive = 0i64;
    let mut prev_matched = false;
    for (hi, &b) in hay.iter().enumerate() {
        if ni < needle.len() && b == needle[ni] {
            ni += 1;
            consecutive = if prev_matched { consecutive + 1 } else { 1 };
            prev_matched = true;
            score += 10 + consecutive * 6;
            if hi >= basename_start {
                score += 8;
            }
            if hi == 0 || hi == basename_start || matches!(hay[hi - 1], b'/' | b'_' | b'-' | b'.') {
                score += 12;
            }
        } else {
            prev_matched = false;
        }
    }
    if ni == needle.len() {
        Some(score - hay.len() as i64)
    } else {
        None
    }
}

fn plain_line_match_ranges(line: &str, query_lower: &str) -> Vec<(usize, usize)> {
    let lower = line.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut start = 0;
    while let Some(rel) = lower[start..].find(query_lower) {
        let s = start + rel;
        let e = s + query_lower.len();
        if e <= line.len() && line.is_char_boundary(s) && line.is_char_boundary(e) {
            out.push((s, e));
        }
        start = e.max(start + 1);
        if start >= lower.len() {
            break;
        }
    }
    out
}

fn fuzzy_line_match_ranges(line: &str, needle: &[char]) -> Vec<(usize, usize)> {
    let mut ni = 0usize;
    let mut out = Vec::new();
    for (byte_idx, ch) in line.char_indices() {
        if ni < needle.len() && ch.to_ascii_lowercase() == needle[ni] {
            out.push((byte_idx, byte_idx + ch.len_utf8()));
            ni += 1;
        }
    }
    if ni == needle.len() { out } else { Vec::new() }
}

enum EngineBackend {
    Fff {
        shared_picker: SharedFilePicker,
        shared_frecency: SharedFrecency,
        shared_query_tracker: SharedQueryTracker,
    },
    BroadRoot(BroadRootIndex),
}

/// Persistent pre-indexed finder engine built on `fff-search` (with optimized settings
/// for home directory `~` and a virtual-FS-safe BFS index for filesystem roots `/`).
pub struct FffEngine {
    pub root: PathBuf,
    backend: EngineBackend,
}

impl FffEngine {
    pub fn new(root: impl AsRef<Path>, db_dir: Option<&Path>) -> Result<Self> {
        let root = vee_core::path::canonicalize_path(root.as_ref());
        if !root.exists() {
            tracing::warn!(
                target: "vee_finder",
                root = %root.display(),
                "finder root does not exist"
            );
            return Err(anyhow!("Finder root does not exist: {}", root.display()));
        }

        // Filesystem root (`/` or `C:\`): use bounded virtual-FS-safe BFS index so `/proc`, `/sys`,
        // `/dev`, and recursive OS watchers never stall or exhaust inotify limits.
        if is_fs_root(&root) {
            tracing::info!(
                target: "vee_finder",
                root = %root.display(),
                "using BroadRootIndex for filesystem root"
            );
            return Ok(Self {
                root: root.clone(),
                backend: EngineBackend::BroadRoot(BroadRootIndex::spawn(root)),
            });
        }

        let broad_home = is_home_dir(&root);
        let shared_picker = SharedFilePicker::default();
        let shared_frecency = SharedFrecency::default();
        let shared_query_tracker = SharedQueryTracker::default();

        if let Some(base_db) = db_dir {
            if let Err(e) = std::fs::create_dir_all(base_db) {
                tracing::warn!(
                    target: "vee_finder",
                    dir = %base_db.display(),
                    error = %e,
                    "failed to create finder DB directory"
                );
            }
            match FrecencyTracker::open(base_db.join("frecency")) {
                Ok(frec) => {
                    if let Err(e) = shared_frecency.init(frec) {
                        tracing::warn!(target: "vee_finder", error = %e, "frecency tracker init failed");
                    }
                }
                Err(e) => {
                    tracing::warn!(target: "vee_finder", error = %e, "failed to open frecency DB");
                }
            }
            match QueryTracker::open(base_db.join("queries")) {
                Ok(qt) => {
                    if let Err(e) = shared_query_tracker.init(qt) {
                        tracing::warn!(target: "vee_finder", error = %e, "query tracker init failed");
                    }
                }
                Err(e) => {
                    tracing::warn!(target: "vee_finder", error = %e, "failed to open query tracker DB");
                }
            }
        }

        FilePicker::new_with_shared_state(
            shared_picker.clone(),
            shared_frecency.clone(),
            FilePickerOptions {
                base_path: root.to_string_lossy().into_owned(),
                mode: FFFMode::Neovim,
                enable_home_dir_scanning: true,
                enable_fs_root_scanning: true,
                watch: !broad_home,
                follow_symlinks: false,
                enable_mmap_cache: false,
                enable_content_indexing: false,
                cache_budget: broad_home.then(|| ContentCacheBudget::with_max_files(0)),
                ..Default::default()
            },
        )
        .map_err(|e| {
            tracing::error!(
                target: "vee_finder",
                root = %root.display(),
                error = %e,
                "fff FilePicker initialization failed"
            );
            anyhow!("fff FilePicker init failed: {e}")
        })?;

        Ok(Self {
            root,
            backend: EngineBackend::Fff {
                shared_picker,
                shared_frecency,
                shared_query_tracker,
            },
        })
    }

    pub fn wait_for_initial_scan(&self, timeout: Duration) -> bool {
        match &self.backend {
            EngineBackend::Fff { shared_picker, .. } => shared_picker.wait_for_scan(timeout),
            EngineBackend::BroadRoot(idx) => idx.wait_for_initial_scan(timeout),
        }
    }

    pub fn wait_for_git_status(&self, timeout: Duration) -> bool {
        match &self.backend {
            EngineBackend::Fff { shared_picker, .. } => shared_picker.wait_for_git_status(timeout),
            EngineBackend::BroadRoot(_) => true,
        }
    }

    /// Returns `(is_scanning, scanned_files_count)` for live scan-progress feedback.
    pub fn scan_progress(&self) -> (bool, usize) {
        match &self.backend {
            EngineBackend::Fff { shared_picker, .. } => {
                let Ok(picker_guard) = shared_picker.read() else {
                    return (false, 0);
                };
                let Some(picker) = picker_guard.as_ref() else {
                    return (false, 0);
                };
                let p = picker.get_scan_progress();
                (p.is_scanning, p.scanned_files_count)
            }
            EngineBackend::BroadRoot(idx) => idx.scan_progress(),
        }
    }

    /// Performs fuzzy + frecency + git-status-boosted file search.
    pub fn find_files(
        &self,
        query_str: &str,
        current_file: Option<&str>,
        limit: usize,
    ) -> Vec<PickerItem> {
        let EngineBackend::Fff {
            shared_picker,
            shared_query_tracker,
            ..
        } = &self.backend
        else {
            return match &self.backend {
                EngineBackend::BroadRoot(idx) => idx.find_files(query_str, limit),
                EngineBackend::Fff { .. } => unreachable!(),
            };
        };
        let Ok(picker_guard) = shared_picker.read() else {
            return Vec::new();
        };
        let Some(picker) = picker_guard.as_ref() else {
            return Vec::new();
        };
        let qt_guard = shared_query_tracker.read().ok();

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
                let rel = vee_core::path::display_path(Path::new(&item.relative_path(picker)));
                let full = vee_core::path::join_path(&self.root, &rel);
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

    /// Returns all files matching `query_str` (up to `max_results`), bypassing the
    /// interactive preview pagination cap (used when sending finder results to quickfix).
    pub fn find_files_all(
        &self,
        query_str: &str,
        current_file: Option<&str>,
        max_results: usize,
    ) -> Vec<PickerItem> {
        let cap = max_results.max(1);
        match &self.backend {
            EngineBackend::BroadRoot(idx) => idx.find_files(query_str, cap),
            EngineBackend::Fff { shared_picker, .. } => {
                let total = shared_picker
                    .read()
                    .ok()
                    .and_then(|g| g.as_ref().map(|p| p.live_file_count()))
                    .unwrap_or(cap);
                self.find_files(query_str, current_file, total.max(1).min(cap))
            }
        }
    }

    fn grep_result_to_items(
        &self,
        picker: &FilePicker,
        res: fff_search::grep::GrepResult<'_>,
        limit: usize,
    ) -> Vec<PickerItem> {
        res.matches
            .into_iter()
            .take(limit)
            .filter_map(|m| {
                let file = res.files.get(m.file_index)?;
                let rel = vee_core::path::display_path(Path::new(&file.relative_path(picker)));
                let full = vee_core::path::join_path(&self.root, &rel);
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
            .collect()
    }

    /// Performs live grep across indexed files using the selected [`FinderGrepMode`]
    /// (`Plain`, `Regex`, or `Fuzzy`). Returns `(matches, regex_fallback_error)`.
    pub fn live_grep_with_mode(
        &self,
        query_str: &str,
        mode: FinderGrepMode,
        limit: usize,
    ) -> (Vec<PickerItem>, Option<String>) {
        if query_str.trim().is_empty() {
            return (Vec::new(), None);
        }
        let EngineBackend::Fff { shared_picker, .. } = &self.backend else {
            return match &self.backend {
                EngineBackend::BroadRoot(idx) => idx.live_grep_with_mode(query_str, mode, limit),
                EngineBackend::Fff { .. } => unreachable!(),
            };
        };
        let Ok(picker_guard) = shared_picker.read() else {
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
        let items = self.grep_result_to_items(picker, res, limit);
        (items, fallback_err)
    }

    /// Collects all grep matches across all indexed files (up to `max_results`),
    /// paginating via `file_offset` without the interactive preview time budget.
    pub fn live_grep_all(
        &self,
        query_str: &str,
        mode: FinderGrepMode,
        max_results: usize,
    ) -> (Vec<PickerItem>, Option<String>) {
        if query_str.trim().is_empty() || max_results == 0 {
            return (Vec::new(), None);
        }
        let EngineBackend::Fff { shared_picker, .. } = &self.backend else {
            return match &self.backend {
                EngineBackend::BroadRoot(idx) => {
                    idx.live_grep_with_budget(query_str, mode, max_results, Duration::from_secs(2))
                }
                EngineBackend::Fff { .. } => unreachable!(),
            };
        };
        let Ok(picker_guard) = shared_picker.read() else {
            return (Vec::new(), None);
        };
        let Some(picker) = picker_guard.as_ref() else {
            return (Vec::new(), None);
        };

        let parser = QueryParser::default();
        let query = parser.parse(query_str);
        let mut file_offset = 0usize;
        let mut all_items = Vec::new();
        let mut fallback_err = None;

        loop {
            let remaining = max_results.saturating_sub(all_items.len());
            if remaining == 0 {
                break;
            }
            let opts = GrepSearchOptions {
                max_file_size: 2 * 1024 * 1024,
                max_matches_per_file: 200,
                file_offset,
                page_limit: remaining.min(200),
                mode: mode.to_fff(),
                time_budget_ms: 0,
                enforce_time_budget: false,
                ..Default::default()
            };
            let res = picker.grep(&query, &opts);
            if fallback_err.is_none() {
                fallback_err = res.regex_fallback_error.clone();
            }
            let next_offset = res.next_file_offset;
            all_items.extend(self.grep_result_to_items(picker, res, remaining));
            if next_offset == 0 || next_offset <= file_offset {
                break;
            }
            file_offset = next_offset;
        }
        (all_items, fallback_err)
    }

    /// Performs plain-text live grep across indexed files.
    pub fn live_grep(&self, query_str: &str, limit: usize) -> Vec<PickerItem> {
        self.live_grep_with_mode(query_str, FinderGrepMode::Plain, limit)
            .0
    }

    /// Records file access into LMDB frecency tracker so frequently opened files rank higher.
    pub fn record_file_open(&self, path: &Path) {
        if let EngineBackend::Fff {
            shared_frecency, ..
        } = &self.backend
            && let Ok(guard) = shared_frecency.read()
            && let Some(frec) = guard.as_ref()
        {
            let _ = frec.track_access(path);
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
    scored.sort_by_key(|b| std::cmp::Reverse(b.0));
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
                    for c in chars.by_ref() {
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

const MAX_DIR_PREVIEW_SCAN: usize = 512;

fn directory_preview(path: &Path, title: String, max_lines: usize) -> PreviewData {
    let Ok(read_dir) = std::fs::read_dir(path) else {
        return PreviewData {
            title,
            lines: vec!["(unreadable directory)".to_string()],
            start_line: None,
            highlight_line: None,
        };
    };
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    let mut truncated = false;
    for (seen, entry) in read_dir.flatten().enumerate() {
        if seen >= MAX_DIR_PREVIEW_SCAN {
            truncated = true;
            break;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_dir = entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false);
        if is_dir {
            dirs.push(format!("{name}/"));
        } else {
            files.push(name);
        }
    }
    dirs.sort_by_key(|s| s.to_lowercase());
    files.sort_by_key(|s| s.to_lowercase());
    let mut lines: Vec<String> = dirs
        .into_iter()
        .chain(files)
        .take(max_lines.max(1))
        .collect();
    if lines.is_empty() {
        lines.push("(empty directory)".to_string());
    } else if truncated && lines.len() < max_lines {
        lines.push("…".to_string());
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
    if meta.is_dir() {
        return directory_preview(path, title, max_lines);
    }
    if !meta.is_file() {
        return PreviewData {
            title,
            lines: vec!["(not a regular file)".to_string()],
            start_line: None,
            highlight_line: None,
        };
    }
    let file_size = meta.len();

    if vee_image::is_image_path(path) {
        let lines = match vee_image::probe_image_info(path) {
            Ok(info) => vec![format!(
                "{} {}×{} ({})",
                info.format_name,
                info.width,
                info.height,
                vee_image::format_file_size(info.file_size),
            )],
            Err(_) => vec![
                "Image file (unable to read header)".to_string(),
                format!("Size: {}", format_file_size(file_size)),
            ],
        };
        return PreviewData {
            title,
            lines,
            start_line: None,
            highlight_line: None,
        };
    }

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

        // 6. Valid raster image files show format and pixel dimensions in preview
        let img = dir.path().join("logo.png");
        let valid_png: [u8; 77] = [
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 16, 0, 0, 0, 8,
            8, 2, 0, 0, 0, 127, 20, 232, 192, 0, 0, 0, 20, 73, 68, 65, 84, 120, 156, 99, 248, 207,
            192, 64, 18, 34, 77, 245, 168, 6, 34, 17, 0, 36, 198, 127, 129, 222, 74, 125, 162, 0,
            0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
        ];
        std::fs::write(&img, valid_png).unwrap();
        let data = load_preview_data(&make_item(img, true), 50);
        assert!(data.start_line.is_none());
        assert!(
            data.lines[0].contains("PNG 16×8"),
            "expected image dimensions preview, got: {:?}",
            data.lines
        );

        // 7. Directories preview sorted entries (subdirectories with `/` first, then files)
        let sub = dir.path().join("preview_dir");
        std::fs::create_dir_all(sub.join("sub_folder")).unwrap();
        std::fs::write(sub.join("alpha.txt"), "hi").unwrap();
        std::fs::write(sub.join("beta.rs"), "fn main() {}").unwrap();
        let dir_preview = load_preview_data(&make_item(sub, false), 50);
        assert!(dir_preview.start_line.is_none());
        assert_eq!(
            dir_preview.lines,
            vec!["sub_folder/", "alpha.txt", "beta.rs"]
        );
    }

    #[test]
    fn broad_root_index_prunes_virtual_fs_and_supports_find_and_grep() {
        let dir = tempdir().unwrap();
        let root = dir.path();

        // Simulated virtual / heavy dirs that must be pruned
        std::fs::create_dir_all(root.join("proc/123")).unwrap();
        std::fs::write(root.join("proc/123/cmdline"), "should_be_pruned\n").unwrap();
        std::fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
        std::fs::write(root.join("node_modules/pkg/index.js"), "should_be_pruned\n").unwrap();

        // Real files that must be indexed and searchable
        std::fs::create_dir_all(root.join("etc")).unwrap();
        std::fs::write(root.join("etc/hosts"), "127.0.0.1 localhost\n").unwrap();
        std::fs::create_dir_all(root.join("opt/app")).unwrap();
        std::fs::write(root.join("opt/app/config.toml"), "needle = \"found_123\"\n").unwrap();
        std::fs::write(root.join("opt/app/blob.png"), b"\x89PNG\r\n\x1a\n\x00\x00").unwrap();

        let idx = BroadRootIndex::spawn(root.to_path_buf());
        assert!(idx.wait_for_initial_scan(Duration::from_secs(5)));

        let all = idx.find_files("", 50);
        assert!(all.iter().any(|i| i.display == "etc/hosts"));
        assert!(all.iter().any(|i| i.display == "opt/app/config.toml"));
        assert!(!all.iter().any(|i| i.display.starts_with("proc/")));
        assert!(!all.iter().any(|i| i.display.starts_with("node_modules/")));

        // Fuzzy search ranks matching basename
        let hits = idx.find_files("cfg", 10);
        assert_eq!(
            hits.first().map(|i| i.display.as_str()),
            Some("opt/app/config.toml")
        );

        // Live grep plain, regex, and invalid-regex fallback; skips binaries
        let (plain, err) = idx.live_grep_with_mode("found_123", FinderGrepMode::Plain, 10);
        assert!(err.is_none());
        assert_eq!(plain.len(), 1);
        assert_eq!(
            plain[0].relative_path.as_deref(),
            Some("opt/app/config.toml")
        );

        let (rx, err) = idx.live_grep_with_mode(r"found_\d+", FinderGrepMode::Regex, 10);
        assert!(err.is_none());
        assert_eq!(rx.len(), 1);

        let (_, bad_err) = idx.live_grep_with_mode("[invalid", FinderGrepMode::Regex, 10);
        assert!(bad_err.is_some());
    }

    #[test]
    fn fff_engine_accepts_home_and_filesystem_root_without_refusal() {
        // Home directory initializes cleanly without error
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from)
            && home.is_dir()
        {
            let eng = FffEngine::new(&home, None);
            assert!(
                eng.is_ok(),
                "FffEngine must accept home directory ~, got: {:?}",
                eng.err()
            );
        }

        // Filesystem root `/` initializes cleanly using BroadRootIndex and drops cleanly
        #[cfg(unix)]
        {
            let eng = FffEngine::new("/", None);
            assert!(
                eng.is_ok(),
                "FffEngine must accept filesystem root /, got: {:?}",
                eng.err()
            );
        }
    }

    #[test]
    fn find_files_all_and_live_grep_all_exceed_interactive_page_caps() {
        let dir = tempfile::tempdir().unwrap();
        // Create 125 files (> interactive FindFiles cap of 100), each with 2 grep matches (= 250 > 200 cap).
        for i in 0..125 {
            let p = dir.path().join(format!("item_{i:03}.rs"));
            std::fs::write(
                &p,
                format!("fn alpha_{i}() {{ let needle_token = 1; }}\nfn beta_{i}() {{ let needle_token = 2; }}\n"),
            )
            .unwrap();
        }
        let eng = FffEngine::new(dir.path(), None).unwrap();
        assert!(eng.wait_for_initial_scan(Duration::from_secs(5)));

        let preview_files = eng.find_files("item_", None, 100);
        assert_eq!(preview_files.len(), 100);

        let all_files = eng.find_files_all("item_", None, 10_000);
        assert_eq!(
            all_files.len(),
            125,
            "find_files_all must return all matching files beyond 100-item preview cap"
        );

        let (all_grep, err) = eng.live_grep_all("needle_token", FinderGrepMode::Plain, 10_000);
        assert!(err.is_none());
        assert_eq!(
            all_grep.len(),
            250,
            "live_grep_all must paginate and return all matches beyond 200-match preview cap"
        );
    }
}
