use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, anyhow};
use similar::{DiffOp, TextDiff};
use vee_core::GitSignKind;

/// Runs a git command in `repo_root` and returns stdout.
pub fn run_git(repo_root: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .current_dir(repo_root)
        .args(args)
        .output()
        .with_context(|| format!("running git {:?}", args))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(anyhow!("git {:?} failed: {}", args, err.trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Discovers the nearest enclosing git repository root for `path`.
pub fn find_repo_root(path: &Path) -> Option<PathBuf> {
    let dir = if path.is_dir() { path } else { path.parent()? };
    let out = Command::new("git")
        .current_dir(dir)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(PathBuf::from(s))
    }
}

pub fn current_branch(repo_root: &Path) -> Option<String> {
    let out = run_git(repo_root, &["rev-parse", "--abbrev-ref", "HEAD"]).ok()?;
    let b = out.trim().to_string();
    if b.is_empty() { None } else { Some(b) }
}

// ============================================================================
// gitsigns.nvim: Signcolumn diff & hunk actions
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHunk {
    pub old_start: usize, // 0-based
    pub old_len: usize,
    pub new_start: usize, // 0-based
    pub new_len: usize,
    pub old_lines: Vec<String>,
    pub new_lines: Vec<String>,
}

impl GitHunk {
    /// Formats this hunk as a unified diff preview / patch body.
    pub fn unified_preview(&self) -> Vec<String> {
        let mut out = vec![format!(
            "@@ -{},{} +{},{} @@",
            self.old_start + 1,
            self.old_len,
            self.new_start + 1,
            self.new_len
        )];
        for l in &self.old_lines {
            out.push(format!("-{}", l.trim_end_matches('\n')));
        }
        for l in &self.new_lines {
            out.push(format!("+{}", l.trim_end_matches('\n')));
        }
        out
    }

    pub fn to_patch(&self, rel_path: &str) -> String {
        let old_hdr_start = if self.old_len == 0 {
            self.old_start
        } else {
            self.old_start + 1
        };
        let new_hdr_start = if self.new_len == 0 {
            self.new_start
        } else {
            self.new_start + 1
        };
        let mut patch = format!(
            "--- a/{rel_path}\n+++ b/{rel_path}\n@@ -{old_hdr_start},{} +{new_hdr_start},{} @@\n",
            self.old_len, self.new_len
        );
        for l in &self.old_lines {
            patch.push('-');
            patch.push_str(l);
            if !l.ends_with('\n') {
                patch.push('\n');
            }
        }
        for l in &self.new_lines {
            patch.push('+');
            patch.push_str(l);
            if !l.ends_with('\n') {
                patch.push('\n');
            }
        }
        patch
    }
}

/// Loads the git index (`:0:<rel_path>`) text once for caching in memory.
pub fn load_git_index_base(repo_root: &Path, file_path: &Path) -> Option<String> {
    let rel = file_path.strip_prefix(repo_root).ok()?;
    let spec = format!(":0:{}", rel.to_string_lossy());
    run_git(repo_root, &["show", &spec]).ok()
}

/// Computes `gitsigns.nvim`-style signcolumn markers and hunks for a buffer against git index.
pub fn compute_git_signs(
    repo_root: &Path,
    file_path: &Path,
    current_text: &str,
) -> (HashMap<usize, GitSignKind>, Vec<GitHunk>) {
    match load_git_index_base(repo_root, file_path) {
        Some(base_text) => compute_diff_signs(&base_text, current_text),
        None => {
            // Untracked file: mark all lines as Added
            let mut signs = HashMap::new();
            let line_count = current_text.lines().count();
            for i in 0..line_count {
                signs.insert(i, GitSignKind::Added);
            }
            (signs, Vec::new())
        }
    }
}

/// Pure diff computation between `base_text` and `current_text`.
pub fn compute_diff_signs(
    base_text: &str,
    current_text: &str,
) -> (HashMap<usize, GitSignKind>, Vec<GitHunk>) {
    let diff = TextDiff::from_lines(base_text, current_text);
    let old_lines_all: Vec<&str> = base_text.split_inclusive('\n').collect();
    let new_lines_all: Vec<&str> = current_text.split_inclusive('\n').collect();

    let mut signs = HashMap::new();
    let mut hunks = Vec::new();

    for op in diff.ops() {
        match *op {
            DiffOp::Equal { .. } => {}
            DiffOp::Insert {
                old_index,
                new_index,
                new_len,
            } => {
                for l in new_index..(new_index + new_len) {
                    signs.insert(l, GitSignKind::Added);
                }
                hunks.push(GitHunk {
                    old_start: old_index,
                    old_len: 0,
                    new_start: new_index,
                    new_len,
                    old_lines: Vec::new(),
                    new_lines: new_lines_all[new_index..new_index + new_len]
                        .iter()
                        .map(|s| (*s).to_string())
                        .collect(),
                });
            }
            DiffOp::Delete {
                old_index,
                old_len,
                new_index,
            } => {
                if new_index == 0 {
                    signs.insert(0, GitSignKind::TopDeleted);
                } else {
                    signs.insert(new_index.saturating_sub(1), GitSignKind::Deleted);
                }
                hunks.push(GitHunk {
                    old_start: old_index,
                    old_len,
                    new_start: new_index,
                    new_len: 0,
                    old_lines: old_lines_all[old_index..old_index + old_len]
                        .iter()
                        .map(|s| (*s).to_string())
                        .collect(),
                    new_lines: Vec::new(),
                });
            }
            DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => {
                for l in new_index..(new_index + new_len) {
                    let kind = if old_len > new_len && l + 1 == new_index + new_len {
                        GitSignKind::ChangeDelete
                    } else {
                        GitSignKind::Modified
                    };
                    signs.insert(l, kind);
                }
                hunks.push(GitHunk {
                    old_start: old_index,
                    old_len,
                    new_start: new_index,
                    new_len,
                    old_lines: old_lines_all[old_index..old_index + old_len]
                        .iter()
                        .map(|s| (*s).to_string())
                        .collect(),
                    new_lines: new_lines_all[new_index..new_index + new_len]
                        .iter()
                        .map(|s| (*s).to_string())
                        .collect(),
                });
            }
        }
    }

    (signs, hunks)
}

pub fn next_hunk_line(hunks: &[GitHunk], cur_line: usize) -> Option<usize> {
    hunks
        .iter()
        .find(|h| h.new_start > cur_line)
        .or_else(|| hunks.first())
        .map(|h| h.new_start)
}

pub fn prev_hunk_line(hunks: &[GitHunk], cur_line: usize) -> Option<usize> {
    hunks
        .iter()
        .rev()
        .find(|h| h.new_start < cur_line)
        .or_else(|| hunks.last())
        .map(|h| h.new_start)
}

pub fn stage_hunk(repo_root: &Path, file_path: &Path, hunk: &GitHunk) -> Result<()> {
    let rel = file_path.strip_prefix(repo_root)?;
    let patch = hunk.to_patch(&rel.to_string_lossy());
    let mut child = Command::new("git")
        .current_dir(repo_root)
        .args(["apply", "--cached", "--unidiff-zero", "-"])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(patch.as_bytes())?;
    }
    let out = child.wait_with_output()?;
    if !out.status.success() {
        return Err(anyhow!(
            "git apply --cached failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(())
}

pub fn blame_line(repo_root: &Path, file_path: &Path, line_1based: usize) -> Result<String> {
    let rel = file_path.strip_prefix(repo_root)?;
    let range = format!("{line_1based},{line_1based}");
    run_git(
        repo_root,
        &["blame", "-L", &range, "--porcelain", &rel.to_string_lossy()],
    )
}

// ============================================================================
// vim-fugitive: Interactive status buffer & Git commands
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StatusSection {
    Untracked,
    Unstaged,
    Staged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusEntry {
    pub path: String,
    pub code: char,
    pub section: StatusSection,
}

#[derive(Debug, Clone)]
pub struct GitStatusView {
    pub repo_root: PathBuf,
    pub head: String,
    pub untracked: Vec<StatusEntry>,
    pub unstaged: Vec<StatusEntry>,
    pub staged: Vec<StatusEntry>,
    pub recent_commits: Vec<String>,
    /// Tracks which `(section, path)` entries have inline diff expanded (`=` key).
    pub expanded_diffs: HashSet<(StatusSection, String)>,
}

impl GitStatusView {
    pub fn load(repo_root: impl AsRef<Path>) -> Result<Self> {
        let repo_root = repo_root.as_ref().to_path_buf();
        let head = current_branch(&repo_root).unwrap_or_else(|| "(detached)".to_string());
        let porcelain = run_git(&repo_root, &["status", "--porcelain=v1"])?;

        let mut untracked = Vec::new();
        let mut unstaged = Vec::new();
        let mut staged = Vec::new();

        for line in porcelain.lines() {
            if line.len() < 4 {
                continue;
            }
            let bytes = line.as_bytes();
            let x = bytes[0] as char;
            let y = bytes[1] as char;
            let path = line[3..].to_string();

            if x == '?' && y == '?' {
                untracked.push(StatusEntry {
                    path,
                    code: '?',
                    section: StatusSection::Untracked,
                });
            } else {
                if x != ' ' && x != '?' {
                    staged.push(StatusEntry {
                        path: path.clone(),
                        code: x,
                        section: StatusSection::Staged,
                    });
                }
                if y != ' ' && y != '?' {
                    unstaged.push(StatusEntry {
                        path,
                        code: y,
                        section: StatusSection::Unstaged,
                    });
                }
            }
        }

        let recent_commits = run_git(&repo_root, &["log", "--oneline", "-n", "5"])
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect();

        Ok(Self {
            repo_root,
            head,
            untracked,
            unstaged,
            staged,
            recent_commits,
            expanded_diffs: HashSet::new(),
        })
    }

    pub fn refresh(&mut self) -> Result<()> {
        let expanded = std::mem::take(&mut self.expanded_diffs);
        *self = Self::load(&self.repo_root)?;
        self.expanded_diffs = expanded;
        Ok(())
    }

    /// Renders a `vim-fugitive`-style status buffer and returns `(text, line_entry_map)`.
    pub fn render(&self) -> (String, Vec<Option<StatusEntry>>) {
        let mut lines = Vec::new();
        let mut map: Vec<Option<StatusEntry>> = Vec::new();

        lines.push(format!("Head: {}", self.head));
        map.push(None);
        lines.push("Help: s=stage u=unstage -=toggle ==diff X=discard cc=commit ca=amend <CR>=open r=refresh".to_string());
        map.push(None);
        lines.push(String::new());
        map.push(None);

        let sections = [
            ("Untracked", &self.untracked),
            ("Unstaged", &self.unstaged),
            ("Staged", &self.staged),
        ];

        for (title, list) in sections {
            if list.is_empty() {
                continue;
            }
            lines.push(format!("{title} ({})", list.len()));
            map.push(None);
            for entry in list {
                lines.push(format!("{} {}", entry.code, entry.path));
                map.push(Some(entry.clone()));

                if self
                    .expanded_diffs
                    .contains(&(entry.section, entry.path.clone()))
                {
                    let diff_text = match entry.section {
                        StatusSection::Staged => {
                            run_git(&self.repo_root, &["diff", "--cached", "--", &entry.path])
                                .unwrap_or_default()
                        }
                        StatusSection::Unstaged => {
                            run_git(&self.repo_root, &["diff", "--", &entry.path])
                                .unwrap_or_default()
                        }
                        StatusSection::Untracked => {
                            std::fs::read_to_string(self.repo_root.join(&entry.path))
                                .map(|c| {
                                    c.lines()
                                        .map(|l| format!("+{l}"))
                                        .collect::<Vec<_>>()
                                        .join("\n")
                                })
                                .unwrap_or_default()
                        }
                    };
                    for dline in diff_text.lines() {
                        lines.push(format!("  {dline}"));
                        map.push(Some(entry.clone()));
                    }
                }
            }
            lines.push(String::new());
            map.push(None);
        }

        if !self.recent_commits.is_empty() {
            lines.push("Recent Commits".to_string());
            map.push(None);
            for c in &self.recent_commits {
                lines.push(c.clone());
                map.push(None);
            }
        }

        (lines.join("\n"), map)
    }

    pub fn stage_entry(&mut self, entry: &StatusEntry) -> Result<()> {
        run_git(&self.repo_root, &["add", "--", &entry.path])?;
        self.refresh()
    }

    pub fn unstage_entry(&mut self, entry: &StatusEntry) -> Result<()> {
        // Works whether HEAD exists or initial commit
        if run_git(&self.repo_root, &["restore", "--staged", "--", &entry.path]).is_err() {
            run_git(&self.repo_root, &["rm", "--cached", "--", &entry.path])?;
        }
        self.refresh()
    }

    pub fn toggle_stage(&mut self, entry: &StatusEntry) -> Result<()> {
        match entry.section {
            StatusSection::Staged => self.unstage_entry(entry),
            StatusSection::Unstaged | StatusSection::Untracked => self.stage_entry(entry),
        }
    }

    pub fn toggle_inline_diff(&mut self, entry: &StatusEntry) {
        let key = (entry.section, entry.path.clone());
        if !self.expanded_diffs.remove(&key) {
            self.expanded_diffs.insert(key);
        }
    }

    pub fn discard_entry(&mut self, entry: &StatusEntry) -> Result<()> {
        match entry.section {
            StatusSection::Untracked => {
                let p = self.repo_root.join(&entry.path);
                if p.is_dir() {
                    std::fs::remove_dir_all(p)?;
                } else if p.exists() {
                    std::fs::remove_file(p)?;
                }
            }
            StatusSection::Unstaged => {
                run_git(&self.repo_root, &["checkout", "--", &entry.path])?;
            }
            StatusSection::Staged => {
                self.unstage_entry(entry)?;
            }
        }
        self.refresh()
    }
}

pub fn git_commit(repo_root: &Path, message: &str, amend: bool) -> Result<String> {
    let cleaned: String = message
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        return Err(anyhow!("Aborting commit due to empty commit message."));
    }
    if amend {
        run_git(repo_root, &["commit", "--amend", "-m", cleaned])
    } else {
        run_git(repo_root, &["commit", "-m", cleaned])
    }
}

pub fn git_write(repo_root: &Path, file_path: &Path) -> Result<String> {
    let rel = file_path.strip_prefix(repo_root)?;
    run_git(repo_root, &["add", "--", &rel.to_string_lossy()])
}

pub fn git_read(repo_root: &Path, file_path: &Path) -> Result<String> {
    let rel = file_path.strip_prefix(repo_root)?;
    run_git(repo_root, &["show", &format!(":0:{}", rel.to_string_lossy())])
}

pub fn git_move(repo_root: &Path, from: &Path, to: &Path) -> Result<String> {
    let f = from.strip_prefix(repo_root).unwrap_or(from);
    let t = to.strip_prefix(repo_root).unwrap_or(to);
    run_git(
        repo_root,
        &["mv", &f.to_string_lossy(), &t.to_string_lossy()],
    )
}

pub fn git_delete(repo_root: &Path, file_path: &Path) -> Result<String> {
    let rel = file_path.strip_prefix(repo_root)?;
    run_git(repo_root, &["rm", "-f", &rel.to_string_lossy()])
}

pub fn git_blame(repo_root: &Path, file_path: &Path) -> Result<String> {
    let rel = file_path.strip_prefix(repo_root)?;
    run_git(repo_root, &["blame", &rel.to_string_lossy()])
}

pub fn git_log(repo_root: &Path) -> Result<String> {
    run_git(repo_root, &["log", "--stat", "-n", "30"])
}

pub fn git_diff(repo_root: &Path, file_path: Option<&Path>) -> Result<String> {
    match file_path.and_then(|p| p.strip_prefix(repo_root).ok()) {
        Some(rel) => run_git(repo_root, &["diff", "--", &rel.to_string_lossy()]),
        None => run_git(repo_root, &["diff"]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn gitsigns_and_fugitive_workflow() {
        let dir = tempdir().unwrap();
        let root = dir.path();

        run_git(root, &["init"]).unwrap();
        run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
        run_git(root, &["config", "user.name", "Vee Test"]).unwrap();

        let file = root.join("hello.txt");
        std::fs::write(&file, "line1\nline2\nline3\n").unwrap();

        // Fugitive status sees untracked file
        let mut status = GitStatusView::load(root).unwrap();
        assert_eq!(status.untracked.len(), 1);
        let entry = status.untracked[0].clone();

        // `s` stages the file
        status.stage_entry(&entry).unwrap();
        assert_eq!(status.staged.len(), 1);
        assert!(status.untracked.is_empty());

        // `cc` commits
        git_commit(root, "initial commit\n# comment ignored", false).unwrap();

        // Modify file in working copy & verify gitsigns
        let modified = "line1\nline2_edited\nline3\nline4_added\n";
        std::fs::write(&file, modified).unwrap();
        let (signs, hunks) = compute_git_signs(root, &file, modified);
        assert_eq!(signs.get(&1), Some(&GitSignKind::Modified));
        assert_eq!(signs.get(&3), Some(&GitSignKind::Added));
        assert_eq!(hunks.len(), 2);

        // `=` toggles inline diff in status buffer
        status.refresh().unwrap();
        assert_eq!(status.unstaged.len(), 1);
        let u_entry = status.unstaged[0].clone();
        status.toggle_inline_diff(&u_entry);
        let (rendered, _) = status.render();
        assert!(rendered.contains("+line2_edited"));
    }
}
