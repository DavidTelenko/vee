use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, anyhow, bail};

/// Supported archive formats for Oil perusal, unpacking, and creation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveKind {
    Zip,
    Tar,
    TarGz,
    TarBz2,
    TarXz,
    TarZst,
    SevenZ,
}

impl ArchiveKind {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::Tar => "tar",
            Self::TarGz => "tar.gz",
            Self::TarBz2 => "tar.bz2",
            Self::TarXz => "tar.xz",
            Self::TarZst => "tar.zst",
            Self::SevenZ => "7z",
        }
    }

    pub fn parse_format(s: &str) -> Option<Self> {
        match s
            .trim()
            .trim_start_matches('.')
            .to_ascii_lowercase()
            .as_str()
        {
            "zip" => Some(Self::Zip),
            "tar" => Some(Self::Tar),
            "tar.gz" | "tgz" | "gz" => Some(Self::TarGz),
            "tar.bz2" | "tbz2" | "bz2" => Some(Self::TarBz2),
            "tar.xz" | "txz" | "xz" => Some(Self::TarXz),
            "tar.zst" | "zst" => Some(Self::TarZst),
            "7z" => Some(Self::SevenZ),
            _ => None,
        }
    }
}

/// Detects an archive format from its filename extension.
pub fn detect_archive(path: &Path) -> Option<ArchiveKind> {
    let name = path.file_name()?.to_str()?.to_ascii_lowercase();
    if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        Some(ArchiveKind::TarGz)
    } else if name.ends_with(".tar.bz2") || name.ends_with(".tbz2") {
        Some(ArchiveKind::TarBz2)
    } else if name.ends_with(".tar.xz") || name.ends_with(".txz") {
        Some(ArchiveKind::TarXz)
    } else if name.ends_with(".tar.zst") {
        Some(ArchiveKind::TarZst)
    } else if name.ends_with(".tar") {
        Some(ArchiveKind::Tar)
    } else if name.ends_with(".zip")
        || name.ends_with(".jar")
        || name.ends_with(".whl")
        || name.ends_with(".epub")
    {
        Some(ArchiveKind::Zip)
    } else if name.ends_with(".7z") {
        Some(ArchiveKind::SevenZ)
    } else {
        None
    }
}

pub fn is_archive(path: &Path) -> bool {
    path.is_file() && detect_archive(path).is_some()
}

