use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, anyhow};

use crate::run_git;

/// Runs git with extra environment variables (e.g. `GIT_SEQUENCE_EDITOR=true`).
pub fn run_git_with_env(repo_root: &Path, args: &[&str], envs: &[(&str, &str)]) -> Result<String> {
    let mut cmd = Command::new("git");
    cmd.current_dir(repo_root).args(args);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let out = cmd
        .output()
        .with_context(|| format!("running git {:?}", args))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        let detail = if err.trim().is_empty() {
            stdout.trim()
        } else {
            err.trim()
        };
        tracing::warn!(
            target: "vee_git::ops",
            repo = %repo_root.display(),
            args = ?args,
            detail = %detail,
            "git command failed"
        );
        return Err(anyhow!("git {:?} failed: {}", args, detail));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    if stdout.trim().is_empty() && !stderr.trim().is_empty() {
        Ok(stderr.into_owned())
    } else {
        Ok(stdout.into_owned())
    }
}

/// Applies a unified diff patch via `git apply`.
pub fn apply_patch(repo_root: &Path, patch: &str, cached: bool, reverse: bool) -> Result<()> {
    let mut args = vec!["apply", "--unidiff-zero"];
    if cached {
        args.push("--cached");
    }
    if reverse {
        args.push("--reverse");
    }
    args.push("-");

    let mut child = Command::new("git")
        .current_dir(repo_root)
        .args(&args)
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("spawning git {:?}", args))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(patch.as_bytes())?;
    }
    let out = child.wait_with_output()?;
    if !out.status.success() {
        let detail = String::from_utf8_lossy(&out.stderr).trim().to_string();
        tracing::warn!(
            target: "vee_git::ops",
            repo = %repo_root.display(),
            args = ?args,
            detail = %detail,
            "git apply patch failed"
        );
        return Err(anyhow!("git {:?} failed: {}", args, detail));
    }
    Ok(())
}

/// Resolves the `.git` directory (handles worktrees and submodules where `.git` is a file).
pub fn git_dir(repo_root: &Path) -> Option<PathBuf> {
    let out = run_git(repo_root, &["rev-parse", "--git-dir"]).ok()?;
    let trimmed = out.trim();
    if trimmed.is_empty() {
        return None;
    }
    let p = PathBuf::from(trimmed);
    if p.is_absolute() {
        Some(p)
    } else {
        Some(repo_root.join(p))
    }
}

/// Options for creating a commit buffer (`cc`, `cvc`, `ca`, `cva`, `cw`, `cn`, `cW`, etc.).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommitOptions {
    pub amend: bool,
    pub verbose: bool,
    pub only: bool,
    pub reset_author: bool,
    pub no_edit: bool,
    pub fixup: Option<String>,
    pub squash: Option<String>,
    pub reword_target: Option<String>,
}

/// Builds the commit template shown in the interactive commit buffer (matching `git commit`).
pub fn build_commit_template(repo_root: &Path, opts: &CommitOptions) -> String {
    let mut out = String::new();

    if opts.amend {
        if let Ok(prev) = run_git(repo_root, &["log", "-1", "--pretty=format:%B"]) {
            out.push_str(prev.trim_end());
            out.push('\n');
        }
    } else if let Some(target) = &opts.squash {
        if let Ok(subj) = run_git(repo_root, &["log", "-1", "--pretty=format:%s", target]) {
            out.push_str(&format!("squash! {}\n\n", subj.trim()));
        }
    } else if let Some(target) = &opts.reword_target {
        if let Ok(subj) = run_git(repo_root, &["log", "-1", "--pretty=format:%s", target]) {
            out.push_str(&format!("amend! {}\n\n", subj.trim()));
        }
    } else {
        out.push('\n');
    }

    out.push_str("# Please enter the commit message for your changes. Lines starting\n");
    out.push_str("# with '#' will be ignored, and an empty message aborts the commit.\n");
    out.push_str("# Save (:w) to commit.\n#\n");

    if let Ok(branch) = run_git(repo_root, &["rev-parse", "--abbrev-ref", "HEAD"]) {
        out.push_str(&format!("# On branch {}\n", branch.trim()));
    }

    if let Ok(status) = run_git(repo_root, &["status", "--short"]) {
        if !status.trim().is_empty() {
            out.push_str("#\n# Changes:\n");
            for line in status.lines() {
                out.push_str(&format!("#   {line}\n"));
            }
        }
    }

    if opts.verbose {
        let diff_args: &[&str] = if opts.amend {
            &["diff", "--cached", "HEAD~1"]
        } else {
            &["diff", "--cached"]
        };
        let diff = run_git(repo_root, diff_args)
            .or_else(|_| run_git(repo_root, &["diff", "--cached"]))
            .unwrap_or_default();
        if !diff.trim().is_empty() {
            out.push_str("# ------------------------ >8 ------------------------\n");
            out.push_str("# Do not modify or remove the line above.\n");
            out.push_str("# Everything below it will be ignored.\n");
            out.push_str(&diff);
        }
    }

    out
}

