pub mod archive;
pub mod mutator;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

pub use archive::{
    ArchiveEntry, ArchiveKind, ArchiveLineTarget, ArchiveView, archive_stem, create_archive,
    detect_archive, is_archive, list_archive_entries, read_archive_file, unpack_archive,
};
pub use mutator::{
    OilDiff, ParseError, ParsedLine, create_actions_from_diffs, enforce_action_order, parse_buffer,
    parse_line, try_plan_multi_buffer_operations,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Dir,
    Symlink,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OilEntry {
    pub id: u32,
    pub name: String,
    pub kind: EntryKind,
    pub link_target: Option<String>,
    pub link_is_dir: bool,
    pub link_is_broken: bool,
}

/// Filesystem operations planned by diffing an edited `oil` buffer against its original snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FsOp {
    CreateFile(PathBuf),
    CreateDir(PathBuf),
    CreateSymlink { path: PathBuf, target: PathBuf },
    Rename { from: PathBuf, to: PathBuf },
    Copy { from: PathBuf, to: PathBuf },
    Delete { path: PathBuf, is_dir: bool },
}

impl FsOp {
    pub fn describe(&self, base: &Path) -> String {
        let rel = |p: &Path| {
            p.strip_prefix(base)
                .unwrap_or(p)
                .to_string_lossy()
                .into_owned()
        };
        match self {
            FsOp::CreateFile(p) => format!("CREATE FILE  {}", rel(p)),
            FsOp::CreateDir(p) => format!("CREATE DIR   {}/", rel(p)),
            FsOp::CreateSymlink { path, target } => {
                format!("CREATE LINK  {} -> {}", rel(path), target.display())
            }
            FsOp::Rename { from, to } => format!("MOVE/RENAME  {} -> {}", rel(from), rel(to)),
            FsOp::Copy { from, to } => format!("COPY         {} -> {}", rel(from), rel(to)),
            FsOp::Delete { path, is_dir } => {
                if *is_dir {
                    format!("DELETE DIR   {}/", rel(path))
                } else {
                    format!("DELETE FILE  {}", rel(path))
                }
            }
        }
    }
}

/// Global entry cache across all open oil buffers (mirrors `oil.nvim/lua/oil/cache.lua`).
///
/// Assigning globally unique monotonic IDs across directories ensures that cutting (`dd`) or
/// copying (`yy`) a line from directory A and pasting (`p`) it into directory B unambiguously
/// resolves to the source entry in directory A — never colliding with entries in directory B.
#[derive(Debug, Clone)]
pub struct OilCache {
    next_id: u32,
    dir_entries: HashMap<PathBuf, HashMap<String, OilEntry>>,
    entries_by_id: HashMap<u32, OilEntry>,
    parent_dir_by_id: HashMap<u32, PathBuf>,
}

impl Default for OilCache {
    fn default() -> Self {
        Self::new()
    }
}