/// Strips compound archive extensions (e.g. `foo.tar.gz` -> `foo`, `bar.7z` -> `bar`).
pub fn archive_stem(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "archive".to_string());
    let lower = name.to_ascii_lowercase();
    for suffix in [
        ".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst", ".tgz", ".tbz2", ".txz", ".tar", ".zip",
        ".7z", ".jar", ".whl", ".epub",
    ] {
        if lower.ends_with(suffix) && name.len() > suffix.len() {
            return name[..name.len() - suffix.len()].to_string();
        }
    }
    name
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveEntry {
    pub path: String,
    pub is_dir: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArchiveLineTarget {
    Parent,
    Dir(String),
    File(String),
}

/// Virtual Oil directory view over the contents of an archive at `inner_dir`.
#[derive(Debug, Clone)]
pub struct ArchiveView {
    pub archive_path: PathBuf,
    pub inner_dir: String,
    pub all_entries: Vec<ArchiveEntry>,
    pub visible: Vec<(String, bool)>, // (child_name, is_dir)
}

impl ArchiveView {
    pub fn open(archive_path: &Path, inner_dir: &str) -> Result<Self> {
        let all_entries = list_archive_entries(archive_path)?;
        Ok(Self::from_entries(
            archive_path.to_path_buf(),
            inner_dir,
            all_entries,
        ))
    }

    pub fn navigate(&self, inner_dir: &str) -> Self {
        Self::from_entries(
            self.archive_path.clone(),
            inner_dir,
            self.all_entries.clone(),
        )
    }

    fn from_entries(
        archive_path: PathBuf,
        inner_dir: &str,
        all_entries: Vec<ArchiveEntry>,
    ) -> Self {
        let norm_dir = normalize_inner_dir(inner_dir);
        let prefix = if norm_dir.is_empty() {
            String::new()
        } else {
            format!("{norm_dir}/")
        };

        let mut dirs: BTreeSet<String> = BTreeSet::new();
        let mut files: BTreeSet<String> = BTreeSet::new();

        for entry in &all_entries {
            let clean = entry.path.trim_start_matches("./").trim_start_matches('/');
            if clean.is_empty() {
                continue;
            }
            let Some(rest) = clean.strip_prefix(&prefix) else {
                continue;
            };
            let rest = rest.trim_end_matches('/');
            if rest.is_empty() {
                continue;
            }
            if let Some((first, _)) = rest.split_once('/') {
                if !first.is_empty() {
                    dirs.insert(first.to_string());
                }
            } else if entry.is_dir {
                dirs.insert(rest.to_string());
            } else {
                files.insert(rest.to_string());
            }
        }

        // Remove any file name that is also listed as a directory
        for d in &dirs {
            files.remove(d);
        }

        let mut visible = Vec::with_capacity(dirs.len() + files.len());
        for d in dirs {
            visible.push((d, true));
        }
        for f in files {
            visible.push((f, false));
        }

        Self {
            archive_path,
            inner_dir: norm_dir,
            all_entries,
            visible,
        }
    }

    /// Renders in standard Oil format (`../`, `/001 dir/`, `/002 file`) so Oil icons & colors work.
    pub fn render_buffer_text(&self) -> String {
        let mut lines = Vec::with_capacity(self.visible.len() + 1);
        lines.push("../".to_string());
        for (idx, (name, is_dir)) in self.visible.iter().enumerate() {
            let id = idx + 1;
            if *is_dir {
                lines.push(format!("/{id:03} {name}/"));
            } else {
                lines.push(format!("/{id:03} {name}"));
            }
        }
        lines.join("\n")
    }

    pub fn entry_at_line(&self, line_idx: usize) -> Option<ArchiveLineTarget> {
        if line_idx == 0 {
            return Some(ArchiveLineTarget::Parent);
        }
        let (name, is_dir) = self.visible.get(line_idx - 1)?;
        let full = if self.inner_dir.is_empty() {
            name.clone()
        } else {
            format!("{}/{name}", self.inner_dir)
        };
        if *is_dir {
            Some(ArchiveLineTarget::Dir(full))
        } else {
            Some(ArchiveLineTarget::File(full))
        }
    }

    pub fn parent_inner_dir(&self) -> Option<String> {
        if self.inner_dir.is_empty() {
            None
        } else if let Some((parent, _)) = self.inner_dir.rsplit_once('/') {
            Some(parent.to_string())
        } else {
            Some(String::new())
        }
    }
}

fn normalize_inner_dir(s: &str) -> String {
    s.trim().trim_matches('/').to_string()
}

/// Lists all entries inside an archive.
pub fn list_archive_entries(archive_path: &Path) -> Result<Vec<ArchiveEntry>> {
    let kind = detect_archive(archive_path)
        .ok_or_else(|| anyhow!("unsupported archive format: {}", archive_path.display()))?;
    match kind {
        ArchiveKind::Tar
        | ArchiveKind::TarGz
        | ArchiveKind::TarBz2
        | ArchiveKind::TarXz
        | ArchiveKind::TarZst => {
            let out = run_cmd("tar", &["-tf", &archive_path.to_string_lossy()], None)?;
            Ok(out
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(|l| {
                    let is_dir = l.ends_with('/');
                    let path = l.trim_start_matches("./").trim_end_matches('/').to_string();
                    ArchiveEntry { path, is_dir }
                })
                .filter(|e| !e.path.is_empty())
                .collect())
        }
        ArchiveKind::Zip => {
            let out = run_cmd("unzip", &["-Z1", &archive_path.to_string_lossy()], None)?;
            Ok(out
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(|l| {
                    let is_dir = l.ends_with('/');
                    let path = l.trim_end_matches('/').to_string();
                    ArchiveEntry { path, is_dir }
                })
                .filter(|e| !e.path.is_empty())
                .collect())
        }
        ArchiveKind::SevenZ => {
            let out = run_cmd(
                "7z",
                &["l", "-ba", "-slt", &archive_path.to_string_lossy()],
                None,
            )?;
            let mut entries = Vec::new();
            let mut cur_path: Option<String> = None;
            let mut cur_is_dir = false;
            for line in out.lines() {
                let line = line.trim();
                if line.is_empty() {
                    if let Some(p) = cur_path.take()
                        && !p.is_empty()
                    {
                        entries.push(ArchiveEntry {
                            path: p.replace('\\', "/"),
                            is_dir: cur_is_dir,
                        });
                    }
                    cur_is_dir = false;
                } else if let Some(p) = line.strip_prefix("Path = ") {
                    cur_path = Some(p.trim().to_string());
                } else if let Some(f) = line.strip_prefix("Folder = ") {
                    cur_is_dir = f.trim() == "+";
                }
            }
            if let Some(p) = cur_path.take()
                && !p.is_empty()
            {
                entries.push(ArchiveEntry {
                    path: p.replace('\\', "/"),
                    is_dir: cur_is_dir,
                });
            }
            Ok(entries)
        }
    }
}

/// Reads the UTF-8 (lossy) contents of a single file inside an archive.
pub fn read_archive_file(archive_path: &Path, inner_path: &str) -> Result<String> {
    let kind = detect_archive(archive_path)
        .ok_or_else(|| anyhow!("unsupported archive format: {}", archive_path.display()))?;
    let archive_str = archive_path.to_string_lossy();
    match kind {
        ArchiveKind::Tar
        | ArchiveKind::TarGz
        | ArchiveKind::TarBz2
        | ArchiveKind::TarXz
        | ArchiveKind::TarZst => {
            // Try exact path first, then `./`-prefixed path (common in tarballs)
            run_cmd("tar", &["-xOf", &archive_str, inner_path], None).or_else(|_| {
                let dot_prefixed = format!("./{inner_path}");
                run_cmd("tar", &["-xOf", &archive_str, &dot_prefixed], None)
            })
        }
        ArchiveKind::Zip => run_cmd("unzip", &["-p", &archive_str, inner_path], None),
        ArchiveKind::SevenZ => run_cmd("7z", &["x", "-so", &archive_str, inner_path], None),
    }
}

/// Unpacks `archive_path` into `<dest_dir>/<archive_stem>/` and returns the destination directory.
pub fn unpack_archive(archive_path: &Path, dest_dir: &Path) -> Result<PathBuf> {
    let kind = detect_archive(archive_path)
        .ok_or_else(|| anyhow!("unsupported archive format: {}", archive_path.display()))?;
    let stem = archive_stem(archive_path);
    let out_dir = vee_core::path::join_path(dest_dir, &stem);
    fs::create_dir_all(&out_dir)
        .with_context(|| format!("creating unpack directory {}", out_dir.display()))?;

    let archive_str = archive_path.to_string_lossy();
    let out_str = out_dir.to_string_lossy();

    match kind {
        ArchiveKind::Tar
        | ArchiveKind::TarGz
        | ArchiveKind::TarBz2
        | ArchiveKind::TarXz
        | ArchiveKind::TarZst => {
            run_cmd("tar", &["-xf", &archive_str, "-C", &out_str], None)?;
        }
        ArchiveKind::Zip => {
            run_cmd("unzip", &["-q", "-o", &archive_str, "-d", &out_str], None)?;
        }
        ArchiveKind::SevenZ => {
            let out_flag = format!("-o{out_str}");
            run_cmd("7z", &["x", "-y", &archive_str, &out_flag], Some(dest_dir))?;
        }
    }

    Ok(out_dir)
}

/// Archives `source_path` (file or directory) into `<parent>/<name>.<ext>` and returns the created archive path.
pub fn create_archive(source_path: &Path, format: ArchiveKind) -> Result<PathBuf> {
    if !source_path.exists() {
        bail!("source path does not exist: {}", source_path.display());
    }
    let parent = source_path.parent().ok_or_else(|| {
        anyhow!(
            "cannot determine parent directory of {}",
            source_path.display()
        )
    })?;
    let name = source_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| anyhow!("invalid file name: {}", source_path.display()))?;

    let out_path = vee_core::path::join_path(parent, format!("{name}.{}", format.extension()));
    if out_path.symlink_metadata().is_ok() {
        bail!("archive '{}' already exists", out_path.display());
    }
    let out_str = out_path.to_string_lossy();

    match format {
        ArchiveKind::SevenZ => {
            run_cmd("7z", &["a", &out_str, name], Some(parent))?;
        }
        ArchiveKind::Zip => {
            run_cmd("zip", &["-rq", &out_str, name], Some(parent))?;
        }
        ArchiveKind::Tar => {
            run_cmd("tar", &["-cf", &out_str, name], Some(parent))?;
        }
        ArchiveKind::TarGz => {
            run_cmd("tar", &["-czf", &out_str, name], Some(parent))?;
        }
        ArchiveKind::TarBz2 => {
            run_cmd("tar", &["-cjf", &out_str, name], Some(parent))?;
        }
        ArchiveKind::TarXz => {
            run_cmd("tar", &["-cJf", &out_str, name], Some(parent))?;
        }
        ArchiveKind::TarZst => {
            run_cmd("tar", &["--zstd", "-cf", &out_str, name], Some(parent))?;
        }
    }

    Ok(out_path)
}