/// Cleans a commit buffer message (stripping `#` comments and everything after the scissor line).
pub fn clean_commit_message(raw: &str) -> String {
    let mut lines = Vec::new();
    for line in raw.lines() {
        if line.starts_with("# ------------------------ >8 ------------------------") {
            break;
        }
        if line.trim_start().starts_with('#') {
            continue;
        }
        lines.push(line);
    }
    lines.join("\n").trim().to_string()
}

pub fn git_commit(repo_root: &Path, message: &str, amend: bool) -> Result<String> {
    git_commit_with_options(
        repo_root,
        message,
        &CommitOptions {
            amend,
            ..Default::default()
        },
    )
}

pub fn git_commit_with_options(
    repo_root: &Path,
    message: &str,
    opts: &CommitOptions,
) -> Result<String> {
    let mut args: Vec<String> = vec!["commit".into()];
    if opts.amend {
        args.push("--amend".into());
    }
    if opts.only {
        args.push("--only".into());
    }
    if opts.reset_author {
        args.push("--reset-author".into());
    }
    if let Some(fixup) = &opts.fixup {
        args.push(format!("--fixup={fixup}"));
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        return run_git(repo_root, &refs);
    }
    if opts.no_edit {
        args.push("--no-edit".into());
        if let Some(sq) = &opts.squash {
            args.push(format!("--squash={sq}"));
        }
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        return run_git(repo_root, &refs);
    }

    let cleaned = clean_commit_message(message);
    if cleaned.is_empty() {
        return Err(anyhow!("Aborting commit due to empty commit message."));
    }
    args.push("-m".into());
    args.push(cleaned);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_git(repo_root, &refs)
}

/// `ce` — Amend HEAD without editing commit message.
pub fn git_commit_amend_no_edit(repo_root: &Path, reset_author: bool) -> Result<String> {
    if reset_author {
        run_git(
            repo_root,
            &["commit", "--amend", "--no-edit", "--reset-author"],
        )
    } else {
        run_git(repo_root, &["commit", "--amend", "--no-edit"])
    }
}

/// `cf` — Create a `fixup!` commit for `target`.
pub fn git_commit_fixup(repo_root: &Path, target: &str) -> Result<String> {
    run_git(repo_root, &["commit", &format!("--fixup={target}")])
}

/// `cs` — Create a `squash!` commit for `target` without editing message.
pub fn git_commit_squash_no_edit(repo_root: &Path, target: &str) -> Result<String> {
    run_git(
        repo_root,
        &["commit", "--no-edit", &format!("--squash={target}")],
    )
}

/// `U` — Unstage everything (`git reset -q`).
pub fn git_unstage_all(repo_root: &Path) -> Result<String> {
    run_git(repo_root, &["reset", "-q"])
}

/// `crc` / `crn` — Revert commit.
pub fn git_revert(repo_root: &Path, commit: &str, no_commit: bool) -> Result<String> {
    if no_commit {
        run_git(repo_root, &["revert", "--no-commit", commit])
    } else {
        run_git(repo_root, &["revert", "--no-edit", commit])
    }
}

/// `coo` — Checkout a commit or branch.
pub fn git_checkout(repo_root: &Path, target: &str) -> Result<String> {
    run_git(repo_root, &["checkout", target])
}

/// Options for `git push` from Fugitive (`pp`, `pu`, `pf`, `pF`, `pt`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PushOptions {
    pub force_with_lease: bool,
    pub force: bool,
    pub set_upstream: bool,
    pub tags: bool,
    pub remote: Option<String>,
    pub refspec: Option<String>,
}

