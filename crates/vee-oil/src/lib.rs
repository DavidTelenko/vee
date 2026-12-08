use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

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
}

/// Filesystem operations planned by diffing an edited `oil` buffer against its original snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FsOp {
    CreateFile(PathBuf),
    CreateDir(PathBuf),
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
            let kind = if meta.is_symlink() {
                EntryKind::Symlink
            } else if meta.is_dir() {
                EntryKind::Dir
            } else {
                EntryKind::File
            };
            raw.push((name, kind));
        }

        // Directories first, then files, alphabetically (matching oil.nvim)
        raw.sort_by(|a, b| {
            let a_dir = a.1 == EntryKind::Dir;
            let b_dir = b.1 == EntryKind::Dir;
            b_dir.cmp(&a_dir).then_with(|| a.0.cmp(&b.0))
        });

        let mut entries = Vec::with_capacity(raw.len());
        let mut id_map = HashMap::with_capacity(raw.len());
        for (i, (name, kind)) in raw.into_iter().enumerate() {
            let id = (i + 1) as u32;
            let e = OilEntry { id, name, kind };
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
            let suffix = if e.kind == EntryKind::Dir { "/" } else { "" };
            lines.push(format!("/{:03} {}{}", e.id, e.name, suffix));
        }
        lines.join("\n")
    }

    /// Resolves the path of the entry on `line_idx` (for `<CR>` / `l`).
    pub fn path_at_line(&self, buffer_text: &str, line_idx: usize) -> Option<(PathBuf, EntryKind)> {
        let line = buffer_text.lines().nth(line_idx)?.trim();
        if line.is_empty() {
            return None;
        }
        let (_id, name, is_dir_syntax) = parse_oil_line(line);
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

    /// Diffs the edited buffer text against the original snapshot and plans atomic `FsOp`s.
    pub fn plan_operations(&self, buffer_text: &str) -> Vec<FsOp> {
        let mut seen_ids: HashMap<u32, Vec<(String, bool)>> = HashMap::new();
        let mut new_entries: Vec<(String, bool)> = Vec::new();

        for raw_line in buffer_text.lines() {
            let line = raw_line.trim();
            if line.is_empty() {
                continue;
            }
            let (maybe_id, name, is_dir) = parse_oil_line(line);
            let clean = name.trim_end_matches('/').to_string();
            if clean.is_empty() || clean == ".." || clean == "." {
                continue;
            }
            if let Some(id) = maybe_id {
                if self.id_map.contains_key(&id) {
                    seen_ids.entry(id).or_default().push((clean, is_dir));
                    continue;
                }
            }
            new_entries.push((clean, is_dir));
        }

        let mut ops = Vec::new();

        // 1. Deletes: any original ID no longer present in the buffer
        for entry in &self.entries {
            if !seen_ids.contains_key(&entry.id) {
                ops.push(FsOp::Delete {
                    path: self.dir.join(&entry.name),
                    is_dir: entry.kind == EntryKind::Dir,
                });
            }
        }

        // 2. Renames & Copies
        let mut renames: Vec<(PathBuf, PathBuf)> = Vec::new();
        let mut copies: Vec<(PathBuf, PathBuf)> = Vec::new();

        for (id, targets) in &seen_ids {
            let orig = &self.id_map[id];
            let orig_path = self.dir.join(&orig.name);

            let kept_original = targets.iter().any(|(name, _)| name == &orig.name);
            if kept_original {
                // Any additional occurrence of the same ID is a copy!
                for (name, _) in targets {
                    if name != &orig.name {
                        copies.push((orig_path.clone(), self.dir.join(name)));
                    }
                }
            } else if let Some((first_name, _)) = targets.first() {
                let first_dst = self.dir.join(first_name);
                renames.push((orig_path.clone(), first_dst.clone()));
                for (extra_name, _) in targets.iter().skip(1) {
                    copies.push((first_dst.clone(), self.dir.join(extra_name)));
                }
            }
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

        // 3. Creates
        for (name, is_dir) in new_entries {
            let path = self.dir.join(&name);
            if is_dir {
                ops.push(FsOp::CreateDir(path));
            } else {
                ops.push(FsOp::CreateFile(path));
            }
        }

        ops
    }
}

fn parse_oil_line(line: &str) -> (Option<u32>, &str, bool) {
    if let Some(rest) = line.strip_prefix('/') {
        if let Some((id_str, name_part)) = rest.split_once(' ') {
            if let Ok(id) = id_str.parse::<u32>() {
                let trimmed = name_part.trim();
                let is_dir = trimmed.ends_with('/');
                return (Some(id), trimmed, is_dir);
            }
        }
    }
    let is_dir = line.ends_with('/');
    (None, line, is_dir)
}

/// Executes a planned sequence of filesystem operations.
pub fn execute_operations(ops: &[FsOp]) -> Result<()> {
    for op in ops {
        match op {
            FsOp::CreateDir(p) => {
                fs::create_dir_all(p)
                    .with_context(|| format!("creating directory {}", p.display()))?;
            }
            FsOp::CreateFile(p) => {
                if let Some(parent) = p.parent() {
                    fs::create_dir_all(parent)?;
                }
                if !p.exists() {
                    fs::File::create(p)
                        .with_context(|| format!("creating file {}", p.display()))?;
                }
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
                if from.is_dir() {
                    copy_dir_recursive(from, to)?;
                } else {
                    fs::copy(from, to).with_context(|| {
                        format!("copying {} -> {}", from.display(), to.display())
                    })?;
                }
            }
            FsOp::Delete { path, is_dir } => {
                if !path.exists() {
                    continue;
                }
                if *is_dir || path.is_dir() {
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

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let dst_path = dst.join(entry.file_name());
        if ty.is_dir() {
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
}