impl OilCache {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            dir_entries: HashMap::new(),
            entries_by_id: HashMap::new(),
            parent_dir_by_id: HashMap::new(),
        }
    }

    pub fn clear(&mut self) {
        self.next_id = 1;
        self.dir_entries.clear();
        self.entries_by_id.clear();
        self.parent_dir_by_id.clear();
    }

    /// Returns the zero-padding width for formatted IDs (`>= 3`, matching `oil.nvim`).
    pub fn id_width(&self) -> usize {
        let digits = self.next_id.to_string().len();
        digits.max(3)
    }

    /// Formats an entry ID like `/001` (or wider if `next_id >= 1000`).
    pub fn format_id(&self, id: u32) -> String {
        format!("/{:0width$}", id, width = self.id_width())
    }

    pub fn get_entry_by_id(&self, id: u32) -> Option<&OilEntry> {
        self.entries_by_id.get(&id)
    }

    pub fn get_parent_dir(&self, id: u32) -> Option<&Path> {
        self.parent_dir_by_id.get(&id).map(PathBuf::as_path)
    }

    pub fn list_dir(&self, dir: &Path) -> Option<&HashMap<String, OilEntry>> {
        self.dir_entries.get(dir)
    }

    /// Registers a synthetic entry directly into the cache (useful for unit tests and in-memory
    /// diff/mutator testing, mirroring `oil.cache.create_and_store_entry`).
    pub fn create_and_store_entry(
        &mut self,
        parent_dir: impl AsRef<Path>,
        name: impl Into<String>,
        kind: EntryKind,
        link_target: Option<String>,
        link_is_dir: bool,
    ) -> OilEntry {
        let parent_dir = parent_dir.as_ref().to_path_buf();
        let name = name.into();
        if let Some(existing) = self.dir_entries.get(&parent_dir).and_then(|m| m.get(&name)) {
            return existing.clone();
        }
        let id = self.next_id;
        self.next_id += 1;
        let entry = OilEntry {
            id,
            name: name.clone(),
            kind,
            link_target,
            link_is_dir,
            link_is_broken: false,
        };
        self.dir_entries
            .entry(parent_dir.clone())
            .or_default()
            .insert(name, entry.clone());
        self.entries_by_id.insert(id, entry.clone());
        self.parent_dir_by_id.insert(id, parent_dir);
        entry
    }

    /// Opens or refreshes a directory view from disk, preserving existing entry IDs for
    /// unchanged names in `dir` and removing IDs for entries that no longer exist in `dir`.
    pub fn open_view(&mut self, dir: impl AsRef<Path>, show_hidden: bool) -> Result<OilView> {
        let dir = vee_core::path::canonicalize_path(dir.as_ref());

        let mut raw = Vec::new();
        for entry in fs::read_dir(&dir).with_context(|| format!("reading dir {}", dir.display()))? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let meta = entry.file_type()?;
            let (kind, link_target, link_is_dir, link_is_broken) = if meta.is_symlink() {
                let entry_path = entry.path();
                let target = fs::read_link(&entry_path)
                    .ok()
                    .map(|p| vee_core::path::display_path(&p));
                let target_meta = fs::metadata(&entry_path);
                let target_is_dir = target_meta.as_ref().is_ok_and(|m| m.is_dir());
                let target_is_broken = target_meta.is_err();
                (EntryKind::Symlink, target, target_is_dir, target_is_broken)
            } else if meta.is_dir() {
                (EntryKind::Dir, None, false, false)
            } else {
                (EntryKind::File, None, false, false)
            };
            raw.push((name, kind, link_target, link_is_dir, link_is_broken));
        }

        // Directories (including symlinks to directories) first, then files, alphabetically (matching oil.nvim)
        raw.sort_by(|a, b| {
            let a_dir = a.1 == EntryKind::Dir || (a.1 == EntryKind::Symlink && a.3);
            let b_dir = b.1 == EntryKind::Dir || (b.1 == EntryKind::Symlink && b.3);
            b_dir.cmp(&a_dir).then_with(|| a.0.cmp(&b.0))
        });

        // begin_update_url / end_update_url semantics: preserve IDs for entries still in `dir`,
        // assign fresh globally unique IDs to new ones, and evict vanished ones from `dir`.
        let mut prev_dir_map = self.dir_entries.remove(&dir).unwrap_or_default();
        let mut new_dir_map = HashMap::with_capacity(raw.len());
        let mut visible_entries = Vec::with_capacity(raw.len());

        for (name, kind, link_target, link_is_dir, link_is_broken) in raw {
            let id = if let Some(prev) = prev_dir_map.remove(&name) {
                prev.id
            } else {
                let id = self.next_id;
                self.next_id += 1;
                id
            };
            let entry = OilEntry {
                id,
                name: name.clone(),
                kind,
                link_target,
                link_is_dir,
                link_is_broken,
            };
            self.entries_by_id.insert(id, entry.clone());
            self.parent_dir_by_id.insert(id, dir.clone());
            new_dir_map.insert(name.clone(), entry.clone());
            if show_hidden || !name.starts_with('.') {
                visible_entries.push(entry);
            }
        }

        for (_, removed) in prev_dir_map {
            self.entries_by_id.remove(&removed.id);
            self.parent_dir_by_id.remove(&removed.id);
        }
        self.dir_entries.insert(dir.clone(), new_dir_map);

        Ok(OilView {
            dir,
            show_hidden,
            entries: visible_entries,
            id_width: self.id_width(),
        })
    }

    /// Plans validated, dependency-ordered filesystem operations across one or more oil buffers.
    pub fn try_plan_multi_buffer_operations(
        &self,
        buffers: &[(&OilView, &str)],
    ) -> Result<Vec<FsOp>> {
        mutator::try_plan_multi_buffer_operations(self, buffers)
    }
}

/// Snapshot of a directory rendered as an editable text buffer (`oil.nvim` philosophy).
#[derive(Debug, Clone)]
pub struct OilView {
    pub dir: PathBuf,
    pub show_hidden: bool,
    pub entries: Vec<OilEntry>,
    pub id_width: usize,
}

impl OilView {
    /// Opens a standalone `OilView` with local IDs starting at 1.
    /// Prefer `OilCache::open_view` when multiple oil buffers may be open simultaneously.
    pub fn open(dir: impl AsRef<Path>, show_hidden: bool) -> Result<Self> {
        let mut cache = OilCache::new();
        cache.open_view(dir, show_hidden)
    }