/// Pushes commits to a remote (`pp`, `pu`, `pf`, `pF`, `pt`).
pub fn git_push(repo_root: &Path, opts: &PushOptions) -> Result<String> {
    let mut args: Vec<String> = vec!["push".into()];
    if opts.force_with_lease {
        args.push("--force-with-lease".into());
    } else if opts.force {
        args.push("--force".into());
    }
    if opts.tags {
        args.push("--tags".into());
    }
    if opts.set_upstream {
        args.push("--set-upstream".into());
        let remote = opts.remote.clone().unwrap_or_else(|| {
            let remotes = run_git(repo_root, &["remote"]).unwrap_or_default();
            let list: Vec<&str> = remotes
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect();
            if list.contains(&"origin") {
                "origin".into()
            } else {
                list.first().copied().unwrap_or("origin").into()
            }
        });
        let refspec = opts
            .refspec
            .clone()
            .or_else(|| crate::current_branch(repo_root))
            .unwrap_or_else(|| "HEAD".into());
        args.push(remote);
        args.push(refspec);
    } else {
        if let Some(remote) = &opts.remote {
            args.push(remote.clone());
        }
        if let Some(refspec) = &opts.refspec {
            args.push(refspec.clone());
        }
    }
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_git_with_env(repo_root, &arg_refs, &[("GIT_TERMINAL_PROMPT", "0")])
}

/// Stash operations (`czz`, `czw`, `czs`, `cza`, `czA`, `czp`, `czP`, `czv`).
pub fn git_stash_push(
    repo_root: &Path,
    keep_index: bool,
    staged: bool,
    include_untracked: bool,
    all: bool,
) -> Result<String> {
    let mut args = vec!["stash", "push"];
    if staged {
        args.push("--staged");
    } else {
        if keep_index {
            args.push("--keep-index");
        }
        if all {
            args.push("--all");
        } else if include_untracked {
            args.push("--include-untracked");
        }
    }
    run_git(repo_root, &args)
}

pub fn git_stash_apply(repo_root: &Path, index: usize, preserve_index: bool) -> Result<String> {
    let stash_ref = format!("stash@{{{index}}}");
    if preserve_index {
        run_git(repo_root, &["stash", "apply", "--index", &stash_ref])
    } else {
        run_git(repo_root, &["stash", "apply", &stash_ref])
    }
}

pub fn git_stash_pop(repo_root: &Path, index: usize, preserve_index: bool) -> Result<String> {
    let stash_ref = format!("stash@{{{index}}}");
    if preserve_index {
        run_git(repo_root, &["stash", "pop", "--index", &stash_ref])
    } else {
        run_git(repo_root, &["stash", "pop", &stash_ref])
    }
}

pub fn git_stash_show(repo_root: &Path, index: usize) -> Result<String> {
    let stash_ref = format!("stash@{{{index}}}");
    run_git(repo_root, &["stash", "show", "-p", &stash_ref])
}

/// Rebase operations (`rr`, `rs`, `ra`, `rf`, `cF`, `cS`, `rd`).
pub fn git_rebase_continue(repo_root: &Path) -> Result<String> {
    run_git_with_env(
        repo_root,
        &["rebase", "--continue"],
        &[("GIT_EDITOR", "true")],
    )
}

pub fn git_rebase_skip(repo_root: &Path) -> Result<String> {
    run_git(repo_root, &["rebase", "--skip"])
}

pub fn git_rebase_abort(repo_root: &Path) -> Result<String> {
    run_git(repo_root, &["rebase", "--abort"])
}

/// Computes the rebase upstream argument for a commit (`<commit>^` or `--root` if root commit).
pub fn rebase_upstream_for_commit(repo_root: &Path, commit: &str) -> String {
    let parent = format!("{commit}^");
    if run_git(repo_root, &["rev-parse", "--verify", &parent]).is_ok() {
        parent
    } else {
        "--root".to_string()
    }
}

/// `rf` / `cF` / `cS` — Non-interactive autosquash rebase using `GIT_SEQUENCE_EDITOR=true`.
pub fn git_rebase_autosquash(repo_root: &Path, upstream: &str) -> Result<String> {
    run_git_with_env(
        repo_root,
        &["rebase", "--interactive", "--autosquash", upstream],
        &[("GIT_SEQUENCE_EDITOR", "true"), ("GIT_EDITOR", "true")],
    )
}

