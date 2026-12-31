use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, anyhow};

use crate::run_git;

/// Runs git with extra environment variables (e.g. `GIT_SEQUENCE_EDITOR=true`).
pub fn run_git_with_env(repo_root: &Path, args: &[&str], envs: &[(&str, &str)]) -> Result<String> {
    let mut cmd = Command::new("git");
    cmd.current_dir(vee_core::path::to_os_path(repo_root))
        .args(args);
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
    let mut args = vec!["apply", "--unidiff-zero", "--recount"];
    if cached {
        args.push("--cached");
    }
    if reverse {
        args.push("--reverse");
    }
    args.push("-");

    let mut child = Command::new("git")
        .current_dir(vee_core::path::to_os_path(repo_root))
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

    if let Ok(status) = run_git(repo_root, &["status", "--short"])
        && !status.trim().is_empty()
    {
        out.push_str("#\n# Changes:\n");
        for line in status.lines() {
            out.push_str(&format!("#   {line}\n"));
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
        crate::repo_rel_path(repo_root, from).unwrap_or_else(|| vee_core::path::display_path(from));
    let t = crate::repo_rel_path(repo_root, to).unwrap_or_else(|| vee_core::path::display_path(to));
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
        .unwrap_or_else(|| vee_core::path::display_path(file_path));
    let mut args: Vec<&str> = vec!["blame"];
    args.extend_from_slice(extra_flags);
    if let Some(r) = rev
        && !r.is_empty()
    {
        args.push(r);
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

// ============================================================================
// Unified diff range & partial-hunk patch slicing (vim-fugitive semantics)
// ============================================================================

/// Parses `@@ -old_start[,old_count] +new_start[,new_count] @@[suffix]` into
/// `(old_start, new_start, suffix)`.
fn parse_hunk_header_starts(header: &str) -> Option<(usize, usize, &str)> {
    let rest = header.strip_prefix("@@ ")?;
    let end_idx = rest.find(" @@")?;
    let range_spec = &rest[..end_idx];
    let suffix = &rest[end_idx..]; // starts with " @@"

    let mut parts = range_spec.split_whitespace();
    let old_part = parts.next()?.strip_prefix('-')?;
    let new_part = parts.next()?.strip_prefix('+')?;

    let old_start = old_part
        .split_once(',')
        .map_or(old_part, |(s, _)| s)
        .parse::<usize>()
        .ok()?;
    let new_start = new_part
        .split_once(',')
        .map_or(new_part, |(s, _)| s)
        .parse::<usize>()
        .ok()?;

    Some((old_start, new_start, suffix))
}

/// Reconstructs a single unified diff hunk keeping only changes in `selected` (or all changes
/// when `selected` is `None`).
///
/// Mirrors `vim-fugitive`'s `s:StageApply`:
/// - `reverse = false` (staging unstaged -> index): unselected `-` lines become context `' '`;
///   unselected `+` lines are omitted.
/// - `reverse = true` (unstaging staged -> index or discarding unstaged -> worktree): unselected
///   `+` lines become context `' '`; unselected `-` lines are omitted.
///
/// Returns `Some((hunk_text, hunk_delta))` when at least one `+` or `-` line survives, or `None`
/// if the selection contains only unchanged context lines.
fn slice_hunk_lines(
    header: &str,
    body: &[&str],
    selected: Option<&std::collections::BTreeSet<usize>>,
    reverse: bool,
    cumulative_delta: isize,
) -> Option<(String, isize)> {
    let (orig_old_start, orig_new_start, suffix) = parse_hunk_header_starts(header)?;

    let mut out_lines: Vec<String> = Vec::with_capacity(body.len());
    let mut old_count: usize = 0;
    let mut new_count: usize = 0;
    let mut has_change = false;
    let mut prev_kept = true;

    for (idx, &line) in body.iter().enumerate() {
        let is_sel = selected.is_none_or(|set| set.contains(&idx));
        if line.starts_with('\\') {
            if prev_kept {
                out_lines.push(line.to_string());
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix('+') {
            if is_sel {
                out_lines.push(line.to_string());
                new_count += 1;
                has_change = true;
                prev_kept = true;
            } else if reverse {
                // Unselected addition in reverse mode stays as context
                out_lines.push(format!(" {rest}"));
                old_count += 1;
                new_count += 1;
                prev_kept = true;
            } else {
                // Unselected addition in forward mode is omitted
                prev_kept = false;
            }
        } else if let Some(rest) = line.strip_prefix('-') {
            if is_sel {
                out_lines.push(line.to_string());
                old_count += 1;
                has_change = true;
                prev_kept = true;
            } else if reverse {
                // Unselected deletion in reverse mode is omitted
                prev_kept = false;
            } else {
                // Unselected deletion in forward mode stays as context
                out_lines.push(format!(" {rest}"));
                old_count += 1;
                new_count += 1;
                prev_kept = true;
            }
        } else {
            // Context line (starting with ' ' or empty line treated as blank context)
            if line.is_empty() {
                out_lines.push(" ".to_string());
            } else {
                out_lines.push(line.to_string());
            }
            old_count += 1;
            new_count += 1;
            prev_kept = true;
        }
    }

    if !has_change {
        return None;
    }

    let (old_start, new_start, delta) = if reverse {
        let adj_old = if orig_new_start == 0 {
            orig_old_start
        } else {
            (orig_new_start as isize + cumulative_delta).max(0) as usize
        };
        let d = old_count as isize - new_count as isize;
        (adj_old, orig_new_start, d)
    } else {
        let adj_new = if orig_old_start == 0 {
            orig_new_start
        } else {
            (orig_old_start as isize + cumulative_delta).max(0) as usize
        };
        let d = new_count as isize - old_count as isize;
        (orig_old_start, adj_new, d)
    };

    let mut out = format!("@@ -{old_start},{old_count} +{new_start},{new_count}{suffix}\n");
    for l in &out_lines {
        out.push_str(l);
        out.push('\n');
    }
    Some((out, delta))
}

fn is_file_diff_header_line(line: &str) -> bool {
    line.starts_with("diff --git ")
        || line.starts_with("index ")
        || line.starts_with("--- ")
        || line.starts_with("+++ ")
        || line.starts_with("new file mode ")
        || line.starts_with("deleted file mode ")
        || line.starts_with("old mode ")
        || line.starts_with("new mode ")
        || line.starts_with("rename ")
        || line.starts_with("copy ")
        || line.starts_with("similarity ")
        || line.starts_with("dissimilarity ")
}

struct ParsedDiffHunk<'a> {
    header_line: usize,
    header: &'a str,
    body_start: usize,
    body: Vec<&'a str>,
}

struct ParsedDiffFile<'a> {
    header_start_line: Option<usize>,
    header_end_line: Option<usize>,
    headers: Vec<&'a str>,
    hunks: Vec<ParsedDiffHunk<'a>>,
}

fn parse_unified_diff_files<'a>(diff_text: &'a str) -> Vec<ParsedDiffFile<'a>> {
    let mut files: Vec<ParsedDiffFile<'a>> = Vec::new();
    let mut current_file: Option<ParsedDiffFile<'a>> = None;
    let mut current_hunk: Option<ParsedDiffHunk<'a>> = None;

    let flush_hunk = |file: &mut Option<ParsedDiffFile<'a>>,
                      hunk: &mut Option<ParsedDiffHunk<'a>>| {
        if let (Some(f), Some(h)) = (file.as_mut(), hunk.take()) {
            f.hunks.push(h);
        }
    };
    let flush_file = |files: &mut Vec<ParsedDiffFile<'a>>,
                      file: &mut Option<ParsedDiffFile<'a>>,
                      hunk: &mut Option<ParsedDiffHunk<'a>>| {
        flush_hunk(file, hunk);
        if let Some(f) = file.take() {
            files.push(f);
        }
    };

    for (line_idx, line) in diff_text.lines().enumerate() {
        if line.starts_with("diff --git ") || line.starts_with("diff --cc ") {
            flush_file(&mut files, &mut current_file, &mut current_hunk);
            current_file = Some(ParsedDiffFile {
                header_start_line: Some(line_idx),
                header_end_line: Some(line_idx),
                headers: vec![line],
                hunks: Vec::new(),
            });
        } else if line.starts_with("@@ ") || line.starts_with("@@@ ") {
            flush_hunk(&mut current_file, &mut current_hunk);
            if current_file.is_none() {
                current_file = Some(ParsedDiffFile {
                    header_start_line: None,
                    header_end_line: None,
                    headers: Vec::new(),
                    hunks: Vec::new(),
                });
            }
            current_hunk = Some(ParsedDiffHunk {
                header_line: line_idx,
                header: line,
                body_start: line_idx + 1,
                body: Vec::new(),
            });
        } else if let Some(hunk) = current_hunk.as_mut() {
            if line.starts_with('+')
                || line.starts_with('-')
                || line.starts_with(' ')
                || line.starts_with('\\')
                || line.is_empty()
            {
                hunk.body.push(line);
            } else {
                flush_hunk(&mut current_file, &mut current_hunk);
                if is_file_diff_header_line(line)
                    && let Some(f) = current_file.as_mut()
                {
                    f.header_start_line.get_or_insert(line_idx);
                    f.header_end_line = Some(line_idx);
                    f.headers.push(line);
                }
            }
        } else if is_file_diff_header_line(line) {
            if current_file.is_none() {
                current_file = Some(ParsedDiffFile {
                    header_start_line: Some(line_idx),
                    header_end_line: Some(line_idx),
                    headers: Vec::new(),
                    hunks: Vec::new(),
                });
            }
            if let Some(f) = current_file.as_mut() {
                f.header_start_line.get_or_insert(line_idx);
                f.header_end_line = Some(line_idx);
                f.headers.push(line);
            }
        }
    }
    flush_file(&mut files, &mut current_file, &mut current_hunk);
    files
}

