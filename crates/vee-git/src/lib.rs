pub mod highlight;
pub mod ops;
pub mod status;

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, anyhow};
use similar::{DiffOp, TextDiff};
use vee_core::GitSignKind;

pub use highlight::{
    DiffHighlightResult, highlight_fugitive_status, highlight_fugitive_status_with_syntax,
    highlight_git_blame, highlight_git_commit, highlight_git_commit_with_syntax,
    highlight_git_diff, highlight_git_diff_with_syntax, highlight_git_grep, highlight_git_log,
    highlight_git_log_with_syntax, highlight_git_rebase_todo,
};
pub use ops::{
    CommitOptions, DiffJumpTarget, PushOptions, ResolvedFugitiveObject, STANDARD_GIT_SUBCOMMANDS,
    append_to_exclude, apply_patch, build_browse_url, build_commit_template, build_new_file_patch,
    clean_commit_message, combine_file_hunk_patches, compute_hunk_target_lines, extract_blame_hash,
    extract_diff_hunk_at_line, extract_diff_patch_for_range, git_blame, git_blame_at, git_checkout,
    git_commit, git_commit_amend_no_edit, git_commit_fixup, git_commit_squash_no_edit,
    git_commit_with_options, git_delete, git_delete_opts, git_diff, git_diff_against,
    git_diff_staged, git_dir, git_exclude_path, git_grep, git_log, git_log_args, git_move,
    git_move_force, git_push, git_read, git_rebase_abort, git_rebase_autosquash,
    git_rebase_continue, git_rebase_drop_commit, git_rebase_skip, git_revert, git_show,
    git_stash_apply, git_stash_pop, git_stash_push, git_stash_show, git_unstage_all, git_write,
    list_git_aliases, list_git_files, list_git_refs, rebase_upstream_for_commit,
    resolve_diff_jump_target, resolve_fugitive_object, run_git_with_env, slice_hunk_patch,
};
pub use status::{
    CommitEntry, GitStatusView, InlineDiffHunk, StashEntry, StatusEntry, StatusLineInfo,
    StatusSection, next_file_line, next_item_line, next_section_line, prev_file_line,
    prev_item_line, prev_section_line, section_first_item_line,
};

/// Runs a git command in `repo_root` and returns stdout (or stderr if stdout is empty).
pub fn run_git(repo_root: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .current_dir(vee_core::path::to_os_path(repo_root))
        .args(args)
        .output()
        .with_context(|| format!("running git {:?}", args))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        let msg = if err.trim().is_empty() {
            stdout.trim()
        } else {
            err.trim()
        };
        // Probing commands like `rev-parse` / `check-ignore` fail normally outside repos or
        // on untracked refs; log those at DEBUG and operational failures at WARN.
        if matches!(
            args.first().copied(),
            Some("rev-parse" | "check-ignore" | "symbolic-ref" | "show-ref" | "config")
        ) {
            tracing::debug!(
                target: "vee_git",
                repo = %repo_root.display(),
                args = ?args,
                detail = %msg,
                "git probe exited non-zero"
            );
        } else {
            tracing::warn!(
                target: "vee_git",
                repo = %repo_root.display(),
                args = ?args,
                detail = %msg,
                "git command failed"
            );
        }
        return Err(anyhow!("git {:?} failed: {}", args, msg));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    if stdout.trim().is_empty() && !stderr.trim().is_empty() {
        Ok(stderr.into_owned())
    } else {
        Ok(stdout.into_owned())
    }
}

/// Discovers the nearest enclosing git repository root for `path`.
pub fn find_repo_root(path: &Path) -> Option<PathBuf> {
    let dir = if path.is_dir() { path } else { path.parent()? };
    let out = Command::new("git")
        .current_dir(vee_core::path::to_os_path(dir))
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
        Some(vee_core::path::canonicalize_path(Path::new(&s)))
    }
}

