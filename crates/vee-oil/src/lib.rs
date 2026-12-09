pub mod archive;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

pub use archive::{
    ArchiveEntry, ArchiveKind, ArchiveLineTarget, ArchiveView, archive_stem, create_archive,
    detect_archive, is_archive, list_archive_entries, read_archive_file, unpack_archive,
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

/// Snapshot of a directory rendered as an editable text buffer (`oil.nvim` philosophy).
#[derive(Debug, Clone)]
pub struct OilView {
    pub dir: PathBuf,
    pub show_hidden: bool,
    pub entries: Vec<OilEntry>,
    id_map: HashMap<u32, OilEntry>,
}

impl OilView {
    pub fn open(dir: impl AsRef<Path>, show_hidden: bool) -> Result<Self> {
        let dir = dir
            .as_ref()
            .canonicalize()
            .unwrap_or_else(|_| dir.as_ref().to_path_buf());
        let mut raw = Vec::new();
        for entry in fs::read_dir(&dir).with_context(|| format!("reading dir {}", dir.display()))? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if !show_hidden && name.starts_with('.') {
                continue;
            }
            let meta = entry.file_type()?;
            let (kind, link_target, link_is_dir) = if meta.is_symlink() {
                let entry_path = entry.path();
                let target = fs::read_link(&entry_path)
                    .ok()
                    .map(|p| p.to_string_lossy().into_owned());
                let target_is_dir = fs::metadata(&entry_path).is_ok_and(|m| m.is_dir());
                (EntryKind::Symlink, target, target_is_dir)
            } else if meta.is_dir() {
                (EntryKind::Dir, None, false)
            } else {
                (EntryKind::File, None, false)
            };
            raw.push((name, kind, link_target, link_is_dir));
        }

        // Directories (including symlinks to directories) first, then files, alphabetically (matching oil.nvim)
        raw.sort_by(|a, b| {
            let a_dir = a.1 == EntryKind::Dir || (a.1 == EntryKind::Symlink && a.3);
            let b_dir = b.1 == EntryKind::Dir || (b.1 == EntryKind::Symlink && b.3);
            b_dir.cmp(&a_dir).then_with(|| a.0.cmp(&b.0))
        });

        let mut entries = Vec::with_capacity(raw.len());
        let mut id_map = HashMap::with_capacity(raw.len());
        for (i, (name, kind, link_target, link_is_dir)) in raw.into_iter().enumerate() {
            let id = (i + 1) as u32;
            let e = OilEntry {
                id,
                name,
                kind,
                link_target,
                link_is_dir,
            };
            id_map.insert(id, e.clone());
            entries.push(e);
        }

        Ok(Self {
            dir,
            show_hidden,
            entries,
            id_map,
        })
    }

    /// Renders the directory listing into editable buffer text (without a trailing newline).
    /// Format: `../` at top (when parent exists), then `/001 dirname/` or `/002 filename`
    /// (stable IDs allow copy/rename/move/delete).
    pub fn render_buffer_text(&self) -> String {
        let mut lines = Vec::with_capacity(self.entries.len() + 1);
        if self.dir.parent().is_some() {
            lines.push("../".to_string());
        }
        for e in &self.entries {
            match (&e.kind, &e.link_target) {
                (EntryKind::Dir, _) => {
                    lines.push(format!("/{:03} {}/", e.id, e.name));
                }
                (EntryKind::Symlink, Some(target)) => {
                    if e.link_is_dir {
                        if target.ends_with('/') {
                            lines.push(format!("/{:03} {}/ -> {}", e.id, e.name, target));
                        } else {
                            lines.push(format!("/{:03} {}/ -> {}/", e.id, e.name, target));
                        }
                    } else {
                        lines.push(format!("/{:03} {} -> {}", e.id, e.name, target));
                    }
                }
                _ => {
                    lines.push(format!("/{:03} {}", e.id, e.name));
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
        let path = self.dir.join(clean);
        let kind = if path.is_dir() || is_dir_syntax {
            EntryKind::Dir
        } else {
            EntryKind::File
        };
        Some((path, kind))
    }

    /// Diffs the edited buffer text against the original snapshot and plans atomic `FsOp`s,
    /// returning an error immediately if the buffer contains duplicate target paths or tries
    /// to create/overwrite a file, directory, or symlink that already exists on disk.
    pub fn try_plan_operations(&self, buffer_text: &str) -> Result<Vec<FsOp>> {
        let mut seen_ids: HashMap<u32, Vec<(String, bool, Option<String>)>> = HashMap::new();
        let mut new_entries: Vec<(String, bool, Option<String>)> = Vec::new();
        let mut target_paths: HashSet<PathBuf> = HashSet::new();

        for raw_line in buffer_text.lines() {
            let line = raw_line.trim();
            if line.is_empty() {
                continue;
            }
            let (maybe_id, name, is_dir, link_target) = parse_oil_line(line);
            let clean = normalize_entry_name(name);
            if clean.is_empty() || clean == ".." || clean == "." {
                continue;
            }
            let dest_path = self.dir.join(&clean);
            if !target_paths.insert(dest_path) {
                anyhow::bail!("oil: duplicate entry '{clean}'");
            }
            let link_target = link_target.map(str::to_string);
            if let Some(id) = maybe_id
                && self.id_map.contains_key(&id)
            {
                seen_ids
                    .entry(id)
                    .or_default()
                    .push((clean, is_dir, link_target));
                continue;
            }
            new_entries.push((clean, is_dir, link_target));
        }

        let mut ops = Vec::new();
        let mut vacated_paths: HashSet<PathBuf> = HashSet::new();

        // 1. Deletes: any original ID no longer present in the buffer
        for entry in &self.entries {
            if !seen_ids.contains_key(&entry.id) {
                let path = self.dir.join(&entry.name);
                vacated_paths.insert(path.clone());
                ops.push(FsOp::Delete {
                    path,
                    is_dir: entry.kind == EntryKind::Dir,
                });
            }
        }

        // 2. Renames, Copies, and Symlink target updates
        let mut renames: Vec<(PathBuf, PathBuf)> = Vec::new();
        let mut copies: Vec<(PathBuf, PathBuf)> = Vec::new();
        let mut recreate_links: Vec<(PathBuf, PathBuf)> = Vec::new();

        for (id, targets) in &seen_ids {
            let orig = &self.id_map[id];
            let orig_path = self.dir.join(&orig.name);

            if orig.kind == EntryKind::Symlink {
                let kept_exact = targets.iter().any(|(name, _, lt)| {
                    name == &orig.name
                        && same_link_target(orig.link_target.as_deref(), lt.as_deref())
                });
                if kept_exact {
                    for (name, _, lt) in targets {
                        if name == &orig.name
                            && same_link_target(orig.link_target.as_deref(), lt.as_deref())
                        {
                            continue;
                        }
                        if same_link_target(orig.link_target.as_deref(), lt.as_deref()) {
                            copies.push((orig_path.clone(), self.dir.join(name)));
                        } else if let Some(new_target) = lt {
                            recreate_links.push((
                                self.dir.join(name),
                                PathBuf::from(normalize_link_target(new_target)),
                            ));
                        }
                    }
                } else if let Some((first_name, _, first_lt)) = targets.first() {
                    if same_link_target(orig.link_target.as_deref(), first_lt.as_deref()) {
                        let first_dst = self.dir.join(first_name);
                        renames.push((orig_path.clone(), first_dst.clone()));
                        for (extra_name, _, extra_lt) in targets.iter().skip(1) {
                            if same_link_target(orig.link_target.as_deref(), extra_lt.as_deref()) {
                                copies.push((first_dst.clone(), self.dir.join(extra_name)));
                            } else if let Some(new_target) = extra_lt {
                                recreate_links.push((
                                    self.dir.join(extra_name),
                                    PathBuf::from(normalize_link_target(new_target)),
                                ));
                            }
                        }
                    } else {
                        // Symlink target changed (and possibly renamed as well): delete original and recreate.
                        vacated_paths.insert(orig_path.clone());
                        ops.push(FsOp::Delete {
                            path: orig_path.clone(),
                            is_dir: false,
                        });
                        for (name, is_dir, lt) in targets {
                            if let Some(new_target) = lt {
                                recreate_links.push((
                                    self.dir.join(name),
                                    PathBuf::from(normalize_link_target(new_target)),
                                ));
                            } else {
                                new_entries.push((name.clone(), *is_dir, None));
                            }
                        }
                    }
                }
                continue;
            }

            let kept_original = targets.iter().any(|(name, _, _)| name == &orig.name);
            if kept_original {
                // Any additional occurrence of the same ID is a copy!
                for (name, _, _) in targets {
                    if name != &orig.name {
                        copies.push((orig_path.clone(), self.dir.join(name)));
                    }
                }
            } else if let Some((first_name, _, _)) = targets.first() {
                let first_dst = self.dir.join(first_name);
                renames.push((orig_path.clone(), first_dst.clone()));
                for (extra_name, _, _) in targets.iter().skip(1) {
                    copies.push((first_dst.clone(), self.dir.join(extra_name)));
                }
            }
        }

        // All rename sources are vacated as part of this batch (allowing cycles like a <-> b).
        for (from, _) in &renames {
            vacated_paths.insert(from.clone());
        }

        // Reject any destination that already exists on disk unless vacated in this batch.
        let check_not_exists = |dst: &Path| -> Result<()> {
            if !vacated_paths.contains(dst) && dst.symlink_metadata().is_ok() {
                let rel = dst.strip_prefix(&self.dir).unwrap_or(dst);
                anyhow::bail!("oil: '{}' already exists", rel.display());
            }
            Ok(())
        };

        for (_, to) in &renames {
            check_not_exists(to)?;
        }
        for (_, to) in &copies {
            check_not_exists(to)?;
        }
        for (path, _) in &recreate_links {
            check_not_exists(path)?;
        }
        for (name, _, _) in &new_entries {
            check_not_exists(&self.dir.join(name))?;
        }

        // Handle rename cycles (e.g. a -> b and b -> a) safely via temporary paths
        let rename_sources: HashSet<PathBuf> = renames.iter().map(|(f, _)| f.clone()).collect();
        let mut temp_renames = Vec::new();
        let mut final_renames = Vec::new();

        for (i, (from, to)) in renames.into_iter().enumerate() {
            if rename_sources.contains(&to) {
                let tmp = self.dir.join(format!(".vee_oil_tmp_{i}"));
                temp_renames.push(FsOp::Rename {
                    from,
                    to: tmp.clone(),
                });
                final_renames.push(FsOp::Rename { from: tmp, to });
            } else {
                final_renames.push(FsOp::Rename { from, to });
            }
        }

        ops.extend(temp_renames);
        ops.extend(final_renames);
        for (from, to) in copies {
            ops.push(FsOp::Copy { from, to });
        }
        for (path, target) in recreate_links {
            ops.push(FsOp::CreateSymlink { path, target });
        }

        // 3. Creates
        for (name, is_dir, link_target) in new_entries {
            let path = self.dir.join(&name);
            if let Some(target) = link_target {
                ops.push(FsOp::CreateSymlink {
                    path,
                    target: PathBuf::from(normalize_link_target(&target)),
                });
            } else if is_dir {
                ops.push(FsOp::CreateDir(path));
            } else {
                ops.push(FsOp::CreateFile(path));
            }
        }

        Ok(ops)
    }

    /// Convenience wrapper around `try_plan_operations` for callers that ignore validation errors.
    pub fn plan_operations(&self, buffer_text: &str) -> Vec<FsOp> {
        self.try_plan_operations(buffer_text).unwrap_or_default()
    }
}

fn normalize_entry_name(name: &str) -> String {
    let trimmed = name.trim().trim_end_matches('/');
    let mut parts = Vec::new();
    for part in trimmed.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        parts.push(part);
    }
    parts.join("/")
}

fn normalize_link_target(target: &str) -> &str {
    if target.len() > 1 {
        target.trim_end_matches('/')
    } else {
        target
    }
}

fn same_link_target(orig: Option<&str>, parsed: Option<&str>) -> bool {
    match (orig, parsed) {
        (Some(a), Some(b)) => normalize_link_target(a) == normalize_link_target(b),
        (None, None) => true,
        _ => false,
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
                fs::rename(from, to).with_context(|| {
                    format!("renaming {} -> {}", from.display(), to.display())
                })?;
            }
            FsOp::Copy { from, to } => {
                if let Some(parent) = to.parent() {
                    fs::create_dir_all(parent)?;
                }
                if from
                    .symlink_metadata()
                    .is_ok_and(|m| m.file_type().is_symlink())
                {
                    let target = fs::read_link(from)
                        .with_context(|| format!("reading symlink {}", from.display()))?;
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
                    fs::copy(from, to).with_context(|| {
                        format!("copying {} -> {}", from.display(), to.display())
                    })?;
                }
            }
            FsOp::Delete { path, is_dir } => {
                let Ok(meta) = path.symlink_metadata() else {
                    continue;
                };
                if meta.file_type().is_symlink() {
                    fs::remove_file(path)
                        .with_context(|| format!("deleting symlink {}", path.display()))?;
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

fn create_symlink(target: &Path, path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, path)
    }
    #[cfg(windows)]
    {
        if target.is_dir() {
            std::os::windows::fs::symlink_dir(target, path)
        } else {
            std::os::windows::fs::symlink_file(target, path)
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

        assert_eq!(fs::read_to_string(dir.path().join("beta.txt")).unwrap(), "A");
        assert_eq!(fs::read_to_string(dir.path().join("alpha.txt")).unwrap(), "B");
        assert_eq!(fs::read_to_string(dir.path().join("gamma.txt")).unwrap(), "A");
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
        assert_eq!(target, parent.path().canonicalize().unwrap());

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
        assert_eq!(dir_target, root.canonicalize().unwrap().join("dir_link"));

        let (file_target, file_kind) = view.path_at_line(&text, 4).unwrap();
        assert_eq!(file_kind, EntryKind::File);
        assert_eq!(file_target, root.canonicalize().unwrap().join("file_link"));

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
        assert!(err.contains("duplicate"), "expected duplicate error, got: {err}");

        // 2. New file with same name as existing file in buffer
        let dup_existing = format!("{base}\na.txt\n");
        let err = view.try_plan_operations(&dup_existing).unwrap_err().to_string();
        assert!(err.contains("duplicate"), "expected duplicate error, got: {err}");

        // 3. New dir with same name as existing dir in buffer
        let dup_dir = format!("{base}\nsub/\n");
        let err = view.try_plan_operations(&dup_dir).unwrap_err().to_string();
        assert!(err.contains("duplicate"), "expected duplicate error, got: {err}");

        // 4. Creating a hidden file that already exists on disk (not shown in buffer)
        let hidden_file = format!("{base}\n.hidden\n");
        let err = view.try_plan_operations(&hidden_file).unwrap_err().to_string();
        assert!(err.contains("already exists"), "expected already exists error, got: {err}");

        // 5. Creating a hidden dir that collides with existing hidden file
        let hidden_dir = format!("{base}\n.hidden/\n");
        let err = view.try_plan_operations(&hidden_dir).unwrap_err().to_string();
        assert!(err.contains("already exists"), "expected already exists error, got: {err}");

        // 6. Creating a symlink that already exists on disk
        #[cfg(unix)]
        {
            let hidden_link = format!("{base}\n.hidden_link -> b.txt\n");
            let err = view.try_plan_operations(&hidden_link).unwrap_err().to_string();
            assert!(err.contains("already exists"), "expected already exists error, got: {err}");
        }

        // 7. Rename onto an existing file that was NOT removed
        let rename_collision = base.replace("a.txt", "b.txt");
        let err = view
            .try_plan_operations(&rename_collision)
            .unwrap_err()
            .to_string();
        assert!(err.contains("duplicate"), "expected duplicate error, got: {err}");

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
}