/// Extracts a valid unified diff patch covering only the lines in `start_line..=end_line`
/// (0-based line indices into `diff_text`).
///
/// - If a hunk's body lines overlap `start_line..=end_line`, only those overlapping lines are
///   applied (partial-hunk staging/unstaging).
/// - If only the `@@ ... @@` hunk header line is selected (no body lines), the full hunk is
///   included.
/// - Returns `None` if no `+`/`-` changes are selected.
pub fn extract_diff_patch_for_range(
    diff_text: &str,
    start_line: usize,
    end_line: usize,
    reverse: bool,
) -> Option<String> {
    let (sel_start, sel_end) = if start_line <= end_line {
        (start_line, end_line)
    } else {
        (end_line, start_line)
    };

    let files = parse_unified_diff_files(diff_text);
    let mut out = String::new();

    for file in files {
        let mut file_hunks = String::new();
        let mut cumulative_delta: isize = 0;

        for hunk in file.hunks {
            let hunk_end = if hunk.body.is_empty() {
                hunk.header_line
            } else {
                hunk.body_start + hunk.body.len() - 1
            };
            if sel_end < hunk.header_line || sel_start > hunk_end {
                continue;
            }

            let selected_set = if !hunk.body.is_empty() && sel_end >= hunk.body_start {
                let mut set = std::collections::BTreeSet::new();
                let lo = sel_start.max(hunk.body_start);
                let hi = sel_end.min(hunk_end);
                for abs_line in lo..=hi {
                    set.insert(abs_line - hunk.body_start);
                }
                Some(set)
            } else {
                // Only the `@@` hunk header line was selected -> full hunk
                None
            };

            if let Some((sliced, delta)) = slice_hunk_lines(
                hunk.header,
                &hunk.body,
                selected_set.as_ref(),
                reverse,
                cumulative_delta,
            ) {
                file_hunks.push_str(&sliced);
                cumulative_delta += delta;
            }
        }

        if !file_hunks.is_empty() {
            for h in &file.headers {
                out.push_str(h);
                out.push('\n');
            }
            out.push_str(&file_hunks);
        }
    }

    if out.is_empty() { None } else { Some(out) }
}