/// Resolves the path of the git index file (`.git/index`) without spawning a subprocess.
/// Supports worktrees/submodules where `.git` is a `gitdir: <path>` file.
pub fn index_path(repo_root: &Path) -> PathBuf {
    let dot_git = vee_core::path::join_path(repo_root, ".git");
    if dot_git.is_file()
        && let Ok(s) = std::fs::read_to_string(&dot_git)
        && let Some(dir) = s.trim().strip_prefix("gitdir:")
    {
        let dir = vee_core::path::normalize_path(Path::new(dir.trim()));
        let dir = if dir.is_absolute() {
            dir
        } else {
            vee_core::path::join_path(repo_root, dir)
        };
        return dir.join("index");
    }
    dot_git.join("index")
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

/// Computes a git-compatible (forward-slash separated) path for `file_path` relative to
/// `repo_root`, delegating Windows/Unix normalization to [`vee_core::path`].
pub fn repo_rel_path(repo_root: &Path, file_path: &Path) -> Option<String> {
    if let Some(rel) = vee_core::path::strip_prefix_normalized(file_path, repo_root) {
        return Some(vee_core::path::display_path(&rel));
    }

    let canon_root = vee_core::path::canonicalize_path(repo_root);
    let canon_file = vee_core::path::canonicalize_existing_or_parent(file_path);
    let rel = vee_core::path::strip_prefix_normalized(&canon_file, &canon_root)?;
    Some(vee_core::path::display_path(&rel))
}

/// Resolves `path` to its canonical target if `path` itself is a symlink; otherwise returns
/// `path` unchanged. Used by gitsigns / hunk staging / line blame so opening a symlinked file
/// (e.g. `CLAUDE.md -> AGENTS.md`) diffs and acts against the target file rather than the
/// symlink blob in the git index.
pub fn resolve_symlink_path(path: &Path) -> std::borrow::Cow<'_, Path> {
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
        && let Ok(canon) = vee_core::path::try_canonicalize_path(path)
    {
        return std::borrow::Cow::Owned(canon);
    }
    std::borrow::Cow::Borrowed(path)
}

/// Loads the git index (`:0:<rel_path>`) text once for caching in memory.
pub fn load_git_index_base(repo_root: &Path, file_path: &Path) -> Option<String> {
    let resolved = resolve_symlink_path(file_path);
    let rel = repo_rel_path(repo_root, &resolved)?;
    let spec = format!(":0:{rel}");
    run_git(repo_root, &["show", &spec]).ok()
}