/// `rd` — Drop a specific commit via non-interactive rebase sequence editor.
pub fn git_rebase_drop_commit(repo_root: &Path, commit: &str) -> Result<String> {
    let short = run_git(repo_root, &["rev-parse", "--short", commit])?
        .trim()
        .to_string();
    let upstream = rebase_upstream_for_commit(repo_root, commit);
    let sed_cmd = format!("sed -i 's/^pick {short}/drop {short}/'");
    run_git_with_env(
        repo_root,
        &["rebase", "--interactive", &upstream],
        &[("GIT_SEQUENCE_EDITOR", &sed_cmd), ("GIT_EDITOR", "true")],
    )
}

/// `gI` / `gi` — Path to `.git/info/exclude` (default) or `.gitignore` (when `use_gitignore` is true).
pub fn git_exclude_path(repo_root: &Path, use_gitignore: bool) -> PathBuf {
    if use_gitignore {
        repo_root.join(".gitignore")
    } else {
        git_dir(repo_root)
            .unwrap_or_else(|| repo_root.join(".git"))
            .join("info/exclude")
    }
}

/// Appends `rel_path` to `.git/info/exclude` or `.gitignore` if not already present.
pub fn append_to_exclude(repo_root: &Path, rel_path: &str, use_gitignore: bool) -> Result<PathBuf> {
    let target = git_exclude_path(repo_root, use_gitignore);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut existing = std::fs::read_to_string(&target).unwrap_or_default();
    if !existing.lines().any(|l| l.trim() == rel_path) {
        if !existing.is_empty() && !existing.ends_with('\n') {
            existing.push('\n');
        }
        existing.push_str(rel_path);
        existing.push('\n');
        std::fs::write(&target, existing)?;
    }
    Ok(target)
}

/// `:Gwrite` — stage a file.
pub fn git_write(repo_root: &Path, file_path: &Path) -> Result<String> {
    let rel = crate::repo_rel_path(repo_root, file_path)
        .ok_or_else(|| anyhow!("path is outside git repository: {}", file_path.display()))?;
    run_git(repo_root, &["add", "--", &rel])
}

/// `:Gread` — read file from index (`:0:<rel>`) or a given fugitive object.
pub fn git_read(repo_root: &Path, file_path: &Path) -> Result<String> {
    let rel = crate::repo_rel_path(repo_root, file_path)
        .ok_or_else(|| anyhow!("path is outside git repository: {}", file_path.display()))?;
    run_git(repo_root, &["show", &format!(":0:{rel}")])
}

/// `:GMove` / `:GRename` — `git mv` with optional `-f`.
pub fn git_move(repo_root: &Path, from: &Path, to: &Path) -> Result<String> {
    git_move_force(repo_root, from, to, false)
}

pub fn git_move_force(repo_root: &Path, from: &Path, to: &Path, force: bool) -> Result<String> {
    let f =
        crate::repo_rel_path(repo_root, from).unwrap_or_else(|| crate::path_to_git_slashes(from));
    let t = crate::repo_rel_path(repo_root, to).unwrap_or_else(|| crate::path_to_git_slashes(to));
    if force {
        run_git(repo_root, &["mv", "-f", &f, &t])
    } else {
        run_git(repo_root, &["mv", &f, &t])
    }
}

/// `:GDelete` / `:GRemove` / `:GUnlink` — `git rm` with optional `-f` / `--cached`.
pub fn git_delete(repo_root: &Path, file_path: &Path) -> Result<String> {
    git_delete_opts(repo_root, file_path, true, false)
}

pub fn git_delete_opts(
    repo_root: &Path,
    file_path: &Path,
    force: bool,
    cached: bool,
) -> Result<String> {
    let rel_s = crate::repo_rel_path(repo_root, file_path)
        .ok_or_else(|| anyhow!("path is outside git repository: {}", file_path.display()))?;
    let mut args = vec!["rm"];
    if force {
        args.push("-f");
    }
    if cached {
        args.push("--cached");
    }
    args.push("--");
    args.push(&rel_s);
    run_git(repo_root, &args)
}