fn run_cmd(program: &str, args: &[&str], cwd: Option<&Path>) -> Result<String> {
    let mut cmd = Command::new(program);
    cmd.args(args);
    if let Some(dir) = cwd {
        cmd.current_dir(vee_core::path::to_os_path(dir));
    }
    let output = cmd.output().map_err(|e| {
        tracing::error!(
            target: "vee_oil::archive",
            program = %program,
            args = ?args,
            error = %e,
            "failed to run archive helper command"
        );
        anyhow!("failed to run `{program}`: {e}")
    })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let msg = if stderr.trim().is_empty() {
            stdout.trim()
        } else {
            stderr.trim()
        };
        tracing::warn!(
            target: "vee_oil::archive",
            program = %program,
            args = ?args,
            status = ?output.status.code(),
            detail = %msg,
            "archive helper command failed"
        );
        bail!("{program} failed: {msg}");
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn archive_pack_browse_read_and_unpack_roundtrip() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let src_dir = root.join("sample");
        fs::create_dir_all(src_dir.join("nested")).unwrap();
        fs::write(src_dir.join("hello.txt"), "hello archive\n").unwrap();
        fs::write(src_dir.join("nested/deep.rs"), "fn main() {}\n").unwrap();

        // 1. Pack as .tar.gz
        let tgz = create_archive(&src_dir, ArchiveKind::TarGz).unwrap();
        assert!(tgz.is_file());
        assert!(is_archive(&tgz));
        assert_eq!(detect_archive(&tgz), Some(ArchiveKind::TarGz));

        // Creating again refuses to overwrite existing archive
        assert!(create_archive(&src_dir, ArchiveKind::TarGz).is_err());

        // 2. Browse root of archive
        let view = ArchiveView::open(&tgz, "").unwrap();
        let rendered = view.render_buffer_text();
        assert!(rendered.contains("../"));
        assert!(rendered.contains("/001 sample/"));
        assert_eq!(view.entry_at_line(0), Some(ArchiveLineTarget::Parent));
        assert_eq!(
            view.entry_at_line(1),
            Some(ArchiveLineTarget::Dir("sample".into()))
        );

        // 3. Descend into `sample` and `sample/nested`
        let sub = view.navigate("sample");
        let sub_text = sub.render_buffer_text();
        assert!(sub_text.contains("nested/"));
        assert!(sub_text.contains("hello.txt"));
        assert_eq!(sub.parent_inner_dir(), Some(String::new()));

        let deep = sub.navigate("sample/nested");
        assert_eq!(deep.parent_inner_dir(), Some("sample".to_string()));
        assert_eq!(
            deep.entry_at_line(1),
            Some(ArchiveLineTarget::File("sample/nested/deep.rs".into()))
        );

        // 4. Read file directly from archive
        let content = read_archive_file(&tgz, "sample/nested/deep.rs").unwrap();
        assert_eq!(content, "fn main() {}\n");

        // 5. Unpack archive into a fresh directory
        let unpack_dir = root.join("out");
        fs::create_dir(&unpack_dir).unwrap();
        let extracted = unpack_archive(&tgz, &unpack_dir).unwrap();
        assert_eq!(
            fs::read_to_string(extracted.join("sample/hello.txt")).unwrap(),
            "hello archive\n"
        );
    }
}
