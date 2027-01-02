use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::ops::{apply_patch, git_dir};
use crate::run_git;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StatusSection {
    Rebasing,
    Sequencing,
    Untracked,
    Unstaged,
    Staged,
    Unpushed,
    Unpulled,
    Stashes,
    Recent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusEntry {
    pub path: String,
    /// Original path for renames (`R old -> new`), if any.
    pub orig_path: Option<String>,
    pub code: char,
    pub section: StatusSection,
    pub is_conflict: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitEntry {
    pub hash: String,
    pub subject: String,
    pub instruction: Option<String>,
    pub section: StatusSection,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StashEntry {
    pub index: usize,
    pub reference: String,
    pub subject: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineDiffHunk {
    pub header: String,
    pub lines: Vec<String>,
    /// Complete unified diff patch ready to feed to `git apply`.
    pub patch: String,
}

/// Per-line semantic metadata for the rendered Fugitive status buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusLineInfo {
    Header {
        key: String,
        value: String,
    },
    SectionHeading {
        section: StatusSection,
        title: String,
    },
    File(StatusEntry),
    DiffHunkHeader {
        entry: StatusEntry,
        hunk_index: usize,
        patch: String,
        /// 0-based target line in the working-tree file.
        target_line: usize,
    },
    DiffLine {
        entry: StatusEntry,
        hunk_index: usize,
        line_index: usize,
        patch: String,
        /// 0-based target line in the working-tree file.
        target_line: usize,
    },
    Commit(CommitEntry),
    Stash(StashEntry),
    Blank,
}

impl StatusLineInfo {
    pub fn file_entry(&self) -> Option<&StatusEntry> {
        match self {
            StatusLineInfo::File(e)
            | StatusLineInfo::DiffHunkHeader { entry: e, .. }
            | StatusLineInfo::DiffLine { entry: e, .. } => Some(e),
            _ => None,
        }
    }

    pub fn hunk_patch(&self) -> Option<(&StatusEntry, &str)> {
        match self {
            StatusLineInfo::DiffHunkHeader { entry, patch, .. }
            | StatusLineInfo::DiffLine { entry, patch, .. } => Some((entry, patch.as_str())),
            _ => None,
        }
    }

    pub fn commit_hash(&self) -> Option<&str> {
        match self {
            StatusLineInfo::Commit(c) => Some(c.hash.as_str()),
            StatusLineInfo::Stash(s) => Some(s.reference.as_str()),
            _ => None,
        }
    }

    pub fn is_navigable_item(&self) -> bool {
        matches!(
            self,
            StatusLineInfo::File(_)
                | StatusLineInfo::DiffHunkHeader { .. }
                | StatusLineInfo::Commit(_)
                | StatusLineInfo::Stash(_)
        )
    }
}

/// Parses a `git diff` output for a single file into individual hunks with valid patches.
fn parse_file_diff_hunks(diff_output: &str) -> Vec<InlineDiffHunk> {
    let mut header_lines: Vec<&str> = Vec::new();
    let mut hunks: Vec<InlineDiffHunk> = Vec::new();
    let mut current_hunk_header: Option<String> = None;
    let mut current_hunk_lines: Vec<String> = Vec::new();

    for line in diff_output.lines() {
        if line.starts_with("@@ ") || line.starts_with("@@@ ") {
            if let Some(hdr) = current_hunk_header.take() {
                let patch = build_single_hunk_patch(&header_lines, &hdr, &current_hunk_lines);
                hunks.push(InlineDiffHunk {
                    header: hdr,
                    lines: std::mem::take(&mut current_hunk_lines),
                    patch,
                });
            }
            current_hunk_header = Some(line.to_string());
        } else if current_hunk_header.is_some() {
            current_hunk_lines.push(line.to_string());
        } else if line.starts_with("diff --git ")
            || line.starts_with("diff --cc ")
            || line.starts_with("diff --combined ")
            || line.starts_with("--- ")
            || line.starts_with("+++ ")
            || line.starts_with("new file mode ")
            || line.starts_with("deleted file mode ")
            || line.starts_with("old mode ")
            || line.starts_with("new mode ")
            || line.starts_with("rename ")
        {
            header_lines.push(line);
        }
    }

    if let Some(hdr) = current_hunk_header.take() {
        let patch = build_single_hunk_patch(&header_lines, &hdr, &current_hunk_lines);
        hunks.push(InlineDiffHunk {
            header: hdr,
            lines: current_hunk_lines,
            patch,
        });
    }

    hunks
}

fn build_single_hunk_patch(file_headers: &[&str], hunk_header: &str, body: &[String]) -> String {
    let mut out = String::new();
    for h in file_headers {
        out.push_str(h);
        out.push('\n');
    }
    out.push_str(hunk_header);
    out.push('\n');
    for b in body {
        out.push_str(b);
        out.push('\n');
    }
    out
}

#[derive(Debug, Clone)]
pub struct GitStatusView {
    pub repo_root: PathBuf,
    pub head: String,
    pub pull_label: Option<(String, String)>, // e.g. ("Merge", "origin/main") or ("Rebase", "origin/main")
    pub push_target: Option<String>,
    pub rebasing_head: Option<String>,
    pub rebasing: Vec<CommitEntry>,
    pub sequencing_label: Option<String>,
    pub sequencing: Vec<CommitEntry>,
    pub untracked: Vec<StatusEntry>,
    pub unstaged: Vec<StatusEntry>,
    pub staged: Vec<StatusEntry>,
    pub unpushed_label: Option<String>,
    pub unpushed: Vec<CommitEntry>,
    pub unpulled_label: Option<String>,
    pub unpulled: Vec<CommitEntry>,
    pub stashes: Vec<StashEntry>,
    pub recent_commits: Vec<CommitEntry>,
    /// Tracks which `(section, path)` entries have inline diff expanded (`=` / `>` keys).
    pub expanded_diffs: HashSet<(StatusSection, String)>,
}

/// Parsed header from the `## ...` line of `git status --porcelain=v1 -b`.
#[derive(Debug, Default, PartialEq, Eq)]
struct PorcelainBranchHeader {
    branch: Option<String>,
    upstream: Option<String>,
    ahead: usize,
    behind: usize,
    unborn: bool,
    gone: bool,
}

fn parse_porcelain_branch_header(line: &str) -> PorcelainBranchHeader {
    let mut out = PorcelainBranchHeader::default();
    let Some(rest) = line.strip_prefix("## ") else {
        return out;
    };
    if let Some(b) = rest
        .strip_prefix("No commits yet on ")
        .or_else(|| rest.strip_prefix("Initial commit on "))
    {
        out.unborn = true;
        out.branch = Some(b.trim().to_string());
        return out;
    }
    if rest.starts_with("HEAD (no branch)") {
        return out;
    }
    if let Some((local, rhs)) = rest.split_once("...") {
        out.branch = Some(local.to_string());
        if let Some((up, bracket)) = rhs.split_once(" [") {
            out.upstream = Some(up.to_string());
            let inner = bracket.trim_end_matches(']');
            for part in inner.split(',') {
                let p = part.trim();
                if let Some(n) = p.strip_prefix("ahead ") {
                    out.ahead = n.parse().unwrap_or(0);
                } else if let Some(n) = p.strip_prefix("behind ") {
                    out.behind = n.parse().unwrap_or(0);
                } else if p == "gone" {
                    out.gone = true;
                }
            }
        } else {
            out.upstream = Some(rhs.trim().to_string());
        }
    } else {
        out.branch = Some(rest.trim().to_string());
    }
    out
}

impl GitStatusView {
    pub fn load(repo_root: impl AsRef<Path>) -> Result<Self> {
        let repo_root = repo_root.as_ref().to_path_buf();

        // Run independent git metadata queries concurrently to minimize subprocess wall-clock time.
        let (porcelain_res, gdir, rebase_cfg_raw, push_target_raw) = std::thread::scope(|s| {
            let root = repo_root.as_path();
            let h_status = s.spawn(move || run_git(root, &["status", "--porcelain=v1", "-b"]));
            let h_gdir = s.spawn(move || git_dir(root));
            let h_cfg = s.spawn(move || {
                run_git(
                    root,
                    &[
                        "config",
                        "--get-regexp",
                        r"^(branch\..*\.rebase|pull\.rebase)$",
                    ],
                )
                .ok()
            });
            let h_push = s.spawn(move || {
                run_git(
                    root,
                    &[
                        "rev-parse",
                        "--abbrev-ref",
                        "--symbolic-full-name",
                        "@{push}",
                    ],
                )
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
            });
            (
                h_status.join().unwrap_or_else(|_| {
                    tracing::error!(target: "vee_git::status", "git status worker thread panicked");
                    Err(anyhow::anyhow!("git status panicked"))
                }),
                h_gdir.join().unwrap_or(None),
                h_cfg.join().unwrap_or(None),
                h_push.join().unwrap_or(None),
            )
        });

        let porcelain = porcelain_res?;
        let mut lines_iter = porcelain.lines();
        let mut branch_hdr = PorcelainBranchHeader::default();
        let mut first_entry_line: Option<&str> = None;
        if let Some(first) = lines_iter.next() {
            if first.starts_with("## ") {
                branch_hdr = parse_porcelain_branch_header(first);
            } else {
                first_entry_line = Some(first);
            }
        }

        let branch = branch_hdr.branch.clone();
        let head = if branch_hdr.unborn {
            branch_hdr
                .branch
                .clone()
                .unwrap_or_else(|| "(unborn)".to_string())
        } else if let Some(ref b) = branch {
            b.clone()
        } else {
            run_git(&repo_root, &["rev-parse", "--short", "HEAD"])
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|_| "(unborn)".to_string())
        };

        let upstream = if branch_hdr.gone {
            None
        } else {
            branch_hdr.upstream.clone()
        };

        let pull_label = upstream.as_ref().map(|u| {
            let mut branch_rebase: Option<String> = None;
            let mut pull_rebase: Option<String> = None;
            let branch_key = branch.as_deref().map(|b| format!("branch.{b}.rebase"));
            if let Some(ref raw) = rebase_cfg_raw {
                for line in raw.lines() {
                    if let Some((k, v)) = line.split_once(' ') {
                        if branch_key.as_deref() == Some(k) {
                            branch_rebase = Some(v.trim().to_lowercase());
                        } else if k == "pull.rebase" {
                            pull_rebase = Some(v.trim().to_lowercase());
                        }
                    }
                }
            }
            let rebase_cfg = branch_rebase.or(pull_rebase);
            let label = match rebase_cfg.as_deref() {
                Some("true" | "merges" | "interactive" | "preserve") => "Rebase",
                Some("false") => "Merge",
                _ => "Pull",
            };
            (label.to_string(), u.clone())
        });

        let push_target = push_target_raw.filter(|s| Some(s) != upstream.as_ref());

        let mut untracked = Vec::new();
        let mut unstaged = Vec::new();
        let mut staged = Vec::new();

        for line in first_entry_line.into_iter().chain(lines_iter) {
            if line.len() < 4 {
                continue;
            }
            let bytes = line.as_bytes();
            let x = bytes[0] as char;
            let y = bytes[1] as char;
            let raw_path = &line[3..];

            let (path, orig_path) = if let Some((old, new)) = raw_path.split_once(" -> ") {
                (unquote_git_path(new), Some(unquote_git_path(old)))
            } else {
                (unquote_git_path(raw_path), None)
            };

            if x == '?' && y == '?' {
                untracked.push(StatusEntry {
                    path,
                    orig_path: None,
                    code: '?',
                    section: StatusSection::Untracked,
                    is_conflict: false,
                });
            } else {
                // Match vim-fugitive: unmerged conflicts (`UU`, `AA`, `DD`, `AU`, `UA`, `DU`, `UD`)
                // appear in BOTH `Staged` (with `X` / ours code) and `Unstaged` (with `Y` / theirs code).
                let is_conflict = matches!((x, y), ('U', _) | (_, 'U') | ('A', 'A') | ('D', 'D'));
                if x != ' ' && x != '?' && x != '!' {
                    staged.push(StatusEntry {
                        path: path.clone(),
                        orig_path: orig_path.clone(),
                        code: x,
                        section: StatusSection::Staged,
                        is_conflict,
                    });
                }
                if y != ' ' && y != '?' && y != '!' {
                    unstaged.push(StatusEntry {
                        path,
                        orig_path,
                        code: y,
                        section: StatusSection::Unstaged,
                        is_conflict,
                    });
                }
            }
        }

        // Rebase / Cherry-pick / Revert state from `.git/`
        let (rebasing_head, rebasing) = load_rebase_state(gdir.as_deref());
        let (sequencing_label, sequencing) = load_sequencing_state(&repo_root, gdir.as_deref());

        let has_stash_ref = gdir
            .as_deref()
            .is_none_or(|d| d.join("refs/stash").exists() || d.join("logs/refs/stash").exists());

        // Second parallel wave: only query commit logs & stashes that are actually needed.
        let (unpushed_label, unpushed, unpulled_label, unpulled, stashes, recent_commits) =
            std::thread::scope(|s| {
                let root = repo_root.as_path();
                let up_ref = upstream.as_deref();
                let ahead = branch_hdr.ahead;
                let behind = branch_hdr.behind;
                let is_rebasing = !rebasing.is_empty();
                let is_unborn = branch_hdr.unborn;

                let h_stashes = s.spawn(move || {
                    if !has_stash_ref {
                        return Vec::new();
                    }
                    run_git(root, &["stash", "list", "--pretty=format:%gd\t%s"])
                        .unwrap_or_default()
                        .lines()
                        .enumerate()
                        .filter_map(|(idx, line)| {
                            let (r, subj) = line.split_once('\t')?;
                            Some(StashEntry {
                                index: idx,
                                reference: r.to_string(),
                                subject: subj.to_string(),
                            })
                        })
                        .collect::<Vec<_>>()
                });

                let h_unpushed = s.spawn(move || -> (Option<String>, Vec<CommitEntry>) {
                    if is_unborn {
                        return (None, Vec::new());
                    }
                    if let Some(up) = up_ref {
                        if ahead > 0 {
                            let commits = query_log_commits(
                                root,
                                &[&format!("{up}..HEAD")],
                                StatusSection::Unpushed,
                                128,
                            );
                            if !commits.is_empty() {
                                return (Some(format!("Unpushed to {up}")), commits);
                            }
                        }
                    } else if !is_rebasing {
                        let has_remotes = run_git(root, &["remote"])
                            .map(|r| !r.trim().is_empty())
                            .unwrap_or(false);
                        if has_remotes {
                            let local_only = query_log_commits(
                                root,
                                &["HEAD", "--not", "--remotes"],
                                StatusSection::Unpushed,
                                64,
                            );
                            if !local_only.is_empty() {
                                return (Some("Unpushed to *".to_string()), local_only);
                            }
                        }
                    }
                    (None, Vec::new())
                });

                let h_unpulled = s.spawn(move || -> (Option<String>, Vec<CommitEntry>) {
                    if !is_unborn
                        && let Some(up) = up_ref
                        && behind > 0
                    {
                        let commits = query_log_commits(
                            root,
                            &[&format!("HEAD..{up}")],
                            StatusSection::Unpulled,
                            128,
                        );
                        if !commits.is_empty() {
                            return (Some(format!("Unpulled from {up}")), commits);
                        }
                    }
                    (None, Vec::new())
                });

                // When upstream is set and ahead == 0 && behind == 0, we already know we need recent commits;
                // fetch them in parallel with stashes!
                let need_recent_now = !is_unborn && up_ref.is_some() && ahead == 0 && behind == 0;
                let h_recent = s.spawn(move || {
                    if need_recent_now {
                        query_log_commits(root, &["HEAD"], StatusSection::Recent, 10)
                    } else {
                        Vec::new()
                    }
                });

                let (unpushed_label, unpushed) = h_unpushed.join().unwrap_or((None, Vec::new()));
                let (unpulled_label, unpulled) = h_unpulled.join().unwrap_or((None, Vec::new()));
                let stashes = h_stashes.join().unwrap_or_default();
                let mut recent_commits = h_recent.join().unwrap_or_default();
                if !need_recent_now && !is_unborn && unpushed.is_empty() && unpulled.is_empty() {
                    recent_commits = query_log_commits(root, &["HEAD"], StatusSection::Recent, 10);
                }
                (
                    unpushed_label,
                    unpushed,
                    unpulled_label,
                    unpulled,
                    stashes,
                    recent_commits,
                )
            });

        Ok(Self {
            repo_root,
            head,
            pull_label,
            push_target,
            rebasing_head,
            rebasing,
            sequencing_label,
            sequencing,
            untracked,
            unstaged,
            staged,
            unpushed_label,
            unpushed,
            unpulled_label,
            unpulled,
            stashes,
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

    /// Renders a `vim-fugitive`-accurate status buffer and returns `(text, line_info)`.
    pub fn render(&self) -> (String, Vec<StatusLineInfo>) {
        let mut lines: Vec<String> = Vec::new();
        let mut info: Vec<StatusLineInfo> = Vec::new();

        lines.push(format!("Head: {}", self.head));
        info.push(StatusLineInfo::Header {
            key: "Head".into(),
            value: self.head.clone(),
        });

        if let Some((label, target)) = &self.pull_label {
            lines.push(format!("{label}: {target}"));
            info.push(StatusLineInfo::Header {
                key: label.clone(),
                value: target.clone(),
            });
        }
        if let Some(push) = &self.push_target {
            lines.push(format!("Push: {push}"));
            info.push(StatusLineInfo::Header {
                key: "Push".into(),
                value: push.clone(),
            });
        }
        lines.push("Help: g?".to_string());
        info.push(StatusLineInfo::Header {
            key: "Help".into(),
            value: "g?".into(),
        });

        // Rebasing section
        if !self.rebasing.is_empty() {
            lines.push(String::new());
            info.push(StatusLineInfo::Blank);
            let title = format!(
                "Rebasing {}",
                self.rebasing_head.as_deref().unwrap_or("detached HEAD")
            );
            lines.push(format!("{title} ({})", self.rebasing.len()));
            info.push(StatusLineInfo::SectionHeading {
                section: StatusSection::Rebasing,
                title,
            });
            for c in &self.rebasing {
                let instr = c.instruction.as_deref().unwrap_or("pick");
                lines.push(format!("{instr} {} {}", c.hash, c.subject));
                info.push(StatusLineInfo::Commit(c.clone()));
            }
        }

        // Cherry Picking / Reverting section
        if !self.sequencing.is_empty() {
            lines.push(String::new());
            info.push(StatusLineInfo::Blank);
            let title = self
                .sequencing_label
                .clone()
                .unwrap_or_else(|| "Cherry Picking".into());
            lines.push(format!("{title} ({})", self.sequencing.len()));
            info.push(StatusLineInfo::SectionHeading {
                section: StatusSection::Sequencing,
                title,
            });
            for c in &self.sequencing {
                let instr = c.instruction.as_deref().unwrap_or("pick");
                lines.push(format!("{instr} {} {}", c.hash, c.subject));
                info.push(StatusLineInfo::Commit(c.clone()));
            }
        }

        // Untracked / Unstaged / Staged file sections
        let file_sections = [
            (StatusSection::Untracked, "Untracked", &self.untracked),
            (StatusSection::Unstaged, "Unstaged", &self.unstaged),
            (StatusSection::Staged, "Staged", &self.staged),
        ];

        for (sec, title, list) in file_sections {
            if list.is_empty() {
                continue;
            }
            lines.push(String::new());
            info.push(StatusLineInfo::Blank);
            lines.push(format!("{title} ({})", list.len()));
            info.push(StatusLineInfo::SectionHeading {
                section: sec,
                title: title.to_string(),
            });

            for entry in list {
                let display_path = match &entry.orig_path {
                    Some(orig) => format!("{orig} -> {}", entry.path),
                    None => entry.path.clone(),
                };
                lines.push(format!("{} {display_path}", entry.code));
                info.push(StatusLineInfo::File(entry.clone()));

                if self
                    .expanded_diffs
                    .contains(&(entry.section, entry.path.clone()))
                {
                    let hunks = self.load_inline_diff_hunks(entry);
                    for (h_idx, hunk) in hunks.into_iter().enumerate() {
                        let body_refs: Vec<&str> = hunk.lines.iter().map(String::as_str).collect();
                        let (header_target, body_targets) =
                            crate::ops::compute_hunk_target_lines(&hunk.header, &body_refs)
                                .unwrap_or_else(|| (0, vec![0; hunk.lines.len()]));
                        lines.push(hunk.header);
                        info.push(StatusLineInfo::DiffHunkHeader {
                            entry: entry.clone(),
                            hunk_index: h_idx,
                            patch: hunk.patch.clone(),
                            target_line: header_target,
                        });
                        for (l_idx, dl) in hunk.lines.into_iter().enumerate() {
                            lines.push(dl);
                            info.push(StatusLineInfo::DiffLine {
                                entry: entry.clone(),
                                hunk_index: h_idx,
                                line_index: l_idx,
                                patch: hunk.patch.clone(),
                                target_line: body_targets.get(l_idx).copied().unwrap_or(0),
                            });
                        }
                    }
                }
            }
        }

        // Unpushed commits
        if !self.unpushed.is_empty() {
            lines.push(String::new());
            info.push(StatusLineInfo::Blank);
            let title = self
                .unpushed_label
                .clone()
                .unwrap_or_else(|| "Unpushed".into());
            lines.push(format!("{title} ({})", self.unpushed.len()));
            info.push(StatusLineInfo::SectionHeading {
                section: StatusSection::Unpushed,
                title,
            });
            for c in &self.unpushed {
                lines.push(format!("{} {}", c.hash, c.subject));
                info.push(StatusLineInfo::Commit(c.clone()));
            }
        }

        // Unpulled commits
        if !self.unpulled.is_empty() {
            lines.push(String::new());
            info.push(StatusLineInfo::Blank);
            let title = self
                .unpulled_label
                .clone()
                .unwrap_or_else(|| "Unpulled".into());
            lines.push(format!("{title} ({})", self.unpulled.len()));
            info.push(StatusLineInfo::SectionHeading {
                section: StatusSection::Unpulled,
                title,
            });
            for c in &self.unpulled {
                lines.push(format!("{} {}", c.hash, c.subject));
                info.push(StatusLineInfo::Commit(c.clone()));
            }
        }

        // Stashes
        if !self.stashes.is_empty() {
            lines.push(String::new());
            info.push(StatusLineInfo::Blank);
            lines.push(format!("Stashes ({})", self.stashes.len()));
            info.push(StatusLineInfo::SectionHeading {
                section: StatusSection::Stashes,
                title: "Stashes".into(),
            });
            for s in &self.stashes {
                lines.push(format!("{} {}", s.reference, s.subject));
                info.push(StatusLineInfo::Stash(s.clone()));
            }
        }

        // Recent commits (when no unpushed/unpulled)
        if !self.recent_commits.is_empty() {
            lines.push(String::new());
            info.push(StatusLineInfo::Blank);
            lines.push(format!("Recent ({})", self.recent_commits.len()));
            info.push(StatusLineInfo::SectionHeading {
                section: StatusSection::Recent,
                title: "Recent".into(),
            });
            for c in &self.recent_commits {
                lines.push(format!("{} {}", c.hash, c.subject));
                info.push(StatusLineInfo::Commit(c.clone()));
            }
        }

        (lines.join("\n"), info)
    }

    fn load_inline_diff_hunks(&self, entry: &StatusEntry) -> Vec<InlineDiffHunk> {
        match entry.section {
            StatusSection::Staged => {
                let raw = run_git(&self.repo_root, &["diff", "--cached", "--", &entry.path])
                    .unwrap_or_default();
                parse_file_diff_hunks(&raw)
            }
            StatusSection::Unstaged => {
                let raw =
                    run_git(&self.repo_root, &["diff", "--", &entry.path]).unwrap_or_default();
                parse_file_diff_hunks(&raw)
            }
            StatusSection::Untracked => {
                let content =
                    std::fs::read_to_string(self.repo_root.join(&entry.path)).unwrap_or_default();
                let added: Vec<String> = content.lines().map(|l| format!("+{l}")).collect();
                if added.is_empty() {
                    return Vec::new();
                }
                let header = format!("@@ -0,0 +1,{} @@", added.len());
                vec![InlineDiffHunk {
                    header,
                    lines: added,
                    patch: String::new(),
                }]
            }
            _ => Vec::new(),
        }
    }

    fn is_combined_conflict_patch(entry: &StatusEntry, patch: &str) -> bool {
        entry.is_conflict
            || patch.starts_with("diff --cc ")
            || patch.starts_with("diff --combined ")
            || patch.contains("\n@@@ ")
            || patch.starts_with("@@@ ")
    }

    pub fn status_code_in_section(&self, section: StatusSection, path: &str) -> Option<char> {
        let list = match section {
            StatusSection::Untracked => &self.untracked,
            StatusSection::Unstaged => &self.unstaged,
            StatusSection::Staged => &self.staged,
            _ => return None,
        };
        list.iter().find(|e| e.path == path).map(|e| e.code)
    }

    pub fn stage_entry(&mut self, entry: &StatusEntry) -> Result<()> {
        match entry.section {
            StatusSection::Unstaged => {
                // `git add -A` stages modifications, deletions, and resolved conflict paths
                // (including `DD`/`DU`/`UD` where the working-tree file was removed).
                run_git(&self.repo_root, &["add", "-A", "--", &entry.path])?;
                self.refresh()
            }
            StatusSection::Untracked => {
                run_git(&self.repo_root, &["add", "--", &entry.path])?;
                self.refresh()
            }
            _ => Ok(()),
        }
    }

    pub fn unstage_entry(&mut self, entry: &StatusEntry) -> Result<()> {
        // Match vim-fugitive: `u` unstages any `Staged` entry (including conflicts) and
        // `Unstaged` entries with status `A` (intent-to-add ` A` or `AA`/`UA` conflicts).
        let can_unstage = entry.section == StatusSection::Staged
            || (entry.section == StatusSection::Unstaged && entry.code == 'A');
        if !can_unstage {
            return Ok(());
        }
        let mut reset_args: Vec<&str> = vec!["reset", "-q", "--", &entry.path];
        if let Some(orig) = entry.orig_path.as_deref() {
            reset_args.push(orig);
        }
        if run_git(&self.repo_root, &reset_args).is_err() {
            run_git(&self.repo_root, &["rm", "--cached", "--", &entry.path])?;
        }
        self.refresh()
    }

    pub fn toggle_stage(&mut self, entry: &StatusEntry) -> Result<()> {
        match entry.section {
            StatusSection::Staged => self.unstage_entry(entry),
            StatusSection::Unstaged | StatusSection::Untracked => self.stage_entry(entry),
            _ => Ok(()),
        }
    }

    pub fn stage_hunk_patch(&mut self, entry: &StatusEntry, patch: &str) -> Result<()> {
        if Self::is_combined_conflict_patch(entry, patch) {
            return Err(anyhow::anyhow!(
                "Cannot apply conflict hunk; stage the file with s or use 2X/3X"
            ));
        }
        if patch.is_empty() {
            return self.stage_entry(entry);
        }
        apply_patch(&self.repo_root, patch, true, false)?;
        self.refresh()
    }

    pub fn unstage_hunk_patch(&mut self, entry: &StatusEntry, patch: &str) -> Result<()> {
        if Self::is_combined_conflict_patch(entry, patch) {
            return Err(anyhow::anyhow!(
                "Cannot apply conflict hunk; unstage the file with u or use 2X/3X"
            ));
        }
        if patch.is_empty() {
            return self.unstage_entry(entry);
        }
        apply_patch(&self.repo_root, patch, true, true)?;
        self.refresh()
    }

    pub fn discard_hunk_patch(&mut self, entry: &StatusEntry, patch: &str) -> Result<()> {
        if Self::is_combined_conflict_patch(entry, patch) {
            return Err(anyhow::anyhow!(
                "Cannot apply conflict hunk; use 2X for --ours or 3X for --theirs"
            ));
        }
        if patch.is_empty() {
            return self.discard_entry(entry);
        }
        match entry.section {
            StatusSection::Unstaged => {
                apply_patch(&self.repo_root, patch, false, true)?;
                self.refresh()
            }
            StatusSection::Staged => {
                apply_patch(&self.repo_root, patch, true, true)?;
                self.refresh()
            }
            _ => self.discard_entry(entry),
        }
    }

    /// Stages all entries in a section (e.g., pressing `s` on `Untracked (N)` or `Unstaged (N)`).
    pub fn stage_section(&mut self, section: StatusSection) -> Result<()> {
        let (use_all, paths): (bool, Vec<String>) = match section {
            StatusSection::Untracked => (
                false,
                self.untracked.iter().map(|e| e.path.clone()).collect(),
            ),
            StatusSection::Unstaged => {
                (true, self.unstaged.iter().map(|e| e.path.clone()).collect())
            }
            _ => return Ok(()),
        };
        if paths.is_empty() {
            return Ok(());
        }
        let mut args: Vec<&str> = if use_all {
            vec!["add", "-A", "--"]
        } else {
            vec!["add", "--"]
        };
        args.extend(paths.iter().map(String::as_str));
        run_git(&self.repo_root, &args)?;
        self.refresh()
    }

    /// Unstages all entries in the Staged section (`u` on `Staged (N)`).
    pub fn unstage_section(&mut self, section: StatusSection) -> Result<()> {
        if section != StatusSection::Staged {
            return Ok(());
        }
        let _ = run_git(&self.repo_root, &["reset", "-q"]);
        self.refresh()
    }

    pub fn toggle_inline_diff(&mut self, entry: &StatusEntry) {
        let key = (entry.section, entry.path.clone());
        if !self.expanded_diffs.remove(&key) {
            self.expanded_diffs.insert(key);
        }
    }

    pub fn expand_inline_diff(&mut self, entry: &StatusEntry) {
        self.expanded_diffs
            .insert((entry.section, entry.path.clone()));
    }

    pub fn collapse_inline_diff(&mut self, entry: &StatusEntry) {
        self.expanded_diffs
            .remove(&(entry.section, entry.path.clone()));
    }

    pub fn toggle_section_diffs(&mut self, section: StatusSection, mode: Option<bool>) {
        let list: Vec<String> = match section {
            StatusSection::Untracked => self.untracked.iter().map(|e| e.path.clone()).collect(),
            StatusSection::Unstaged => self.unstaged.iter().map(|e| e.path.clone()).collect(),
            StatusSection::Staged => self.staged.iter().map(|e| e.path.clone()).collect(),
            _ => return,
        };
        let expand = match mode {
            Some(b) => b,
            None => list
                .iter()
                .any(|p| !self.expanded_diffs.contains(&(section, p.clone()))),
        };
        for p in list {
            if expand {
                self.expanded_diffs.insert((section, p));
            } else {
                self.expanded_diffs.remove(&(section, p));
            }
        }
    }

    /// Intent-to-add (`git add -N`) for untracked files (`I` / `P`).
    pub fn intent_to_add(&mut self, entry: &StatusEntry) -> Result<()> {
        run_git(&self.repo_root, &["add", "-N", "--", &entry.path])?;
        self.expanded_diffs
            .insert((StatusSection::Unstaged, entry.path.clone()));
        self.refresh()
    }

    fn remove_worktree_path(&self, rel_path: &str) -> Result<()> {
        let p = self.repo_root.join(rel_path);
        if p.is_dir() {
            std::fs::remove_dir_all(p)?;
        } else if p.exists() || p.symlink_metadata().is_ok() {
            std::fs::remove_file(p)?;
        }
        Ok(())
    }

    /// Discard change on a file (`X`). During merge conflict (matching `vim-fugitive`):
    /// - `count == 2` -> `--ours` (or remove worktree file when Staged side is `D`, e.g. `DU`)
    /// - `count == 3` -> `--theirs` (or remove worktree file when Unstaged side is `D`, e.g. `UD`)
    /// - bare `X` -> remove worktree file if `entry.code == 'U'` and counterpart is `D` (`DU`/`UD`),
    ///   otherwise guide the user with `"Use 2X for --ours or 3X for --theirs"`.
    pub fn discard_entry_with_count(
        &mut self,
        entry: &StatusEntry,
        count: Option<usize>,
    ) -> Result<()> {
        if entry.is_conflict {
            let staged_code = self.status_code_in_section(StatusSection::Staged, &entry.path);
            let unstaged_code = self.status_code_in_section(StatusSection::Unstaged, &entry.path);
            match count {
                Some(2) => {
                    if staged_code == Some('D') {
                        self.remove_worktree_path(&entry.path)?;
                    } else {
                        run_git(&self.repo_root, &["checkout", "--ours", "--", &entry.path])?;
                    }
                    return self.refresh();
                }
                Some(3) => {
                    if unstaged_code == Some('D') {
                        self.remove_worktree_path(&entry.path)?;
                    } else {
                        run_git(
                            &self.repo_root,
                            &["checkout", "--theirs", "--", &entry.path],
                        )?;
                    }
                    return self.refresh();
                }
                _ => {
                    let other_code = if entry.section == StatusSection::Staged {
                        unstaged_code
                    } else {
                        staged_code
                    };
                    if matches!(other_code, Some('A' | 'U'))
                        || (entry.code == 'D' && other_code == Some('D'))
                    {
                        return Err(anyhow::anyhow!("Use 2X for --ours or 3X for --theirs"));
                    }
                    if entry.code == 'U' {
                        self.remove_worktree_path(&entry.path)?;
                        return self.refresh();
                    }
                    return Err(anyhow::anyhow!("Use 2X for --ours or 3X for --theirs"));
                }
            }
        }
        self.discard_entry(entry)
    }

    pub fn discard_entry(&mut self, entry: &StatusEntry) -> Result<()> {
        match entry.section {
            StatusSection::Untracked => {
                self.remove_worktree_path(&entry.path)?;
            }
            StatusSection::Unstaged => {
                run_git(&self.repo_root, &["checkout", "--", &entry.path])?;
            }
            StatusSection::Staged => {
                self.unstage_entry(entry)?;
                return Ok(());
            }
            _ => {}
        }
        self.refresh()
    }
}

/// Navigation helpers over `StatusLineInfo` (mirrors `fugitive#MapJumps()`).
pub fn next_item_line(info: &[StatusLineInfo], cur: usize, count: usize) -> Option<usize> {
    let mut found = cur;
    let mut remaining = count.max(1);
    for (idx, item) in info.iter().enumerate().skip(cur + 1) {
        if item.is_navigable_item() {
            found = idx;
            remaining -= 1;
            if remaining == 0 {
                return Some(found);
            }
        }
    }
    if found != cur { Some(found) } else { None }
}

pub fn prev_item_line(info: &[StatusLineInfo], cur: usize, count: usize) -> Option<usize> {
    let mut found = cur;
    let mut remaining = count.max(1);
    for idx in (0..cur).rev() {
        if info[idx].is_navigable_item() {
            found = idx;
            remaining -= 1;
            if remaining == 0 {
                return Some(found);
            }
        }
    }
    if found != cur { Some(found) } else { None }
}

pub fn next_file_line(info: &[StatusLineInfo], cur: usize, count: usize) -> Option<usize> {
    let mut found = cur;
    let mut remaining = count.max(1);
    for (idx, item) in info.iter().enumerate().skip(cur + 1) {
        if matches!(item, StatusLineInfo::File(_)) {
            found = idx;
            remaining -= 1;
            if remaining == 0 {
                return Some(found);
            }
        }
    }
    if found != cur { Some(found) } else { None }
}

pub fn prev_file_line(info: &[StatusLineInfo], cur: usize, count: usize) -> Option<usize> {
    let mut found = cur;
    let mut remaining = count.max(1);
    for idx in (0..cur).rev() {
        if matches!(info[idx], StatusLineInfo::File(_)) {
            found = idx;
            remaining -= 1;
            if remaining == 0 {
                return Some(found);
            }
        }
    }
    if found != cur { Some(found) } else { None }
}

pub fn next_section_line(info: &[StatusLineInfo], cur: usize, count: usize) -> Option<usize> {
    let mut found = cur;
    let mut remaining = count.max(1);
    for (idx, item) in info.iter().enumerate().skip(cur + 1) {
        if matches!(item, StatusLineInfo::SectionHeading { .. }) {
            found = idx;
            remaining -= 1;
            if remaining == 0 {
                return Some(found);
            }
        }
    }
    if found != cur { Some(found) } else { None }
}

pub fn prev_section_line(info: &[StatusLineInfo], cur: usize, count: usize) -> Option<usize> {
    let mut found = cur;
    let mut remaining = count.max(1);
    for idx in (0..cur).rev() {
        if matches!(info[idx], StatusLineInfo::SectionHeading { .. }) {
            found = idx;
            remaining -= 1;
            if remaining == 0 {
                return Some(found);
            }
        }
    }
    if found != cur { Some(found) } else { None }
}

pub fn section_first_item_line(
    info: &[StatusLineInfo],
    sections: &[StatusSection],
    nth: usize,
) -> Option<usize> {
    for &sec in sections {
        let mut seen = 0usize;
        for (idx, item) in info.iter().enumerate() {
            let matches_sec = match item {
                StatusLineInfo::File(e) => e.section == sec,
                StatusLineInfo::Commit(c) => c.section == sec,
                StatusLineInfo::Stash(_) => sec == StatusSection::Stashes,
                _ => false,
            };
            if matches_sec {
                seen += 1;
                if seen >= nth.max(1) {
                    return Some(idx);
                }
            }
        }
    }
    None
}

pub(crate) fn unquote_git_path(s: &str) -> String {
    let trimmed = s.trim();
    if trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2 {
        trimmed[1..trimmed.len() - 1]
            .replace("\\\"", "\"")
            .replace("\\\\", "\\")
    } else {
        trimmed.to_string()
    }
}

fn query_log_commits(
    repo_root: &Path,
    rev_args: &[&str],
    section: StatusSection,
    limit: usize,
) -> Vec<CommitEntry> {
    let lim = limit.to_string();
    let mut args = vec!["log", "-n", &lim, "--pretty=format:%h\t%s"];
    args.extend_from_slice(rev_args);
    args.push("--");
    run_git(repo_root, &args)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let (hash, subj) = line.split_once('\t')?;
            Some(CommitEntry {
                hash: hash.to_string(),
                subject: subj.to_string(),
                instruction: None,
                section,
            })
        })
        .collect()
}

fn expand_rebase_abbrev(cmd: &str) -> String {
    match cmd {
        "p" => "pick",
        "r" => "reword",
        "e" => "edit",
        "s" => "squash",
        "f" => "fixup",
        "x" => "exec",
        "d" => "drop",
        "l" => "label",
        "t" => "reset",
        "m" => "merge",
        "b" => "break",
        other => other,
    }
    .to_string()
}

fn load_rebase_state(git_dir: Option<&Path>) -> (Option<String>, Vec<CommitEntry>) {
    let Some(gdir) = git_dir else {
        return (None, Vec::new());
    };
    let rebase_dir = if gdir.join("rebase-merge").is_dir() {
        gdir.join("rebase-merge")
    } else if gdir.join("rebase-apply").is_dir() {
        gdir.join("rebase-apply")
    } else {
        return (None, Vec::new());
    };

    let head_name = std::fs::read_to_string(rebase_dir.join("head-name"))
        .ok()
        .and_then(|s| s.lines().next().map(str::to_string))
        .map(|s| s.strip_prefix("refs/heads/").unwrap_or(&s).to_string());

    let todo_text = std::fs::read_to_string(rebase_dir.join("git-rebase-todo")).unwrap_or_default();
    let done_text = std::fs::read_to_string(rebase_dir.join("done")).unwrap_or_default();

    let mut combined: Vec<(String, String, String)> = Vec::new();
    let done_lines: Vec<&str> = done_text
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .collect();
    for (i, line) in done_lines.iter().enumerate() {
        if let Some((_cmd, hash, subj)) = parse_todo_line(line) {
            let status = if i + 1 == done_lines.len() {
                "stop".to_string()
            } else {
                "done".to_string()
            };
            combined.push((status, hash, subj));
        }
    }
    for line in todo_text.lines() {
        if let Some((cmd, hash, subj)) = parse_todo_line(line) {
            combined.push((expand_rebase_abbrev(&cmd), hash, subj));
        }
    }
    combined.reverse();

    let entries = combined
        .into_iter()
        .map(|(instr, hash, subject)| CommitEntry {
            hash,
            subject,
            instruction: Some(instr),
            section: StatusSection::Rebasing,
        })
        .collect();

    (head_name, entries)
}

fn load_sequencing_state(
    repo_root: &Path,
    git_dir: Option<&Path>,
) -> (Option<String>, Vec<CommitEntry>) {
    let Some(gdir) = git_dir else {
        return (None, Vec::new());
    };
    let mut entries = Vec::new();
    if let Ok(todo) = std::fs::read_to_string(gdir.join("sequencer/todo")) {
        for line in todo.lines().rev() {
            if let Some((cmd, hash, subject)) = parse_todo_line(line) {
                entries.push(CommitEntry {
                    hash,
                    subject,
                    instruction: Some(expand_rebase_abbrev(&cmd)),
                    section: StatusSection::Sequencing,
                });
            }
        }
    } else if let Ok(msg) = std::fs::read_to_string(gdir.join("MERGE_MSG")) {
        let first_line = msg.lines().next().unwrap_or("").to_string();
        if gdir.join("CHERRY_PICK_HEAD").is_file() {
            if let Ok(h) = run_git(repo_root, &["rev-parse", "--short", "CHERRY_PICK_HEAD"]) {
                entries.push(CommitEntry {
                    hash: h.trim().to_string(),
                    subject: first_line,
                    instruction: Some("pick".into()),
                    section: StatusSection::Sequencing,
                });
            }
        } else if gdir.join("REVERT_HEAD").is_file()
            && let Ok(h) = run_git(repo_root, &["rev-parse", "--short", "REVERT_HEAD"])
        {
            entries.push(CommitEntry {
                hash: h.trim().to_string(),
                subject: first_line,
                instruction: Some("revert".into()),
                section: StatusSection::Sequencing,
            });
        }
    }
    let label = if entries.first().and_then(|e| e.instruction.as_deref()) == Some("revert") {
        Some("Reverting".to_string())
    } else if !entries.is_empty() {
        Some("Cherry Picking".to_string())
    } else {
        None
    };
    (label, entries)
}

fn parse_todo_line(line: &str) -> Option<(String, String, String)> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let mut parts = trimmed.splitn(3, char::is_whitespace);
    let cmd = parts.next()?.to_string();
    if matches!(cmd.as_str(), "exec" | "x" | "merge" | "m" | "label" | "l") {
        return None;
    }
    let rest = parts.next()?.trim_start();
    let hash = rest.to_string();
    if hash.len() < 4 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let subject = parts.next().unwrap_or("").trim_start().to_string();
    Some((cmd, hash, subject))
}