/// Returns `true` if `file_path` (or any of its parent directories inside `repo_root`) is ignored
/// by git (`.gitignore`, `.git/info/exclude`, global excludes) or lives inside `.git/`.
pub fn is_git_ignored(repo_root: &Path, file_path: &Path) -> bool {
    let resolved = resolve_symlink_path(file_path);
    let Some(rel) = repo_rel_path(repo_root, &resolved) else {
        return false;
    };
    if rel == ".git" || rel.starts_with(".git/") {
        return true;
    }
    Command::new("git")
        .current_dir(vee_core::path::to_os_path(repo_root))
        .args(["check-ignore", "-q", "--", &rel])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Computes `gitsigns.nvim`-style signcolumn markers and hunks for a buffer against git index.
pub fn compute_git_signs(
    repo_root: &Path,
    file_path: &Path,
    current_text: &str,
) -> (HashMap<usize, GitSignKind>, Vec<GitHunk>) {
    let resolved = resolve_symlink_path(file_path);
    if repo_rel_path(repo_root, &resolved).is_none() {
        return (HashMap::new(), Vec::new());
    }
    match load_git_index_base(repo_root, &resolved) {
        Some(base_text) => compute_diff_signs(&base_text, current_text),
        None => {
            if is_git_ignored(repo_root, &resolved) {
                return (HashMap::new(), Vec::new());
            }
            // Untracked non-ignored file: mark all lines as Added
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
    let resolved = resolve_symlink_path(file_path);
    let rel = repo_rel_path(repo_root, &resolved)
        .ok_or_else(|| anyhow!("path is outside git repository: {}", file_path.display()))?;
    let patch = hunk.to_patch(&rel);
    let mut child = Command::new("git")
        .current_dir(vee_core::path::to_os_path(repo_root))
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
    let resolved = resolve_symlink_path(file_path);
    let rel = repo_rel_path(repo_root, &resolved)
        .ok_or_else(|| anyhow!("path is outside git repository: {}", file_path.display()))?;
    let range = format!("{line_1based},{line_1based}");
    run_git(repo_root, &["blame", "-L", &range, "--porcelain", &rel])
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

        // `=` toggles inline diff in status buffer & produces hunk patches + highlights
        status.refresh().unwrap();
        assert_eq!(status.unstaged.len(), 1);
        let u_entry = status.unstaged[0].clone();
        status.toggle_inline_diff(&u_entry);
        let (rendered, line_info) = status.render();
        assert!(rendered.contains("Head:"));
        assert!(rendered.contains("Unstaged (1)"));
        assert!(rendered.contains("+line2_edited"));

        let spans = highlight_fugitive_status(&rendered);
        assert!(spans.iter().any(|s| s.capture == "fugitive.header"));
        assert!(
            spans
                .iter()
                .any(|s| s.capture == "fugitive.heading.unstaged")
        );
        assert!(spans.iter().any(|s| s.capture == "diff.plus"));
        assert!(spans.iter().any(|s| s.capture == "diff.minus"));
        assert!(spans.iter().any(|s| s.capture == "diff.hunk"));
        // Spans must be strictly non-overlapping & sorted
        for w in spans.windows(2) {
            assert!(w[0].end_byte <= w[1].start_byte);
        }

        // Hunk-level staging via StatusLineInfo
        let hunk_patch = line_info
            .iter()
            .find_map(|i| i.hunk_patch().map(|(e, p)| (e.clone(), p.to_string())))
            .expect("should have inline diff hunk patch");
        status
            .stage_hunk_patch(&hunk_patch.0, &hunk_patch.1)
            .unwrap();
        assert_eq!(status.staged.len(), 1);
    }

    #[test]
    fn fugitive_operations_stash_revert_fixup_object_and_highlighters() {
        let dir = tempdir().unwrap();
        let root = dir.path();

        run_git(root, &["init"]).unwrap();
        run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
        run_git(root, &["config", "user.name", "Vee Test"]).unwrap();

        let file = root.join("a.txt");
        std::fs::write(&file, "one\ntwo\n").unwrap();
        git_write(root, &file).unwrap();
        git_commit(root, "first", false).unwrap();

        // Modify and stash (`czz`) then pop (`czp`)
        std::fs::write(&file, "one\ntwo\nthree\n").unwrap();
        git_stash_push(root, false, false, false, false).unwrap();
        let status = GitStatusView::load(root).unwrap();
        assert_eq!(status.stashes.len(), 1);
        assert!(status.unstaged.is_empty());

        git_stash_pop(root, 0, false).unwrap();
        let status = GitStatusView::load(root).unwrap();
        assert!(status.stashes.is_empty());
        assert_eq!(status.unstaged.len(), 1);

        // Commit second, then test :Gedit object resolution & blame highlighting
        git_write(root, &file).unwrap();
        git_commit(root, "second", false).unwrap();

        let obj = resolve_fugitive_object(root, "HEAD~1:%", Some(&file)).unwrap();
        match obj {
            ResolvedFugitiveObject::GitObject { content, .. } => {
                assert_eq!(content, "one\ntwo\n");
            }
            other => panic!("expected GitObject, got {other:?}"),
        }

        let blame = git_blame(root, &file).unwrap();
        let blame_spans = highlight_git_blame(&blame);
        assert!(!blame_spans.is_empty());
        for w in blame_spans.windows(2) {
            assert!(w[0].end_byte <= w[1].start_byte);
        }

        // Revert second commit (`crc`)
        let head_hash = run_git(root, &["rev-parse", "--short", "HEAD"])
            .unwrap()
            .trim()
            .to_string();
        git_revert(root, &head_hash, false).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "one\ntwo\n");
    }

    #[test]
    fn gitsigns_nested_and_canonical_paths() {
        let dir = tempdir().unwrap();
        let root = dir.path();

        run_git(root, &["init"]).unwrap();
        run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
        run_git(root, &["config", "user.name", "Vee Test"]).unwrap();

        let nested_dir = root.join("crates").join("sub");
        std::fs::create_dir_all(&nested_dir).unwrap();
        let file = nested_dir.join("mod.rs");
        std::fs::write(&file, "fn a() {}\nfn b() {}\n").unwrap();

        // Use find_repo_root (forward slashes on Windows) + canonicalized file path (\\?\ on Windows)
        let discovered_root = find_repo_root(&file).expect("should find repo root");
        let canon_file = std::fs::canonicalize(&file).unwrap();

        git_write(&discovered_root, &canon_file).unwrap();
        git_commit(&discovered_root, "add nested file", false).unwrap();

        // Clean tracked file in subdirectory must have NO signs (not all '+')
        let clean = "fn a() {}\nfn b() {}\n";
        assert_eq!(
            load_git_index_base(&discovered_root, &canon_file).as_deref(),
            Some(clean)
        );
        let (signs, hunks) = compute_git_signs(&discovered_root, &canon_file, clean);
        assert!(
            signs.is_empty(),
            "expected no signs for clean file, got {signs:?}"
        );
        assert!(hunks.is_empty());

        // Edited file produces accurate signs & hunk staging works with forward-slash patch paths
        let edited = "fn a() {}\nfn b_changed() {}\n";
        std::fs::write(&canon_file, edited).unwrap();
        let (signs, hunks) = compute_git_signs(&discovered_root, &canon_file, edited);
        assert_eq!(signs.len(), 1);
        assert_eq!(signs.get(&1), Some(&GitSignKind::Modified));
        assert_eq!(hunks.len(), 1);

        // :Gread and stage_hunk also work on nested canonical paths
        assert_eq!(git_read(&discovered_root, &canon_file).unwrap(), clean);
        stage_hunk(&discovered_root, &canon_file, &hunks[0]).unwrap();
        let (after_stage, _) = compute_git_signs(&discovered_root, &canon_file, edited);
        assert!(after_stage.is_empty());

        // Fugitive % expansion uses forward slashes
        let obj = resolve_fugitive_object(&discovered_root, ":0:%", Some(&canon_file)).unwrap();
        match obj {
            ResolvedFugitiveObject::GitObject { content, .. } => assert_eq!(content, edited),
            other => panic!("expected GitObject, got {other:?}"),
        }
    }

    #[cfg(windows)]
    #[test]
    fn repo_rel_path_windows_formats() {
        let root = Path::new("C:/Users/dev/repo");
        assert_eq!(
            repo_rel_path(root, Path::new(r"\\?\C:\Users\dev\repo\src\main.rs")).as_deref(),
            Some("src/main.rs")
        );
        assert_eq!(
            repo_rel_path(
                Path::new("c:/Users/dev/repo"),
                Path::new(r"C:\Users\dev\repo\a\b\c.rs"),
            )
            .as_deref(),
            Some("a/b/c.rs")
        );
        assert_eq!(
            repo_rel_path(
                root,
                Path::new(r"\\?\C:\Users\dev\repo\does_not_exist\f.rs")
            )
            .as_deref(),
            Some("does_not_exist/f.rs")
        );
        assert_eq!(
            repo_rel_path(root, Path::new(r"C:\Users\other\file.rs")),
            None
        );
    }

    #[test]
    fn gitsigns_symlink_matches_target_file() {
        let dir = tempdir().unwrap();
        let root = dir.path();

        run_git(root, &["init"]).unwrap();
        run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
        run_git(root, &["config", "user.name", "Vee Test"]).unwrap();
        run_git(root, &["config", "core.symlinks", "true"]).unwrap();

        let target = root.join("AGENTS.md");
        let link = root.join("CLAUDE.md");
        let initial = "# Requirements\n- rule 1\n- rule 2\n";
        std::fs::write(&target, initial).unwrap();

        #[cfg(unix)]
        let symlink_res = std::os::unix::fs::symlink("AGENTS.md", &link);
        #[cfg(windows)]
        let symlink_res = std::os::windows::fs::symlink_file("AGENTS.md", &link);
        if let Err(e) = symlink_res {
            // Unprivileged Windows environments without Developer Mode cannot create symlinks.
            if e.kind() == std::io::ErrorKind::PermissionDenied {
                return;
            }
            panic!("failed to create symlink: {e}");
        }

        let discovered_root = find_repo_root(&target).unwrap();
        run_git(&discovered_root, &["add", "AGENTS.md", "CLAUDE.md"]).unwrap();
        git_commit(&discovered_root, "add target and symlink", false).unwrap();

        // Clean symlinked file must match target (no signs, not '~' on every line)
        let (target_signs, _) = compute_git_signs(&discovered_root, &target, initial);
        let (link_signs, _) = compute_git_signs(&discovered_root, &link, initial);
        assert!(target_signs.is_empty());
        assert_eq!(link_signs, target_signs);

        // Edited target produces identical signs and hunks through the symlink
        let edited = "# Requirements\n- rule 1 edited\n- rule 2\n- rule 3\n";
        std::fs::write(&target, edited).unwrap();
        let (target_signs, target_hunks) = compute_git_signs(&discovered_root, &target, edited);
        let (link_signs, link_hunks) = compute_git_signs(&discovered_root, &link, edited);
        assert_eq!(link_signs, target_signs);
        assert_eq!(link_hunks, target_hunks);
        assert_eq!(link_signs.get(&1), Some(&GitSignKind::Modified));
        assert_eq!(link_signs.get(&3), Some(&GitSignKind::Added));

        // Staging a hunk via the symlink stages it against AGENTS.md
        stage_hunk(&discovered_root, &link, &link_hunks[0]).unwrap();
        let (after_signs, _) = compute_git_signs(&discovered_root, &link, edited);
        assert_eq!(after_signs.get(&1), None);
        assert_eq!(after_signs.get(&3), Some(&GitSignKind::Added));

        // Symlink pointing outside the repo produces empty signs (not all '+')
        let outside_dir = tempdir().unwrap();
        let outside_file = outside_dir.path().join("external.txt");
        std::fs::write(&outside_file, "outside\n").unwrap();
        let outside_link = root.join("EXT.txt");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside_file, &outside_link).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_file(&outside_file, &outside_link).unwrap();
        let (ext_signs, ext_hunks) =
            compute_git_signs(&discovered_root, &outside_link, "outside\n");
        assert!(ext_signs.is_empty());
        assert!(ext_hunks.is_empty());
    }

    #[test]
    fn gitsigns_suppressed_for_gitignored_files_and_dirs() {
        let dir = tempdir().unwrap();
        let root = dir.path();

        run_git(root, &["init"]).unwrap();
        run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
        run_git(root, &["config", "user.name", "Vee Test"]).unwrap();

        std::fs::write(root.join(".gitignore"), "*.log\nignored_dir/\n").unwrap();
        run_git(root, &["add", ".gitignore"]).unwrap();
        git_commit(root, "add gitignore", false).unwrap();

        let discovered_root = find_repo_root(&root.join(".gitignore")).unwrap();

        // Ignored file matching pattern -> no gitsigns
        let ignored_file = root.join("debug.log");
        std::fs::write(&ignored_file, "line1\nline2\n").unwrap();
        assert!(is_git_ignored(&discovered_root, &ignored_file));
        let (signs, hunks) = compute_git_signs(&discovered_root, &ignored_file, "line1\nline2\n");
        assert!(signs.is_empty());
        assert!(hunks.is_empty());

        // File nested inside ignored directory -> no gitsigns
        let nested_dir = root.join("ignored_dir").join("sub");
        std::fs::create_dir_all(&nested_dir).unwrap();
        let nested_file = nested_dir.join("data.txt");
        std::fs::write(&nested_file, "secret\n").unwrap();
        assert!(is_git_ignored(&discovered_root, &nested_file));
        let (signs, hunks) = compute_git_signs(&discovered_root, &nested_file, "secret\n");
        assert!(signs.is_empty());
        assert!(hunks.is_empty());

        // File inside .git/ -> no gitsigns
        let git_cfg = root.join(".git").join("config");
        assert!(is_git_ignored(&discovered_root, &git_cfg));
        let (signs, hunks) = compute_git_signs(&discovered_root, &git_cfg, "[core]\n");
        assert!(signs.is_empty());
        assert!(hunks.is_empty());

        // Regular untracked file -> still shows Added signs
        let untracked = root.join("new.txt");
        std::fs::write(&untracked, "hello\nworld\n").unwrap();
        assert!(!is_git_ignored(&discovered_root, &untracked));
        let (signs, _) = compute_git_signs(&discovered_root, &untracked, "hello\nworld\n");
        assert_eq!(signs.get(&0), Some(&GitSignKind::Added));
        assert_eq!(signs.get(&1), Some(&GitSignKind::Added));

        // Force-added tracked file matching .gitignore -> still diffs against index
        let forced = root.join("tracked.log");
        std::fs::write(&forced, "v1\n").unwrap();
        run_git(&discovered_root, &["add", "-f", "tracked.log"]).unwrap();
        let (signs, _) = compute_git_signs(&discovered_root, &forced, "v1\nv2\n");
        assert_eq!(signs.get(&0), None);
        assert_eq!(signs.get(&1), Some(&GitSignKind::Added));
    }

    #[test]
    fn fugitive_conflict_staged_unstaged_and_actions() {
        let dir = tempdir().unwrap();
        let root = dir.path();

        run_git(root, &["init", "-b", "main"]).unwrap();
        run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
        run_git(root, &["config", "user.name", "Vee Test"]).unwrap();

        std::fs::write(root.join("uu.txt"), "base1\nbase2\n").unwrap();
        std::fs::write(root.join("du.txt"), "base_du\n").unwrap();
        std::fs::write(root.join("ud.txt"), "base_ud\n").unwrap();
        run_git(root, &["add", "-A"]).unwrap();
        run_git(root, &["commit", "-m", "base"]).unwrap();

        run_git(root, &["checkout", "-b", "other"]).unwrap();
        std::fs::write(root.join("uu.txt"), "theirs1\nbase2\n").unwrap();
        std::fs::write(root.join("du.txt"), "theirs_du\n").unwrap();
        run_git(root, &["rm", "ud.txt"]).unwrap();
        std::fs::write(root.join("aa.txt"), "theirs_aa\n").unwrap();
        run_git(root, &["add", "-A"]).unwrap();
        run_git(root, &["commit", "-m", "other"]).unwrap();

        run_git(root, &["checkout", "main"]).unwrap();
        std::fs::write(root.join("uu.txt"), "ours1\nbase2\n").unwrap();
        run_git(root, &["rm", "du.txt"]).unwrap();
        std::fs::write(root.join("ud.txt"), "ours_ud\n").unwrap();
        std::fs::write(root.join("aa.txt"), "ours_aa\n").unwrap();
        run_git(root, &["add", "-A"]).unwrap();
        run_git(root, &["commit", "-m", "ours"]).unwrap();

        // Trigger merge conflicts (`UU`, `AA`, `DU`, `UD`)
        assert!(run_git(root, &["merge", "other"]).is_err());

        let mut status = GitStatusView::load(root).unwrap();
        // Every conflict appears in BOTH Unstaged (Y) and Staged (X), matching vim-fugitive
        assert_eq!(status.unstaged.len(), 4);
        assert_eq!(status.staged.len(), 4);
        assert_eq!(
            status.status_code_in_section(StatusSection::Unstaged, "uu.txt"),
            Some('U')
        );
        assert_eq!(
            status.status_code_in_section(StatusSection::Staged, "uu.txt"),
            Some('U')
        );
        assert_eq!(
            status.status_code_in_section(StatusSection::Unstaged, "aa.txt"),
            Some('A')
        );
        assert_eq!(
            status.status_code_in_section(StatusSection::Staged, "aa.txt"),
            Some('A')
        );
        assert_eq!(
            status.status_code_in_section(StatusSection::Unstaged, "du.txt"),
            Some('U')
        );
        assert_eq!(
            status.status_code_in_section(StatusSection::Staged, "du.txt"),
            Some('D')
        );
        assert_eq!(
            status.status_code_in_section(StatusSection::Unstaged, "ud.txt"),
            Some('D')
        );
        assert_eq!(
            status.status_code_in_section(StatusSection::Staged, "ud.txt"),
            Some('U')
        );
        assert!(status.unstaged.iter().all(|e| e.is_conflict));
        assert!(status.staged.iter().all(|e| e.is_conflict));

        // Inline diff on Unstaged `U uu.txt` expands combined `@@@` hunk, and hunk-level apply is rejected cleanly
        let uu_unstaged = status
            .unstaged
            .iter()
            .find(|e| e.path == "uu.txt")
            .unwrap()
            .clone();
        let uu_staged = status
            .staged
            .iter()
            .find(|e| e.path == "uu.txt")
            .unwrap()
            .clone();
        status.toggle_inline_diff(&uu_unstaged);
        let (rendered, line_info) = status.render();
        assert!(rendered.contains("Unstaged (4)"));
        assert!(rendered.contains("Staged (4)"));
        assert!(rendered.contains("@@@ "));
        let (_, patch) = line_info
            .iter()
            .find_map(|li| li.hunk_patch())
            .expect("expected expanded combined conflict hunk");
        assert!(status.stage_hunk_patch(&uu_unstaged, patch).is_err());
        assert!(status.discard_hunk_patch(&uu_unstaged, patch).is_err());

        // `s` on Staged conflict is a no-op; `u` on Unstaged `U` conflict is a no-op
        status.stage_entry(&uu_staged).unwrap();
        assert_eq!(
            status.status_code_in_section(StatusSection::Staged, "uu.txt"),
            Some('U')
        );
        status.unstage_entry(&uu_unstaged).unwrap();
        assert_eq!(
            status.status_code_in_section(StatusSection::Staged, "uu.txt"),
            Some('U')
        );

        // Bare `X` on UU conflict guides user instead of failing with raw git checkout error
        let err = status
            .discard_entry_with_count(&uu_unstaged, None)
            .unwrap_err();
        assert!(
            err.to_string().contains("2X") && err.to_string().contains("3X"),
            "unexpected error: {err}"
        );

        // `2X` checks out --ours, `3X` checks out --theirs
        status
            .discard_entry_with_count(&uu_unstaged, Some(2))
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("uu.txt")).unwrap(),
            "ours1\nbase2\n"
        );
        status
            .discard_entry_with_count(&uu_staged, Some(3))
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("uu.txt")).unwrap(),
            "theirs1\nbase2\n"
        );

        // `u` on Staged `U uu.txt` runs `git reset -q -- uu.txt` (does NOT `rm --cached`!)
        status.unstage_entry(&uu_staged).unwrap();
        assert_eq!(
            status.status_code_in_section(StatusSection::Staged, "uu.txt"),
            None
        );
        assert_eq!(
            status.status_code_in_section(StatusSection::Unstaged, "uu.txt"),
            Some('M')
        );
        assert!(status.untracked.is_empty());

        // `2X` on `DU` (Staged = D) removes worktree file, then `s` resolves it cleanly
        let du_unstaged = status
            .unstaged
            .iter()
            .find(|e| e.path == "du.txt")
            .unwrap()
            .clone();
        status
            .discard_entry_with_count(&du_unstaged, Some(2))
            .unwrap();
        assert!(!root.join("du.txt").exists());
        status.stage_entry(&du_unstaged).unwrap();
        assert_eq!(
            status.status_code_in_section(StatusSection::Unstaged, "du.txt"),
            None
        );
        assert_eq!(
            status.status_code_in_section(StatusSection::Staged, "du.txt"),
            None
        );

        // `3X` on `UD` (Unstaged = D) removes worktree file, then `s` stages deletion (`D ud.txt`)
        let ud_unstaged = status
            .unstaged
            .iter()
            .find(|e| e.path == "ud.txt")
            .unwrap()
            .clone();
        status
            .discard_entry_with_count(&ud_unstaged, Some(3))
            .unwrap();
        assert!(!root.join("ud.txt").exists());
        status.stage_entry(&ud_unstaged).unwrap();
        assert_eq!(
            status.status_code_in_section(StatusSection::Unstaged, "ud.txt"),
            None
        );
        assert_eq!(
            status.status_code_in_section(StatusSection::Staged, "ud.txt"),
            Some('D')
        );

        // `s` on `Unstaged` `A aa.txt` resolves `AA` into `Staged`
        let aa_unstaged = status
            .unstaged
            .iter()
            .find(|e| e.path == "aa.txt")
            .unwrap()
            .clone();
        status.stage_entry(&aa_unstaged).unwrap();
        assert_eq!(
            status.status_code_in_section(StatusSection::Unstaged, "aa.txt"),
            None
        );
        assert_eq!(
            status.status_code_in_section(StatusSection::Staged, "aa.txt"),
            Some('M')
        );
    }
}