/// `:Git blame` / `:Gblame` — supports optional revision and extra flags.
pub fn git_blame(repo_root: &Path, file_path: &Path) -> Result<String> {
    git_blame_at(repo_root, file_path, None, &[])
}

pub fn git_blame_at(
    repo_root: &Path,
    file_path: &Path,
    rev: Option<&str>,
    extra_flags: &[&str],
) -> Result<String> {
    let rel_s = crate::repo_rel_path(repo_root, file_path)
        .unwrap_or_else(|| crate::path_to_git_slashes(file_path));
    let mut args: Vec<&str> = vec!["blame"];
    args.extend_from_slice(extra_flags);
    if let Some(r) = rev {
        if !r.is_empty() {
            args.push(r);
        }
    }
    args.push("--");
    args.push(&rel_s);
    run_git(repo_root, &args)
}

/// Extracts the commit hash from a `git blame` output line.
pub fn extract_blame_hash(line: &str) -> Option<String> {
    let trimmed = line.trim_start().trim_start_matches('^');
    let tok = trimmed.split_whitespace().next()?;
    if tok.len() >= 6 && tok.bytes().all(|b| b.is_ascii_hexdigit()) {
        if tok.bytes().all(|b| b == b'0') {
            return None;
        }
        Some(tok.to_string())
    } else {
        None
    }
}

/// `:Gclog` / `:Git log` — supports custom args or default `--stat -n 50`.
pub fn git_log(repo_root: &Path) -> Result<String> {
    run_git(repo_root, &["log", "--stat", "-n", "50"])
}

pub fn git_log_args(repo_root: &Path, args: &[&str]) -> Result<String> {
    if args.is_empty() {
        return git_log(repo_root);
    }
    let mut full = vec!["log"];
    full.extend_from_slice(args);
    run_git(repo_root, &full)
}

/// `:Gdiffsplit` / `:Git diff` — supports file, staged, or arbitrary rev comparison.
pub fn git_diff(repo_root: &Path, file_path: Option<&Path>) -> Result<String> {
    match file_path.and_then(|p| crate::repo_rel_path(repo_root, p)) {
        Some(rel) => run_git(repo_root, &["diff", "--", &rel]),
        None => run_git(repo_root, &["diff"]),
    }
}

pub fn git_diff_staged(repo_root: &Path, file_path: Option<&Path>) -> Result<String> {
    match file_path.and_then(|p| crate::repo_rel_path(repo_root, p)) {
        Some(rel) => run_git(repo_root, &["diff", "--cached", "--", &rel]),
        None => run_git(repo_root, &["diff", "--cached"]),
    }
}

pub fn git_diff_against(repo_root: &Path, rev: &str, file_path: Option<&Path>) -> Result<String> {
    match file_path.and_then(|p| crate::repo_rel_path(repo_root, p)) {
        Some(rel) => run_git(repo_root, &["diff", rev, "--", &rel]),
        None => run_git(repo_root, &["diff", rev]),
    }
}

/// `:Ggrep` — `git grep -n <args>`.
pub fn git_grep(repo_root: &Path, args: &[&str]) -> Result<String> {
    let mut full = vec!["grep", "-n"];
    full.extend_from_slice(args);
    run_git(repo_root, &full)
}

/// `:Git show <rev>`
pub fn git_show(repo_root: &Path, spec: &str) -> Result<String> {
    run_git(repo_root, &["show", spec])
}

/// Resolves a Fugitive object specification (`:Gedit [object]`, `:Gread [object]`, etc.).
/// Supports `@`, `HEAD`, `:%`, `:0:%`, `:1:%`, `:2:%`, `:3:%`, `HEAD~1:%`, `<rev>:<path>`,
/// `<commit>`, `:` (status), etc.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedFugitiveObject {
    Status,
    WorktreeFile(PathBuf),
    GitObject {
        spec: String,
        title: String,
        content: String,
        is_diff_or_commit: bool,
    },
}