    /// Renders the directory listing into editable buffer text (without a trailing newline).
    /// Format: `../` at top (when parent exists), then `/001 dirname/` or `/002 filename`
    /// (stable IDs allow copy/rename/move/delete).
    pub fn render_buffer_text(&self) -> String {
        let width = self.id_width.max(3);
        let mut lines = Vec::with_capacity(self.entries.len() + 1);
        if self.dir.parent().is_some() {
            lines.push("../".to_string());
        }
        for e in &self.entries {
            match (&e.kind, &e.link_target) {
                (EntryKind::Dir, _) => {
                    lines.push(format!("/{:0width$} {}/", e.id, e.name, width = width));
                }
                (EntryKind::Symlink, Some(target)) => {
                    if e.link_is_dir {
                        if target.ends_with('/') {
                            lines.push(format!(
                                "/{:0width$} {}/ -> {}",
                                e.id,
                                e.name,
                                target,
                                width = width
                            ));
                        } else {
                            lines.push(format!(
                                "/{:0width$} {}/ -> {}/",
                                e.id,
                                e.name,
                                target,
                                width = width
                            ));
                        }
                    } else {
                        lines.push(format!(
                            "/{:0width$} {} -> {}",
                            e.id,
                            e.name,
                            target,
                            width = width
                        ));
                    }
                }
                _ => {
                    lines.push(format!("/{:0width$} {}", e.id, e.name, width = width));
                }
            }
        }
        lines.join("\n")
    }

    /// Resolves the path of the entry on `line_idx` (for `<CR>` / `l`).
    pub fn path_at_line(&self, buffer_text: &str, line_idx: usize) -> Option<(PathBuf, EntryKind)> {
        let line = buffer_text.lines().nth(line_idx)?.trim();
        if line.is_empty() {
            return None;
        }
        let (_id, name, is_dir_syntax, _link_target) = parse_oil_line(line);
        let clean = name.trim_end_matches('/');
        if clean.is_empty() {
            return None;
        }
        if clean == ".." {
            let parent = self.dir.parent().unwrap_or(&self.dir).to_path_buf();
            return Some((parent, EntryKind::Dir));
        }
        let path = vee_core::path::join_path(&self.dir, clean);
        let kind = if path.is_dir() || is_dir_syntax {
            EntryKind::Dir
        } else {
            EntryKind::File
        };
        Some((path, kind))
    }

    /// Builds a temporary `OilCache` populated with this view's entries (for standalone planning).
    fn local_cache(&self) -> OilCache {
        let mut cache = OilCache::new();
        let mut dir_map = HashMap::with_capacity(self.entries.len());
        let mut max_id = 0u32;
        for e in &self.entries {
            max_id = max_id.max(e.id);
            cache.entries_by_id.insert(e.id, e.clone());
            cache.parent_dir_by_id.insert(e.id, self.dir.clone());
            dir_map.insert(e.name.clone(), e.clone());
        }
        cache.next_id = max_id + 1;
        cache.dir_entries.insert(self.dir.clone(), dir_map);
        cache
    }

    /// Diffs the edited buffer text against this single view's snapshot and plans atomic `FsOp`s.
    /// For multi-buffer moves/copies across directories, use `OilCache::try_plan_multi_buffer_operations`.
    pub fn try_plan_operations(&self, buffer_text: &str) -> Result<Vec<FsOp>> {
        let cache = self.local_cache();
        cache.try_plan_multi_buffer_operations(&[(self, buffer_text)])
    }

    /// Convenience wrapper around `try_plan_operations` for callers that ignore validation errors.
    pub fn plan_operations(&self, buffer_text: &str) -> Vec<FsOp> {
        self.try_plan_operations(buffer_text).unwrap_or_default()
    }

    /// Returns the 0-based line indices of all unsaved/new/copied/moved/renamed entries
    /// in `buffer_text` relative to this view's original directory snapshot.
    pub fn unsaved_line_indices(&self, buffer_text: &str) -> HashSet<usize> {
        let orig_by_id: HashMap<u32, &OilEntry> = self.entries.iter().map(|e| (e.id, e)).collect();
        let mut seen_matching_ids: HashSet<u32> = HashSet::new();
        let mut unsaved = HashSet::new();

        for (line_idx, raw_line) in buffer_text.lines().enumerate() {
            let trimmed = raw_line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let (id, name, is_dir_syntax, link_target) = parse_oil_line(raw_line);
            if name.is_empty() || matches!(name, ".." | "../" | "." | "./" | "/") {
                continue;
            }
            let Some(entry_id) = id else {
                // Brand-new entry without an `/NNN ` ID prefix
                unsaved.insert(line_idx);
                continue;
            };
            let Some(orig) = orig_by_id.get(&entry_id) else {
                // ID from another oil directory (cross-dir move or copy target)
                unsaved.insert(line_idx);
                continue;
            };

            let clean_name = name.trim_end_matches('/');
            let orig_is_dir = orig.kind == EntryKind::Dir
                || (orig.kind == EntryKind::Symlink && orig.link_is_dir);
            let orig_target = orig.link_target.as_deref().map(|t| t.trim_end_matches('/'));
            let cur_target = link_target.map(|t| t.trim_end_matches('/'));
            let matches_orig = clean_name == orig.name
                && is_dir_syntax == orig_is_dir
                && cur_target == orig_target;

            if !matches_orig {
                // In-place rename or renamed copy target
                unsaved.insert(line_idx);
            } else if !seen_matching_ids.insert(entry_id) {
                // Unrenamed duplicate ID in the same directory (e.g. immediately after `yy` + `p`)
                unsaved.insert(line_idx);
            }
        }

        unsaved
    }