/// Extracts a complete single-hunk patch for the hunk containing 0-based `line` in `diff_text`.
pub fn extract_diff_hunk_at_line(diff_text: &str, line: usize) -> Option<String> {
    let files = parse_unified_diff_files(diff_text);
    for file in files {
        for hunk in file.hunks {
            let hunk_end = if hunk.body.is_empty() {
                hunk.header_line
            } else {
                hunk.body_start + hunk.body.len() - 1
            };
            if line >= hunk.header_line && line <= hunk_end {
                let (sliced, _) = slice_hunk_lines(hunk.header, &hunk.body, None, false, 0)?;
                let mut out = String::new();
                for h in &file.headers {
                    out.push_str(h);
                    out.push('\n');
                }
                out.push_str(&sliced);
                return Some(out);
            }
        }
    }
    None
}

/// Slices a single-hunk unified diff patch to keep only `selected_body_lines` (0-based indices
/// into the hunk body lines after `@@ ... @@`).
pub fn slice_hunk_patch(
    hunk_patch: &str,
    selected_body_lines: &std::collections::BTreeSet<usize>,
    reverse: bool,
) -> Option<String> {
    combine_file_hunk_patches(&[(hunk_patch, Some(selected_body_lines.clone()))], reverse)
}

/// Combines one or more single-hunk patches belonging to the same file (each with an optional
/// subset of selected 0-based body line indices, or `None` for the entire hunk) into a single
/// atomic unified diff patch with adjusted hunk offsets.
pub fn combine_file_hunk_patches(
    hunks: &[(&str, Option<std::collections::BTreeSet<usize>>)],
    reverse: bool,
) -> Option<String> {
    let mut file_headers: Vec<&str> = Vec::new();
    let mut hunks_out = String::new();
    let mut cumulative_delta: isize = 0;

    for (raw_patch, selected) in hunks {
        let parsed = parse_unified_diff_files(raw_patch);
        let Some(file) = parsed.into_iter().next() else {
            continue;
        };
        if file_headers.is_empty() {
            file_headers = file.headers;
        }
        for hunk in file.hunks {
            if let Some((sliced, delta)) = slice_hunk_lines(
                hunk.header,
                &hunk.body,
                selected.as_ref(),
                reverse,
                cumulative_delta,
            ) {
                hunks_out.push_str(&sliced);
                cumulative_delta += delta;
            }
        }
    }

    if hunks_out.is_empty() {
        return None;
    }

    let mut out = String::new();
    for h in &file_headers {
        out.push_str(h);
        out.push('\n');
    }
    out.push_str(&hunks_out);
    Some(out)
}