pub fn resolve_fugitive_object(
    repo_root: &Path,
    spec: &str,
    current_file: Option<&Path>,
) -> Result<ResolvedFugitiveObject> {
    let spec = spec.trim();
    if spec == ":" {
        return Ok(ResolvedFugitiveObject::Status);
    }

    let rel_current = current_file.and_then(|p| crate::repo_rel_path(repo_root, p));

    // Default when omitted: index version of current file (`:0:%`)
    let expanded = if spec.is_empty() {
        match &rel_current {
            Some(rel) => format!(":0:{rel}"),
            None => return Ok(ResolvedFugitiveObject::Status),
        }
    } else if spec.contains('%') {
        match &rel_current {
            Some(rel) => spec.replace('%', rel),
            None => return Err(anyhow!("No current file in repository for '%' expansion")),
        }
    } else {
        spec.to_string()
    };

    // Normalize `:path` -> `:0:path`
    let git_spec = if expanded.starts_with(':')
        && !expanded.starts_with(":0:")
        && !expanded.starts_with(":1:")
        && !expanded.starts_with(":2:")
        && !expanded.starts_with(":3:")
    {
        format!(":0:{}", &expanded[1..])
    } else {
        expanded.clone()
    };

    // If it doesn't contain `:` and is an existing worktree file, open worktree file
    if !git_spec.contains(':') {
        let candidate = repo_root.join(&git_spec);
        if candidate.is_file() {
            return Ok(ResolvedFugitiveObject::WorktreeFile(candidate));
        }
    }

    // Determine object type via `git cat-file -t` (fallback to `git show`)
    let obj_type = run_git(repo_root, &["cat-file", "-t", &git_spec])
        .map(|s| s.trim().to_string())
        .unwrap_or_default();

    let is_diff_or_commit = matches!(obj_type.as_str(), "commit" | "tag");
    let content = run_git(repo_root, &["show", &git_spec])?;

    Ok(ResolvedFugitiveObject::GitObject {
        spec: git_spec.clone(),
        title: git_spec,
        content,
        is_diff_or_commit,
    })
}

/// `:GBrowse` — Builds an upstream browser URL for GitHub / GitLab / Bitbucket / Codeberg.
pub fn build_browse_url(
    repo_root: &Path,
    file_path: Option<&Path>,
    line_1based: Option<usize>,
    remote_override: Option<&str>,
) -> Result<String> {
    let remote = remote_override.unwrap_or("origin");
    let raw_url = run_git(repo_root, &["remote", "get-url", remote])?
        .trim()
        .to_string();

    let base_url = normalize_remote_to_https(&raw_url)
        .ok_or_else(|| anyhow!("Unsupported remote URL format: {raw_url}"))?;

    let rev = run_git(repo_root, &["rev-parse", "--abbrev-ref", "HEAD"])
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s != "HEAD")
        .or_else(|| {
            run_git(repo_root, &["rev-parse", "HEAD"])
                .ok()
                .map(|s| s.trim().to_string())
        })
        .unwrap_or_else(|| "main".to_string());

    if let Some(rel_s) = file_path.and_then(|p| crate::repo_rel_path(repo_root, p)) {
        let is_gitlab = base_url.contains("gitlab.");
        let blob_seg = if is_gitlab { "-/blob" } else { "blob" };
        let mut url = format!("{base_url}/{blob_seg}/{rev}/{rel_s}");
        if let Some(l) = line_1based {
            url.push_str(&format!("#L{l}"));
        }
        Ok(url)
    } else {
        Ok(base_url)
    }
}

fn normalize_remote_to_https(raw: &str) -> Option<String> {
    let s = raw.trim().trim_end_matches(".git");
    if s.starts_with("https://") || s.starts_with("http://") {
        return Some(s.to_string());
    }
    // git@github.com:user/repo
    if let Some(rest) = s.strip_prefix("git@") {
        let (host, path) = rest.split_once(':')?;
        return Some(format!("https://{host}/{path}"));
    }
    // ssh://git@github.com/user/repo
    if let Some(rest) = s.strip_prefix("ssh://") {
        let after_user = rest.split_once('@').map(|(_, r)| r).unwrap_or(rest);
        return Some(format!("https://{after_user}"));
    }
    None
}