    /// Fast path for clean (unmodified) oil buffers: returns 0-based line indices of
    /// broken/dangling symlinks without scanning buffer text or touching the filesystem.
    /// Returns `None` when no entries are broken symlinks (zero allocations).
    pub fn broken_symlink_line_indices_clean(&self) -> Option<HashSet<usize>> {
        let offset = usize::from(self.dir.parent().is_some());
        let mut broken: Option<HashSet<usize>> = None;
        for (idx, e) in self.entries.iter().enumerate() {
            if e.kind == EntryKind::Symlink && e.link_is_broken {
                broken.get_or_insert_with(HashSet::new).insert(idx + offset);
            }
        }
        broken
    }

    /// Returns the 0-based line indices of all symlinks in `buffer_text` that point to a
    /// non-existent target (both existing broken symlinks from the directory snapshot and
    /// newly typed or retargeted symlinks whose resolved target does not exist on disk).
    pub fn broken_symlink_line_indices(&self, buffer_text: &str) -> HashSet<usize> {
        let orig_by_id: HashMap<u32, &OilEntry> = self.entries.iter().map(|e| (e.id, e)).collect();
        let mut broken = HashSet::new();

        for (line_idx, raw_line) in buffer_text.lines().enumerate() {
            let (id, name, _is_dir_syntax, link_target) = parse_oil_line(raw_line);
            let Some(target) = link_target else {
                continue;
            };
            if name.trim_end_matches('/').is_empty() {
                continue;
            }
            if let Some(entry_id) = id
                && let Some(orig) = orig_by_id.get(&entry_id)
                && orig.kind == EntryKind::Symlink
            {
                let orig_target = orig.link_target.as_deref().map(|t| t.trim_end_matches('/'));
                let cur_target = target.trim_end_matches('/');
                if orig_target == Some(cur_target) {
                    if orig.link_is_broken {
                        broken.insert(line_idx);
                    }
                    continue;
                }
            }

            let target_path = Path::new(target);
            let resolved = if target_path.is_absolute() {
                target_path.to_path_buf()
            } else {
                vee_core::path::join_path(&self.dir, target_path)
            };
            if fs::metadata(&resolved).is_err() {
                broken.insert(line_idx);
            }
        }

        broken
    }
}

fn parse_oil_line(line: &str) -> (Option<u32>, &str, bool, Option<&str>) {
    let (id, body) = if let Some(rest) = line.strip_prefix('/')
        && let Some((id_str, name_part)) = rest.split_once(' ')
        && let Ok(id) = id_str.parse::<u32>()
    {
        (Some(id), name_part.trim())
    } else {
        (None, line.trim())
    };

    if let Some((lhs, rhs)) = body.split_once(" -> ") {
        let name = lhs.trim();
        let target = rhs.trim();
        let is_dir = name.ends_with('/');
        if !target.is_empty() {
            return (id, name, is_dir, Some(target));
        }
        return (id, name, is_dir, None);
    }

    let is_dir = body.ends_with('/');
    (id, body, is_dir, None)
}

/// Executes a planned sequence of filesystem operations.
pub fn execute_operations(ops: &[FsOp]) -> Result<()> {
    tracing::info!(
        target: "vee_oil",
        count = ops.len(),
        "executing oil filesystem operations"
    );
    execute_operations_inner(ops).inspect_err(|e| {
        tracing::error!(
            target: "vee_oil",
            error = %e,
            "oil filesystem operation failed"
        );
    })
}