/// Target file path (repo-relative) and 0-based line index resolved from a diff cursor position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffJumpTarget {
    pub path: String,
    pub line: usize,
}

/// Parses a standard (`@@ -a,b +c,d @@`) or combined (`@@@ -a,b -c,d +e,f @@@`) hunk header,
/// returning `(new_start_1based, prefix_width)`.
fn parse_hunk_new_start(header: &str) -> Option<(usize, usize)> {
    if let Some((_, new_start, _)) = parse_hunk_header_starts(header) {
        return Some((new_start, 1));
    }
    let at_count = header.bytes().take_while(|&b| b == b'@').count();
    if at_count < 3 {
        return None;
    }
    let prefix = &header[..at_count];
    let rest = header[at_count..].strip_prefix(' ')?;
    let close_pat = format!(" {prefix}");
    let end_idx = rest.find(&close_pat)?;
    let range_spec = &rest[..end_idx];
    let new_part = range_spec
        .split_whitespace()
        .rev()
        .find_map(|tok| tok.strip_prefix('+'))?;
    let new_start = new_part
        .split_once(',')
        .map_or(new_part, |(s, _)| s)
        .parse::<usize>()
        .ok()?;
    Some((new_start, at_count - 1))
}

/// Computes the 0-based destination line in the new/working-tree file for a hunk header and
/// every line in its `body`.
///
/// - Context (` `) and added (`+`) lines map to their exact line in the new file.
/// - Deleted (`-`) lines map to the corresponding line position in the new file where the
///   deletion occurred.
pub fn compute_hunk_target_lines(header: &str, body: &[&str]) -> Option<(usize, Vec<usize>)> {
    let (new_start, prefix_width) = parse_hunk_new_start(header)?;
    let header_target = new_start.max(1).saturating_sub(1);
    let mut cur_new_line = new_start.max(1);
    let mut targets = Vec::with_capacity(body.len());

    for &line in body {
        if line.starts_with('\\') {
            targets.push(cur_new_line.saturating_sub(1));
            continue;
        }
        let is_deleted = if prefix_width == 1 {
            line.starts_with('-')
        } else {
            line.as_bytes()
                .iter()
                .take(prefix_width)
                .any(|&b| b == b'-')
        };
        targets.push(cur_new_line.saturating_sub(1));
        if !is_deleted {
            cur_new_line += 1;
        }
    }

    Some((header_target, targets))
}

fn has_git_diff_prefix(s: &str, allowed: &[u8]) -> bool {
    let b = s.as_bytes();
    b.len() >= 2 && allowed.contains(&b[0]) && b[1] == b'/'
}