/// Standard git subcommands with short descriptions for `:Git` command-line auto-suggestions.
pub const STANDARD_GIT_SUBCOMMANDS: &[(&str, &str)] = &[
    ("add", "Add file contents to the index"),
    ("am", "Apply a series of patches from a mailbox"),
    ("apply", "Apply a patch to files and/or to the index"),
    (
        "bisect",
        "Use binary search to find the commit that introduced a bug",
    ),
    (
        "blame",
        "Show what revision and author last modified each line",
    ),
    ("branch", "List, create, or delete branches"),
    ("browse", "Open current file/commit in upstream browser"),
    ("cd", "Change working directory to git root"),
    ("checkout", "Switch branches or restore working tree files"),
    (
        "cherry-pick",
        "Apply the changes introduced by existing commits",
    ),
    ("clean", "Remove untracked files from the working tree"),
    ("clone", "Clone a repository into a new directory"),
    ("commit", "Record changes to the repository"),
    ("config", "Get and set repository or global options"),
    ("delete", "Remove current file from git and working tree"),
    (
        "describe",
        "Give an object a human readable name based on a ref",
    ),
    (
        "diff",
        "Show changes between commits, commit and working tree",
    ),
    ("difftool", "Show changes using common diff tools"),
    ("edit", "Open a git object or file"),
    ("fetch", "Download objects and refs from another repository"),
    ("grep", "Print lines matching a pattern"),
    ("init", "Create an empty Git repository"),
    ("log", "Show commit logs"),
    ("merge", "Join two or more development histories together"),
    ("mergetool", "Run merge conflict resolution tools"),
    ("move", "Move current file in git"),
    ("mv", "Move or rename a file, a directory, or a symlink"),
    ("notes", "Add or inspect object notes"),
    (
        "pull",
        "Fetch from and integrate with another repository or branch",
    ),
    ("push", "Update remote refs along with associated objects"),
    ("read", "Restore current buffer from git index or object"),
    ("rebase", "Reapply commits on top of another base tip"),
    ("reflog", "Manage reflog information"),
    ("remote", "Manage set of tracked repositories"),
    ("rename", "Rename current file in git"),
    ("reset", "Reset current HEAD to the specified state"),
    ("restore", "Restore working tree files"),
    ("revert", "Revert some existing commits"),
    (
        "rm",
        "Remove files from the working tree and from the index",
    ),
    ("shortlog", "Summarize git log output"),
    ("show", "Show various types of objects"),
    (
        "stash",
        "Stash the changes in a dirty working directory away",
    ),
    ("status", "Show the working tree status"),
    ("submodule", "Initialize, update or inspect submodules"),
    ("switch", "Switch branches"),
    ("tag", "Create, list, delete or verify a tag object"),
    ("worktree", "Manage multiple working trees"),
    ("write", "Write and stage current file"),
];

/// Lists configured git aliases (`alias.<name>`) visible from `repo_root` (global + local).
pub fn list_git_aliases(repo_root: &Path) -> Vec<(String, String)> {
    let Ok(out) = run_git(repo_root, &["config", "--get-regexp", "^alias\\."]) else {
        return Vec::new();
    };
    let mut map = std::collections::BTreeMap::<String, String>::new();
    for line in out.lines() {
        let Some(rest) = line.strip_prefix("alias.") else {
            continue;
        };
        let (name, expansion) = match rest.split_once(char::is_whitespace) {
            Some((n, e)) => (n.trim(), e.trim()),
            None => (rest.trim(), ""),
        };
        if !name.is_empty() {
            // Later entries (repo-local) override earlier entries (global)
            map.insert(name.to_string(), expansion.to_string());
        }
    }
    map.into_iter().collect()
}

/// Lists short ref names (HEAD, local branches, remote branches, tags) for `:Git` completion.
pub fn list_git_refs(repo_root: &Path) -> Vec<String> {
    let mut refs = vec!["HEAD".to_string()];
    if let Ok(out) = run_git(
        repo_root,
        &[
            "for-each-ref",
            "--format=%(refname:short)",
            "refs/heads",
            "refs/remotes",
            "refs/tags",
        ],
    ) {
        for line in out.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() && !refs.iter().any(|r| r == trimmed) {
                refs.push(trimmed.to_string());
            }
        }
    }
    refs
}

/// Lists tracked and untracked (non-ignored) repository files for `:Git` completion.
pub fn list_git_files(repo_root: &Path, limit: usize) -> Vec<String> {
    let Ok(out) = run_git(
        repo_root,
        &["ls-files", "--cached", "--others", "--exclude-standard"],
    ) else {
        return Vec::new();
    };
    out.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(limit)
        .map(String::from)
        .collect()
}