fn execute_operations_inner(ops: &[FsOp]) -> Result<()> {
    for op in ops {
        match op {
            FsOp::CreateDir(p) => {
                if p.symlink_metadata().is_ok() {
                    anyhow::bail!("directory {} already exists", p.display());
                }
                fs::create_dir_all(p)
                    .with_context(|| format!("creating directory {}", p.display()))?;
            }
            FsOp::CreateFile(p) => {
                if let Some(parent) = p.parent() {
                    fs::create_dir_all(parent)?;
                }
                if p.symlink_metadata().is_ok() {
                    anyhow::bail!("file {} already exists", p.display());
                }
                fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(p)
                    .with_context(|| format!("creating file {}", p.display()))?;
            }
            FsOp::CreateSymlink { path, target } => {
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent)?;
                }
                if path.symlink_metadata().is_ok() {
                    anyhow::bail!("symlink {} already exists", path.display());
                }
                create_symlink(target, path).with_context(|| {
                    format!(
                        "creating symlink {} -> {}",
                        path.display(),
                        target.display()
                    )
                })?;
            }
            FsOp::Rename { from, to } => {
                if let Some(parent) = to.parent() {
                    fs::create_dir_all(parent)?;
                }
                if let Err(err) = fs::rename(from, to) {
                    // Cross-device move (EXDEV): fall back to copy + remove.
                    let is_cross_device = err.kind() == std::io::ErrorKind::CrossesDevices
                        || err.raw_os_error() == Some(18);
                    if is_cross_device {
                        copy_entry(from, to)?;
                        let meta = from.symlink_metadata()?;
                        if meta.file_type().is_symlink() || !meta.is_dir() {
                            fs::remove_file(from)?;
                        } else {
                            fs::remove_dir_all(from)?;
                        }
                    } else {
                        return Err(err).with_context(|| {
                            format!("renaming {} -> {}", from.display(), to.display())
                        });
                    }
                }
            }
            FsOp::Copy { from, to } => {
                if let Some(parent) = to.parent() {
                    fs::create_dir_all(parent)?;
                }
                copy_entry(from, to)?;
            }
            FsOp::Delete { path, is_dir } => {
                let Ok(meta) = path.symlink_metadata() else {
                    continue;
                };
                if meta.file_type().is_symlink() {
                    #[cfg(windows)]
                    let res = if meta.is_dir() {
                        fs::remove_dir(path)
                    } else {
                        fs::remove_file(path).or_else(|_| fs::remove_dir(path))
                    };
                    #[cfg(not(windows))]
                    let res = fs::remove_file(path);
                    res.with_context(|| format!("deleting symlink {}", path.display()))?;
                } else if *is_dir || meta.is_dir() {
                    fs::remove_dir_all(path)
                        .with_context(|| format!("deleting dir {}", path.display()))?;
                } else {
                    fs::remove_file(path)
                        .with_context(|| format!("deleting file {}", path.display()))?;
                }
            }
        }
    }
    Ok(())
}

fn copy_entry(from: &Path, to: &Path) -> Result<()> {
    if from
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_symlink())
    {
        let target =
            fs::read_link(from).with_context(|| format!("reading symlink {}", from.display()))?;
        create_symlink(&target, to).with_context(|| {
            format!(
                "copying symlink {} -> {} (target {})",
                from.display(),
                to.display(),
                target.display()
            )
        })?;
    } else if from.is_dir() {
        copy_dir_recursive(from, to)?;
    } else {
        fs::copy(from, to)
            .with_context(|| format!("copying {} -> {}", from.display(), to.display()))?;
    }
    Ok(())
}