fn strip_diff_header_path(
    raw: &str,
    allowed_prefixes: &[u8],
    strip_prefix: bool,
) -> Option<String> {
    let trimmed = raw.split('\t').next().unwrap_or(raw).trim();
    if trimmed.is_empty() || trimmed == "/dev/null" {
        return None;
    }
    let unquoted = crate::status::unquote_git_path(trimmed);
    let cleaned = if strip_prefix && has_git_diff_prefix(&unquoted, allowed_prefixes) {
        unquoted[2..].to_string()
    } else {
        unquoted
    };
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

fn extract_diff_file_path(headers: &[&str], fallback_path: Option<&str>) -> Option<String> {
    const OLD_PREFIXES: &[u8] = b"aico1";
    const NEW_PREFIXES: &[u8] = b"bwico2";

    // Detect whether git emitted single-letter path prefixes (`a/`/`b/`, or `diff.mnemonicPrefix`
    // pairs like `i/`/`w/`, `c/`/`i/`, `c/`/`w/`, `c/`/`o/`, `1/`/`2/`). With `diff.noprefix=true`
    // both sides lack these distinct single-letter prefixes.
    let old_raw = headers
        .iter()
        .find_map(|h| h.strip_prefix("--- "))
        .map(|s| crate::status::unquote_git_path(s.split('\t').next().unwrap_or(s)));
    let new_raw = headers
        .iter()
        .find_map(|h| h.strip_prefix("+++ "))
        .map(|s| crate::status::unquote_git_path(s.split('\t').next().unwrap_or(s)));

    let strip_prefix = match (old_raw.as_deref(), new_raw.as_deref()) {
        (Some(o), Some(n)) if o != "/dev/null" && n != "/dev/null" => {
            has_git_diff_prefix(o, OLD_PREFIXES)
                && has_git_diff_prefix(n, NEW_PREFIXES)
                && o.as_bytes()[0] != n.as_bytes()[0]
        }
        (Some("/dev/null"), Some(n)) => has_git_diff_prefix(n, NEW_PREFIXES),
        (Some(o), Some("/dev/null")) => has_git_diff_prefix(o, OLD_PREFIXES),
        _ => headers.iter().any(|h| {
            h.strip_prefix("diff --git ").is_some_and(|rest| {
                let first =
                    crate::status::unquote_git_path(rest.split_whitespace().next().unwrap_or(""));
                has_git_diff_prefix(&first, OLD_PREFIXES)
            })
        }),
    };

    for &h in headers {
        if let Some(rest) = h.strip_prefix("+++ ")
            && let Some(p) = strip_diff_header_path(rest, NEW_PREFIXES, strip_prefix)
        {
            return Some(p);
        }
    }
    for &h in headers {
        if let Some(rest) = h.strip_prefix("rename to ") {
            let p = crate::status::unquote_git_path(rest);
            if !p.is_empty() {
                return Some(p);
            }
        }
    }
    for &h in headers {
        if let Some(rest) = h.strip_prefix("diff --cc ") {
            let p = crate::status::unquote_git_path(rest);
            if !p.is_empty() {
                return Some(p);
            }
        }
        if let Some(rest) = h.strip_prefix("diff --git ")
            && let Some((_, rhs)) = rest.rsplit_once(' ')
            && let Some(p) = strip_diff_header_path(rhs, NEW_PREFIXES, strip_prefix)
        {
            return Some(p);
        }
    }
    // Deleted file (`+++ /dev/null`) -> recover path from `--- ...` so caller can report missing file.
    for &h in headers {
        if let Some(rest) = h.strip_prefix("--- ")
            && let Some(p) = strip_diff_header_path(rest, OLD_PREFIXES, strip_prefix)
        {
            return Some(p);
        }
    }

    fallback_path
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

/// Resolves the target repo-relative file path and 0-based line number for `cursor_line`
/// inside a unified diff buffer (`GitDiff`, `GitObject` commit/stash diff, etc.).
pub fn resolve_diff_jump_target(
    diff_text: &str,
    cursor_line: usize,
    fallback_path: Option<&str>,
) -> Option<DiffJumpTarget> {
    let files = parse_unified_diff_files(diff_text);
    for file in &files {
        for hunk in &file.hunks {
            let hunk_end = if hunk.body.is_empty() {
                hunk.header_line
            } else {
                hunk.body_start + hunk.body.len() - 1
            };
            if cursor_line >= hunk.header_line && cursor_line <= hunk_end {
                let path = extract_diff_file_path(&file.headers, fallback_path)?;
                let (header_line, body_lines) = compute_hunk_target_lines(hunk.header, &hunk.body)?;
                let line = if cursor_line == hunk.header_line {
                    header_line
                } else {
                    body_lines[cursor_line - hunk.body_start]
                };
                return Some(DiffJumpTarget { path, line });
            }
        }
        if let (Some(h_start), Some(h_end)) = (file.header_start_line, file.header_end_line)
            && cursor_line >= h_start
            && cursor_line <= h_end
        {
            let path = extract_diff_file_path(&file.headers, fallback_path)?;
            let line = file
                .hunks
                .first()
                .and_then(|h| compute_hunk_target_lines(h.header, &h.body).map(|(l, _)| l))
                .unwrap_or(0);
            return Some(DiffJumpTarget { path, line });
        }
    }

    // Untracked file diff fallback: raw `+line` preview without `diff --git` / `@@` headers.
    if files.is_empty()
        && let Some(path) = fallback_path.map(str::trim).filter(|s| !s.is_empty())
    {
        let lines: Vec<&str> = diff_text.lines().collect();
        if let Some(cur) = lines.get(cursor_line)
            && cur.starts_with('+')
        {
            let target_line = lines[..cursor_line]
                .iter()
                .filter(|l| !l.starts_with('-') && !l.starts_with('\\'))
                .count();
            return Some(DiffJumpTarget {
                path: path.to_string(),
                line: target_line,
            });
        }
    }

    None
}

/// Builds a new-file unified diff patch from selected `+...` lines of an untracked file.
pub fn build_new_file_patch(rel_path: &str, selected_added_lines: &[&str]) -> Option<String> {
    let additions: Vec<&str> = selected_added_lines
        .iter()
        .copied()
        .filter(|l| l.starts_with('+'))
        .collect();
    if additions.is_empty() {
        return None;
    }
    let mut out = format!(
        "diff --git a/{rel_path} b/{rel_path}\nnew file mode 100644\n--- /dev/null\n+++ b/{rel_path}\n@@ -0,0 +1,{} @@\n",
        additions.len()
    );
    for l in additions {
        out.push_str(l);
        out.push('\n');
    }
    Some(out)
}

#[cfg(test)]
mod diff_slice_tests {
    use super::*;
    use std::collections::BTreeSet;
    use tempfile::tempdir;

    fn init_repo() -> tempfile::TempDir {
        let dir = tempdir().unwrap();
        let root = dir.path();
        run_git(root, &["init"]).unwrap();
        run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
        run_git(root, &["config", "user.name", "Vee Test"]).unwrap();
        dir
    }

    #[test]
    fn partial_hunk_forward_and_reverse_apply_cleanly_in_real_git_repo() {
        let dir = init_repo();
        let root = dir.path();
        let f = root.join("demo.txt");
        std::fs::write(&f, "line1\nline2\nline3\nline4\nline5\n").unwrap();
        run_git(root, &["add", "demo.txt"]).unwrap();
        run_git(root, &["commit", "-m", "init"]).unwrap();

        // Single hunk with two independent changes: replace line2 and insert line4_extra
        std::fs::write(&f, "line1\nline2_mod\nline3\nline4\nline4_extra\nline5\n").unwrap();
        let diff = run_git(root, &["diff", "--", "demo.txt"]).unwrap();
        let lines: Vec<&str> = diff.lines().collect();
        let minus_line2 = lines.iter().position(|l| *l == "-line2").unwrap();
        let plus_line2 = lines.iter().position(|l| *l == "+line2_mod").unwrap();

        // 1. Stage ONLY `-line2` / `+line2_mod`
        let patch = extract_diff_patch_for_range(&diff, minus_line2, plus_line2, false)
            .expect("should build partial-hunk patch");
        apply_patch(root, &patch, true, false).unwrap();

        let staged = run_git(root, &["diff", "--cached", "--", "demo.txt"]).unwrap();
        let unstaged = run_git(root, &["diff", "--", "demo.txt"]).unwrap();
        assert!(staged.contains("+line2_mod"), "staged:\n{staged}");
        assert!(!staged.contains("+line4_extra"), "staged:\n{staged}");
        assert!(unstaged.contains("+line4_extra"), "unstaged:\n{unstaged}");
        assert!(!unstaged.contains("+line2_mod"), "unstaged:\n{unstaged}");

        // 2. Context-only selection returns None
        let ctx_line = lines.iter().position(|l| *l == " line3").unwrap();
        assert!(extract_diff_patch_for_range(&diff, ctx_line, ctx_line, false).is_none());

        // 3. Stage remaining hunk by selecting only its `@@` header line
        let rem_lines: Vec<&str> = unstaged.lines().collect();
        let hdr_line = rem_lines.iter().position(|l| l.starts_with("@@ ")).unwrap();
        let hdr_patch = extract_diff_patch_for_range(&unstaged, hdr_line, hdr_line, false)
            .expect("header-only selection should stage full hunk");
        apply_patch(root, &hdr_patch, true, false).unwrap();
        assert!(
            run_git(root, &["diff", "--", "demo.txt"])
                .unwrap()
                .trim()
                .is_empty()
        );

        // 4. Unstage ONLY `+line4_extra` from staged diff (reverse = true)
        let full_staged = run_git(root, &["diff", "--cached", "--", "demo.txt"]).unwrap();
        let staged_lines: Vec<&str> = full_staged.lines().collect();
        let extra_idx = staged_lines
            .iter()
            .position(|l| *l == "+line4_extra")
            .unwrap();
        let rev_patch = extract_diff_patch_for_range(&full_staged, extra_idx, extra_idx, true)
            .expect("should build reverse partial-hunk patch");
        apply_patch(root, &rev_patch, true, true).unwrap();

        let staged_after = run_git(root, &["diff", "--cached", "--", "demo.txt"]).unwrap();
        let unstaged_after = run_git(root, &["diff", "--", "demo.txt"]).unwrap();
        assert!(staged_after.contains("+line2_mod"));
        assert!(!staged_after.contains("+line4_extra"));
        assert!(unstaged_after.contains("+line4_extra"));
    }

    #[test]
    fn multi_hunk_selection_in_same_file_applies_atomically_without_offset_drift() {
        let dir = init_repo();
        let root = dir.path();
        let f = root.join("multi.txt");
        let orig: String = (1..=30).map(|i| format!("row_{i}\n")).collect();
        std::fs::write(&f, &orig).unwrap();
        run_git(root, &["add", "multi.txt"]).unwrap();
        run_git(root, &["commit", "-m", "init"]).unwrap();

        // Two well-separated hunks (row 2 and row 28)
        let mut modified = orig.replace("row_2\n", "row_2\nadded_top_1\nadded_top_2\n");
        modified = modified.replace("row_28\n", "row_28\nadded_bot_1\nadded_bot_2\n");
        std::fs::write(&f, &modified).unwrap();

        let diff = run_git(root, &["diff", "--", "multi.txt"]).unwrap();
        let lines: Vec<&str> = diff.lines().collect();
        let top1 = lines.iter().position(|l| *l == "+added_top_1").unwrap();
        let bot1 = lines.iter().position(|l| *l == "+added_bot_1").unwrap();

        // Select from +added_top_1 through +added_bot_1 (includes +added_top_2, excludes +added_bot_2)
        let patch = extract_diff_patch_for_range(&diff, top1, bot1, false).unwrap();
        apply_patch(root, &patch, true, false).unwrap();

        let staged = run_git(root, &["diff", "--cached", "--", "multi.txt"]).unwrap();
        let unstaged = run_git(root, &["diff", "--", "multi.txt"]).unwrap();
        assert!(staged.contains("+added_top_1"));
        assert!(staged.contains("+added_top_2"));
        assert!(staged.contains("+added_bot_1"));
        assert!(!staged.contains("+added_bot_2"));
        assert!(unstaged.contains("+added_bot_2"));
        assert!(!unstaged.contains("+added_top_1"));

        // Also pin slice_hunk_patch directly
        let mut set = BTreeSet::new();
        set.insert(3usize);
        assert!(slice_hunk_patch(&unstaged, &set, false).is_some());
    }

    #[test]
    fn resolve_diff_jump_target_maps_hunk_headers_context_add_delete_and_multifile() {
        let diff = "\
commit deadbeef12345678
Author: Test <test@vee.dev>

diff --git a/src/a.rs b/src/a.rs
index 1111111..2222222 100644
--- a/src/a.rs
+++ b/src/a.rs
@@ -10,5 +12,6 @@ fn demo() {
 context_before
-removed_one
+added_one
+added_two
 context_after
diff --git a/src/deleted.rs b/src/deleted.rs
deleted file mode 100644
--- a/src/deleted.rs
+++ /dev/null
@@ -1,2 +0,0 @@
-gone_1
-gone_2
";
        let lines: Vec<&str> = diff.lines().collect();
        let at_commit = 0;
        assert!(resolve_diff_jump_target(diff, at_commit, None).is_none());

        let hdr_a = lines
            .iter()
            .position(|l| l.starts_with("@@ -10,5"))
            .unwrap();
        let ctx_before = lines.iter().position(|l| *l == " context_before").unwrap();
        let removed = lines.iter().position(|l| *l == "-removed_one").unwrap();
        let added_1 = lines.iter().position(|l| *l == "+added_one").unwrap();
        let added_2 = lines.iter().position(|l| *l == "+added_two").unwrap();
        let ctx_after = lines.iter().position(|l| *l == " context_after").unwrap();
        let file_hdr = lines
            .iter()
            .position(|l| l.starts_with("diff --git a/src/a.rs"))
            .unwrap();
        let deleted_line = lines.iter().position(|l| *l == "-gone_1").unwrap();

        assert_eq!(
            resolve_diff_jump_target(diff, file_hdr, None),
            Some(DiffJumpTarget {
                path: "src/a.rs".into(),
                line: 11,
            })
        );
        assert_eq!(
            resolve_diff_jump_target(diff, hdr_a, None),
            Some(DiffJumpTarget {
                path: "src/a.rs".into(),
                line: 11,
            })
        );
        assert_eq!(
            resolve_diff_jump_target(diff, ctx_before, None),
            Some(DiffJumpTarget {
                path: "src/a.rs".into(),
                line: 11,
            })
        );
        assert_eq!(
            resolve_diff_jump_target(diff, removed, None),
            Some(DiffJumpTarget {
                path: "src/a.rs".into(),
                line: 12,
            })
        );
        assert_eq!(
            resolve_diff_jump_target(diff, added_1, None),
            Some(DiffJumpTarget {
                path: "src/a.rs".into(),
                line: 12,
            })
        );
        assert_eq!(
            resolve_diff_jump_target(diff, added_2, None),
            Some(DiffJumpTarget {
                path: "src/a.rs".into(),
                line: 13,
            })
        );
        assert_eq!(
            resolve_diff_jump_target(diff, ctx_after, None),
            Some(DiffJumpTarget {
                path: "src/a.rs".into(),
                line: 14,
            })
        );
        assert_eq!(
            resolve_diff_jump_target(diff, deleted_line, None),
            Some(DiffJumpTarget {
                path: "src/deleted.rs".into(),
                line: 0,
            })
        );
    }

    #[test]
    fn resolve_diff_jump_target_supports_combined_conflict_diff_and_untracked_fallback() {
        let combined = "\
diff --cc conflict.txt
index 111,222..333
--- a/conflict.txt
+++ b/conflict.txt
@@@ -4,3 -4,3 +5,4 @@@
  keep
--old_both
++new_both
 +from_branch
";
        let lines: Vec<&str> = combined.lines().collect();
        let from_branch = lines.iter().position(|l| *l == " +from_branch").unwrap();
        assert_eq!(
            resolve_diff_jump_target(combined, from_branch, None),
            Some(DiffJumpTarget {
                path: "conflict.txt".into(),
                line: 6, // line 5=keep, line 6=new_both, line 7=from_branch -> 0-based 6
            })
        );

        let untracked = "+first\n+second\n+third\n";
        assert_eq!(
            resolve_diff_jump_target(untracked, 2, Some("new_file.txt")),
            Some(DiffJumpTarget {
                path: "new_file.txt".into(),
                line: 2,
            })
        );

        // diff.mnemonicPrefix=true (i/ and w/)
        let mnemonic = "\
diff --git i/src/main.rs w/src/main.rs
index 111..222 100644
--- i/src/main.rs
+++ w/src/main.rs
@@ -3,2 +3,3 @@
 keep
+added
";
        assert_eq!(
            resolve_diff_jump_target(mnemonic, 6, None),
            Some(DiffJumpTarget {
                path: "src/main.rs".into(),
                line: 3,
            })
        );

        // diff.noprefix=true (no a/b prefix, even when file lives in a folder named `a/`)
        let noprefix = "\
diff --git a/file.rs a/file.rs
--- a/file.rs
+++ a/file.rs
@@ -1,1 +1,2 @@
 first
+second
";
        assert_eq!(
            resolve_diff_jump_target(noprefix, 5, None),
            Some(DiffJumpTarget {
                path: "a/file.rs".into(),
                line: 1,
            })
        );
    }
}