fn create_symlink(target: &Path, path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, path)
    }
    #[cfg(windows)]
    {
        let os_target = vee_core::path::to_os_path(target);
        let resolved = if target.is_relative() {
            path.parent()
                .map(|p| p.join(target))
                .unwrap_or_else(|| target.to_path_buf())
        } else {
            target.to_path_buf()
        };
        if resolved.is_dir() {
            std::os::windows::fs::symlink_dir(&os_target, path)
        } else {
            std::os::windows::fs::symlink_file(&os_target, path)
        }
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let dst_path = dst.join(entry.file_name());
        if ty.is_symlink() {
            let target = fs::read_link(entry.path())?;
            create_symlink(&target, &dst_path)?;
        } else if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &dst_path)?;
        } else {
            fs::copy(entry.path(), dst_path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn oil_create_rename_swap_copy_delete() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("alpha.txt"), "A").unwrap();
        fs::write(dir.path().join("beta.txt"), "B").unwrap();
        fs::write(dir.path().join("drop.txt"), "D").unwrap();

        let view = OilView::open(dir.path(), false).unwrap();
        let text = view.render_buffer_text();
        assert!(text.contains("/001 alpha.txt"));
        assert!(text.contains("/002 beta.txt"));
        assert!(text.contains("/003 drop.txt"));

        // Swap alpha <-> beta, copy alpha to gamma, delete drop, create newdir/ & fresh.rs
        let edited = "\
/001 beta.txt
/002 alpha.txt
/001 gamma.txt
newdir/
nested/fresh.rs
";
        let ops = view.plan_operations(edited);
        execute_operations(&ops).unwrap();

        assert_eq!(
            fs::read_to_string(dir.path().join("beta.txt")).unwrap(),
            "A"
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("alpha.txt")).unwrap(),
            "B"
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("gamma.txt")).unwrap(),
            "A"
        );
        assert!(!dir.path().join("drop.txt").exists());
        assert!(dir.path().join("newdir").is_dir());
        assert!(dir.path().join("nested/fresh.rs").is_file());
    }

    #[test]
    fn oil_parent_directory_entry_navigation_and_safety() {
        let parent = tempdir().unwrap();
        let child = parent.path().join("sub");
        fs::create_dir(&child).unwrap();
        fs::write(child.join("file.txt"), "hi").unwrap();

        let view = OilView::open(&child, false).unwrap();
        let text = view.render_buffer_text();
        assert!(text.starts_with("../\n"));
        assert!(text.contains("/001 file.txt"));

        // Selecting line 0 (`../`) resolves to the canonicalized parent directory
        let (target, kind) = view.path_at_line(&text, 0).unwrap();
        assert_eq!(kind, EntryKind::Dir);
        assert_eq!(target, vee_core::path::canonicalize_path(parent.path()));

        // Planning operations with `../` present or removed produces zero ops
        assert!(view.plan_operations(&text).is_empty());
        let without_dotdot = text.strip_prefix("../\n").unwrap();
        assert!(view.plan_operations(without_dotdot).is_empty());
    }

    #[test]
    fn oil_render_has_no_trailing_newline() {
        let dir = tempdir().unwrap();
        let empty_view = OilView::open(dir.path(), false).unwrap();
        let empty_text = empty_view.render_buffer_text();
        assert_eq!(empty_text, "../");
        assert!(!empty_text.ends_with('\n'));

        fs::write(dir.path().join("a.rs"), "").unwrap();
        fs::create_dir(dir.path().join("sub")).unwrap();
        let view = OilView::open(dir.path(), false).unwrap();
        let text = view.render_buffer_text();
        assert_eq!(text, "../\n/001 sub/\n/002 a.rs");
        assert!(!text.ends_with('\n'));
    }

    #[cfg(unix)]
    #[test]
    fn oil_symlink_render_navigate_and_mutate() {
        use std::os::unix::fs::symlink;

        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("real_dir")).unwrap();
        fs::write(root.join("real_dir/inside.txt"), "inside").unwrap();
        fs::write(root.join("target.rs"), "fn main() {}").unwrap();
        symlink("real_dir", root.join("dir_link")).unwrap();
        symlink("target.rs", root.join("file_link")).unwrap();
        symlink("missing.txt", root.join("broken_link")).unwrap();

        let view = OilView::open(root, false).unwrap();
        let text = view.render_buffer_text();

        // Directory symlinks sort with directories and include trailing `/` on both name and target
        assert_eq!(
            text,
            "../\n/001 dir_link/ -> real_dir/\n/002 real_dir/\n/003 broken_link -> missing.txt\n/004 file_link -> target.rs\n/005 target.rs"
        );

        // Unedited buffer produces zero operations
        assert!(view.plan_operations(&text).is_empty());

        // Navigation (<CR>): dir_link resolves to Dir, file_link resolves to File
        let (dir_target, dir_kind) = view.path_at_line(&text, 1).unwrap();
        assert_eq!(dir_kind, EntryKind::Dir);
        assert_eq!(
            dir_target,
            vee_core::path::join_path(vee_core::path::canonicalize_path(root), "dir_link")
        );

        let (file_target, file_kind) = view.path_at_line(&text, 4).unwrap();
        assert_eq!(file_kind, EntryKind::File);
        assert_eq!(
            file_target,
            vee_core::path::join_path(vee_core::path::canonicalize_path(root), "file_link")
        );

        // Mutate:
        // - Delete dir_link (must unlink symlink, NOT delete real_dir!)
        // - Delete broken_link (must delete orphan symlink!)
        // - Retarget file_link -> real_dir/inside.txt
        // - Copy file_link to copied_link with original target? Let's test rename + copy + create!
        let edited = "\
../
/002 real_dir/
/004 renamed_file_link -> target.rs
/004 copied_file_link -> target.rs
/005 target.rs
brand_new_link -> target.rs
";
        let ops = view.plan_operations(edited);
        execute_operations(&ops).unwrap();

        // dir_link unlinked, real_dir and its contents untouched
        assert!(root.join("dir_link").symlink_metadata().is_err());
        assert!(root.join("real_dir/inside.txt").is_file());
        // broken_link deleted
        assert!(root.join("broken_link").symlink_metadata().is_err());
        // file_link renamed and copied as symlinks
        assert!(root.join("file_link").symlink_metadata().is_err());
        assert_eq!(
            fs::read_link(root.join("renamed_file_link")).unwrap(),
            PathBuf::from("target.rs")
        );
        assert_eq!(
            fs::read_link(root.join("copied_file_link")).unwrap(),
            PathBuf::from("target.rs")
        );
        // brand_new_link created as symlink
        assert_eq!(
            fs::read_link(root.join("brand_new_link")).unwrap(),
            PathBuf::from("target.rs")
        );

        // Now test retargeting an existing symlink in-place
        let view2 = OilView::open(root, false).unwrap();
        let text2 = view2.render_buffer_text();
        let edited2 = text2.replace(
            "brand_new_link -> target.rs",
            "brand_new_link -> real_dir/inside.txt",
        );
        let ops2 = view2.plan_operations(&edited2);
        execute_operations(&ops2).unwrap();
        assert_eq!(
            fs::read_link(root.join("brand_new_link")).unwrap(),
            PathBuf::from("real_dir/inside.txt")
        );
    }

    #[test]
    fn oil_rejects_duplicate_and_existing_files_dirs_and_symlinks() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("a.txt"), "a").unwrap();
        fs::write(root.join("b.txt"), "b").unwrap();
        fs::create_dir(root.join("sub")).unwrap();
        fs::write(root.join(".hidden"), "secret").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("a.txt", root.join(".hidden_link")).unwrap();

        let view = OilView::open(root, false).unwrap();
        let base = view.render_buffer_text();

        // 1. Duplicate new file lines
        let dup_new = format!("{base}\nnew.txt\nnew.txt\n");
        let err = view.try_plan_operations(&dup_new).unwrap_err().to_string();
        assert!(
            err.contains("duplicate"),
            "expected duplicate error, got: {err}"
        );

        // 2. New file with same name as existing file in buffer
        let dup_existing = format!("{base}\na.txt\n");
        let err = view
            .try_plan_operations(&dup_existing)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("duplicate"),
            "expected duplicate error, got: {err}"
        );

        // 3. New dir with same name as existing dir in buffer
        let dup_dir = format!("{base}\nsub/\n");
        let err = view.try_plan_operations(&dup_dir).unwrap_err().to_string();
        assert!(
            err.contains("duplicate"),
            "expected duplicate error, got: {err}"
        );

        // 4. Creating a hidden file that already exists on disk (not shown in buffer)
        let hidden_file = format!("{base}\n.hidden\n");
        let err = view
            .try_plan_operations(&hidden_file)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("already exists"),
            "expected already exists error, got: {err}"
        );

        // 5. Creating a hidden dir that collides with existing hidden file
        let hidden_dir = format!("{base}\n.hidden/\n");
        let err = view
            .try_plan_operations(&hidden_dir)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("already exists"),
            "expected already exists error, got: {err}"
        );

        // 6. Creating a symlink that already exists on disk
        #[cfg(unix)]
        {
            let hidden_link = format!("{base}\n.hidden_link -> b.txt\n");
            let err = view
                .try_plan_operations(&hidden_link)
                .unwrap_err()
                .to_string();
            assert!(
                err.contains("already exists"),
                "expected already exists error, got: {err}"
            );
        }

        // 7. Rename onto an existing file that was NOT removed
        let rename_collision = base.replace("a.txt", "b.txt");
        let err = view
            .try_plan_operations(&rename_collision)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("duplicate"),
            "expected duplicate error, got: {err}"
        );

        // 8. Swap cycle a.txt <-> b.txt IS allowed because both sources are vacated
        let swap = base
            .replace("a.txt", "__TMP__")
            .replace("b.txt", "a.txt")
            .replace("__TMP__", "b.txt");
        let ops = view.try_plan_operations(&swap).unwrap();
        assert!(!ops.is_empty());

        // 9. execute_operations itself also refuses to overwrite an existing file or dir
        assert!(execute_operations(&[FsOp::CreateFile(root.join("a.txt"))]).is_err());
        assert!(execute_operations(&[FsOp::CreateDir(root.join("sub"))]).is_err());
    }

    #[test]
    fn unsaved_line_indices_detects_new_copy_move_and_rename() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("a.txt"), "a").unwrap();
        fs::write(root.join("b.txt"), "b").unwrap();
        fs::create_dir(root.join("sub")).unwrap();

        let view = OilView::open(root, false).unwrap();
        let base = view.render_buffer_text();
        // Clean view has no unsaved entries
        assert!(view.unsaved_line_indices(&base).is_empty());

        let lines: Vec<&str> = base.lines().collect();
        // lines[0] = "../", lines[1] = "/001 sub/", lines[2] = "/002 a.txt", lines[3] = "/003 b.txt"
        let a_line = lines.iter().find(|l| l.ends_with("a.txt")).unwrap();
        let b_line = lines.iter().find(|l| l.ends_with("b.txt")).unwrap();
        let sub_line = lines.iter().find(|l| l.ends_with("sub/")).unwrap();

        // 1. Brand-new file, cross-dir paste (/999), same-dir duplicate (unrenamed & renamed), in-place rename
        let edited = format!(
            "../\n{sub_line}\n{a_line}\n{a_line}\n{}\n/999 moved.rs\nfresh.rs\n",
            b_line.replace("b.txt", "b_renamed.txt")
        );
        let unsaved = view.unsaved_line_indices(&edited);
        assert!(!unsaved.contains(&0), "../ must not be unsaved");
        assert!(!unsaved.contains(&1), "unchanged sub/ must not be unsaved");
        assert!(
            !unsaved.contains(&2),
            "first unchanged a.txt must not be unsaved"
        );
        assert!(
            unsaved.contains(&3),
            "duplicated a.txt copy must be unsaved"
        );
        assert!(
            unsaved.contains(&4),
            "in-place renamed b_renamed.txt must be unsaved"
        );
        assert!(
            unsaved.contains(&5),
            "cross-dir pasted /999 moved.rs must be unsaved"
        );
        assert!(unsaved.contains(&6), "brand-new fresh.rs must be unsaved");
    }

    #[test]
    fn broken_symlink_detection_and_edited_targets() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("target.rs"), "fn main() {}\n").unwrap();

        #[cfg(unix)]
        let link_ok = std::os::unix::fs::symlink("target.rs", root.join("good_link"))
            .and_then(|_| std::os::unix::fs::symlink("missing.txt", root.join("broken_link")));
        #[cfg(windows)]
        let link_ok = std::os::windows::fs::symlink_file("target.rs", root.join("good_link"))
            .and_then(|_| {
                std::os::windows::fs::symlink_file("missing.txt", root.join("broken_link"))
            });

        if let Err(e) = link_ok {
            if e.kind() == std::io::ErrorKind::PermissionDenied {
                // Unprivileged Windows without Developer Mode: still test edited buffer detection
                let view = OilView::open(root, false).unwrap();
                assert!(view.broken_symlink_line_indices_clean().is_none());
                let edited = "../\nnew_good -> target.rs\nnew_broken -> nope.txt\n";
                let broken = view.broken_symlink_line_indices(edited);
                assert!(!broken.contains(&1));
                assert!(broken.contains(&2));
                return;
            }
            panic!("failed to create test symlinks: {e}");
        }

        let view = OilView::open(root, false).unwrap();
        let broken_entry = view
            .entries
            .iter()
            .find(|e| e.name == "broken_link")
            .expect("broken_link entry");
        let good_entry = view
            .entries
            .iter()
            .find(|e| e.name == "good_link")
            .expect("good_link entry");
        assert!(broken_entry.link_is_broken);
        assert!(!good_entry.link_is_broken);

        let text = view.render_buffer_text();
        let lines: Vec<&str> = text.lines().collect();
        let broken_line = lines
            .iter()
            .position(|l| l.contains("broken_link"))
            .unwrap();
        let good_line = lines.iter().position(|l| l.contains("good_link")).unwrap();

        let clean_broken = view
            .broken_symlink_line_indices_clean()
            .expect("should detect broken symlink");
        assert_eq!(clean_broken, HashSet::from([broken_line]));

        let dirty_broken = view.broken_symlink_line_indices(&text);
        assert_eq!(dirty_broken, HashSet::from([broken_line]));
        assert!(!dirty_broken.contains(&good_line));

        // Retargeting broken_link -> target.rs clears it; retargeting good_link -> nope.rs marks it;
        // brand-new broken symlink is also detected before saving.
        let edited = format!(
            "{}\nnew_broken -> nonexistent.rs\nnew_valid -> target.rs",
            text.replace("broken_link -> missing.txt", "broken_link -> target.rs")
                .replace("good_link -> target.rs", "good_link -> nope.rs")
        );
        let edited_lines: Vec<&str> = edited.lines().collect();
        let edited_broken = view.broken_symlink_line_indices(&edited);
        let new_broken_idx = edited_lines
            .iter()
            .position(|l| l.starts_with("new_broken"))
            .unwrap();
        let new_valid_idx = edited_lines
            .iter()
            .position(|l| l.starts_with("new_valid"))
            .unwrap();
        assert!(!edited_broken.contains(&broken_line));
        assert!(edited_broken.contains(&good_line));
        assert!(edited_broken.contains(&new_broken_idx));
        assert!(!edited_broken.contains(&new_valid_idx));
    }
}
