use std::path::{Path, PathBuf};

use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use vee_core::{Assoc, BufferId, BufferKind, Cursor, CursorSet, RegisterContent};
use vee_git::{
    CommitOptions, GitStatusView, PushOptions, ResolvedFugitiveObject, STANDARD_GIT_SUBCOMMANDS,
    StatusLineInfo, StatusSection, append_to_exclude, build_browse_url, build_commit_template,
    extract_blame_hash, git_blame_at, git_checkout, git_commit_amend_no_edit, git_commit_fixup,
    git_commit_squash_no_edit, git_delete_opts, git_diff, git_diff_against, git_diff_staged,
    git_dir, git_exclude_path, git_grep, git_log_args, git_move_force, git_push, git_read,
    git_rebase_abort, git_rebase_autosquash, git_rebase_continue, git_rebase_drop_commit,
    git_rebase_skip, git_revert, git_show, git_stash_apply, git_stash_pop, git_stash_push,
    git_stash_show, git_unstage_all, git_write, highlight_fugitive_status, highlight_git_blame,
    highlight_git_commit, highlight_git_diff, highlight_git_grep, highlight_git_log,
    highlight_git_rebase_todo, list_git_aliases, list_git_files, list_git_refs, next_file_line,
    next_item_line, next_section_line, prev_file_line, prev_item_line, prev_section_line,
    rebase_upstream_for_commit, resolve_fugitive_object, run_git, run_git_with_env,
    section_first_item_line,
};
use vee_ui::{CmdSuggestion, Overlay};

use crate::window::{FocusDir, SplitDirection, SplitPlacement};

use crate::editor::{CmdKind, Editor, GitPushResult, GitPushState, Mode, Pending};

/// Default height ratio for the top Git Fugitive status split (48% of screen).
const FUGITIVE_SPLIT_RATIO: f32 = 0.48;

/// Multi-key prefix states for `vim-fugitive` buffers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FugitivePrefix {
    C,
    Cv,
    CR,
    Cr,
    Cm,
    Cb,
    Co,
    Cz,
    P,
    R,
    D,
    G,
    BracketPrev,
    BracketNext,
}

impl Editor {
    pub(crate) fn resolve_git_root(&mut self) -> Result<PathBuf> {
        let from_active = self
            .active()
            .kind
            .file_path()
            .and_then(vee_git::find_repo_root);
        let root = from_active
            .or_else(|| self.git_root.clone())
            .or_else(|| vee_git::find_repo_root(&self.workspace_root))
            .ok_or_else(|| anyhow::anyhow!("Not inside a git repository"))?;
        self.git_root = Some(root.clone());
        self.git_branch = vee_git::current_branch(&root);
        Ok(root)
    }

    /// Opens or focuses the interactive `vim-fugitive` `:Git` status buffer with syntax highlighting.
    pub fn open_git_status(&mut self) -> Result<BufferId> {
        let root = self.resolve_git_root()?;

        // Reuse existing status buffer for this repo if already open (just like `:Git` in vim-fugitive)
        let existing_id = self.buffers.iter().find_map(|(&id, b)| {
            if matches!(&b.kind, BufferKind::GitStatus(r) if r == &root) {
                Some(id)
            } else {
                None
            }
        });

        if let Some(id) = existing_id {
            if let Some((view, line_info)) = self.git_status_views.get_mut(&id) {
                view.refresh()?;
                let (text, new_info) = view.render();
                *line_info = new_info;
                let hl = highlight_fugitive_status(&text);
                if let Some(b) = self.buffers.get_mut(&id) {
                    b.set_virtual_content(&text);
                    b.highlights = hl;
                }
            }
            if let Some(existing_win) = self.windows.find_window(|w| w.buffer == id) {
                self.windows.active = existing_win;
                self.sync_active_buffer_from_window();
            } else {
                self.windows.split_root(
                    SplitDirection::Horizontal,
                    SplitPlacement::Before,
                    id,
                    FUGITIVE_SPLIT_RATIO,
                );
                self.record_buffer_switch(id);
            }
            return Ok(id);
        }

        let view = GitStatusView::load(&root)?;
        let (text, line_info) = view.render();
        let hl = highlight_fugitive_status(&text);
        let id = self.create_buffer(BufferKind::GitStatus(root), &text);
        if let Some(b) = self.buffers.get_mut(&id) {
            b.readonly = true;
            b.highlights = hl;
            // Position cursor on first actionable item (Untracked / Unstaged / Staged / Unpushed)
            if let Some(first_line) = line_info.iter().position(|i| i.is_navigable_item()) {
                let ch = b.rope.line_to_char(first_line.min(b.rope.len_lines().saturating_sub(1)));
                b.cursors = CursorSet::single(Cursor::point(ch));
            }
        }
        self.git_status_views.insert(id, (view, line_info));
        self.windows.split_root(
            SplitDirection::Horizontal,
            SplitPlacement::Before,
            id,
            FUGITIVE_SPLIT_RATIO,
        );
        self.record_buffer_switch(id);
        Ok(id)
    }

    pub(crate) fn refresh_fugitive_status_buffer(&mut self, id: BufferId) {
        let _ = self.try_refresh_fugitive_status_buffer(id);
    }

    fn try_refresh_fugitive_status_buffer(&mut self, id: BufferId) -> Result<()> {
        let cur_line = self
            .buffers
            .get(&id)
            .map(|b| b.cursor_line_col(b.cursors.primary().head).0)
            .unwrap_or(0);
        let mut refreshed_root = None;
        if let Some((view, info)) = self.git_status_views.get_mut(&id) {
            view.refresh()?;
            refreshed_root = Some(view.repo_root.clone());
            let (txt, new_info) = view.render();
            let hl = highlight_fugitive_status(&txt);
            *info = new_info;
            if let Some(b) = self.buffers.get_mut(&id) {
                b.set_virtual_content(&txt);
                b.highlights = hl;
                let target_line = cur_line.min(b.rope.len_lines().saturating_sub(1));
                let ch = b.rope.line_to_char(target_line);
                b.cursors = CursorSet::single(Cursor::point(ch));
            }
        }
        if let Some(root) = refreshed_root.or_else(|| self.git_root.clone()) {
            self.git_branch = vee_git::current_branch(&root);
        }
        Ok(())
    }

    fn update_virtual_buffer_preserving_line(
        &mut self,
        id: BufferId,
        text: &str,
        highlights: Vec<vee_core::HighlightSpan>,
    ) {
        let cur_line = self
            .buffers
            .get(&id)
            .map(|b| b.cursor_line_col(b.cursors.primary().head).0)
            .unwrap_or(0);
        if let Some(b) = self.buffers.get_mut(&id) {
            b.set_virtual_content(text);
            b.highlights = highlights;
            let target_line = cur_line.min(b.rope.len_lines().saturating_sub(1));
            let ch = b.rope.line_to_char(target_line);
            b.cursors = CursorSet::single(Cursor::point(ch));
        }
    }

    /// Reloads a Fugitive view buffer in place (`:e` / `:e!`).
    /// Returns `None` if `id` is not a reloadable Fugitive buffer.
    pub(crate) fn reload_fugitive_buffer(&mut self, id: BufferId) -> Option<bool> {
        let kind = self.buffers.get(&id)?.kind.clone();
        match kind {
            BufferKind::GitStatus(_) => match self.try_refresh_fugitive_status_buffer(id) {
                Ok(()) => {
                    self.status_message = "Refreshed git status".into();
                    Some(true)
                }
                Err(e) => {
                    self.status_message = format!("Failed to refresh git status: {e}");
                    Some(false)
                }
            },
            BufferKind::GitBlame {
                path,
                repo_root,
                rev,
            } => match git_blame_at(&repo_root, &path, rev.as_deref(), &[]) {
                Ok(out) => {
                    let hl = highlight_git_blame(&out);
                    self.update_virtual_buffer_preserving_line(id, &out, hl);
                    self.status_message = "Refreshed git blame".into();
                    Some(true)
                }
                Err(e) => {
                    self.status_message = format!("Failed to refresh git blame: {e}");
                    Some(false)
                }
            },
            BufferKind::GitLog { repo_root } => match git_log_args(&repo_root, &[]) {
                Ok(out) => {
                    let hl = highlight_git_log(&out);
                    self.update_virtual_buffer_preserving_line(id, &out, hl);
                    self.status_message = "Refreshed git log".into();
                    Some(true)
                }
                Err(e) => {
                    self.status_message = format!("Failed to refresh git log: {e}");
                    Some(false)
                }
            },
            BufferKind::GitGrep { query, repo_root } => {
                let args: Vec<&str> = query.split_whitespace().collect();
                match git_grep(&repo_root, &args) {
                    Ok(out) => {
                        let hl = highlight_git_grep(&out);
                        self.update_virtual_buffer_preserving_line(id, &out, hl);
                        self.status_message = "Refreshed git grep".into();
                        Some(true)
                    }
                    Err(e) => {
                        self.status_message = format!("Failed to refresh git grep: {e}");
                        Some(false)
                    }
                }
            }
            BufferKind::GitDiff { title, repo_root } => {
                let res = if title.is_empty() || title == "repo" {
                    git_diff(&repo_root, None)
                } else {
                    let candidate = repo_root.join(&title);
                    if candidate.exists() {
                        git_diff(&repo_root, Some(&candidate))
                    } else {
                        let mut args = vec!["diff"];
                        args.extend(title.split_whitespace());
                        run_git(&repo_root, &args)
                    }
                };
                match res {
                    Ok(out) => {
                        let text = if out.trim().is_empty() {
                            "(no diff)\n".to_string()
                        } else {
                            out
                        };
                        let hl = highlight_git_diff(&text);
                        self.update_virtual_buffer_preserving_line(id, &text, hl);
                        self.status_message = "Refreshed git diff".into();
                        Some(true)
                    }
                    Err(e) => {
                        self.status_message = format!("Failed to refresh git diff: {e}");
                        Some(false)
                    }
                }
            }
            BufferKind::GitObject { spec, repo_root } => {
                let res = if let Some(rest) = spec.strip_prefix("git ") {
                    let tokens: Vec<&str> = rest.split_whitespace().collect();
                    run_git(&repo_root, &tokens).map(|out| {
                        let is_diff = out.contains("diff --git ") || out.contains("@@ ");
                        (out, is_diff)
                    })
                } else {
                    resolve_fugitive_object(&repo_root, &spec, None).and_then(|resolved| {
                        match resolved {
                            ResolvedFugitiveObject::GitObject {
                                content,
                                is_diff_or_commit,
                                ..
                            } => Ok((content, is_diff_or_commit)),
                            ResolvedFugitiveObject::WorktreeFile(path) => {
                                Ok((std::fs::read_to_string(path)?, false))
                            }
                            ResolvedFugitiveObject::Status => {
                                git_show(&repo_root, &spec).map(|out| (out, true))
                            }
                        }
                    })
                };
                match res {
                    Ok((content, is_diff)) => {
                        let hl = if is_diff {
                            highlight_git_diff(&content)
                        } else {
                            Vec::new()
                        };
                        self.update_virtual_buffer_preserving_line(id, &content, hl);
                        self.status_message = "Refreshed git object".into();
                        Some(true)
                    }
                    Err(e) => {
                        self.status_message = format!("Failed to refresh git object: {e}");
                        Some(false)
                    }
                }
            }
            _ => None,
        }
    }

    fn rerender_fugitive_status_buffer(&mut self, id: BufferId, target_line: Option<usize>) {
        let cur_line = target_line.unwrap_or_else(|| {
            self.buffers
                .get(&id)
                .map(|b| b.cursor_line_col(b.cursors.primary().head).0)
                .unwrap_or(0)
        });
        if let Some((view, info)) = self.git_status_views.get_mut(&id) {
            let (txt, new_info) = view.render();
            let hl = highlight_fugitive_status(&txt);
            *info = new_info;
            if let Some(b) = self.buffers.get_mut(&id) {
                b.set_virtual_content(&txt);
                b.highlights = hl;
                let clamped = cur_line.min(b.rope.len_lines().saturating_sub(1));
                let ch = b.rope.line_to_char(clamped);
                b.cursors = CursorSet::single(Cursor::point(ch));
            }
        }
    }

    fn move_cursor_to_line(&mut self, id: BufferId, line: usize) {
        if let Some(b) = self.buffers.get_mut(&id) {
            let clamped = line.min(b.rope.len_lines().saturating_sub(1));
            let ch = b.rope.line_to_char(clamped);
            b.cursors = CursorSet::single(Cursor::point(ch));
        }
    }

    pub(crate) fn open_git_commit_buffer_with_opts(
        &mut self,
        repo_root: PathBuf,
        opts: CommitOptions,
    ) {
        let template = build_commit_template(&repo_root, &opts);
        let hl = highlight_git_commit(&template);
        let amend = opts.amend;
        let id = self.create_buffer(BufferKind::GitCommit { repo_root, amend }, &template);
        if let Some(b) = self.buffers.get_mut(&id) {
            b.highlights = hl;
        }
        self.git_commit_opts.insert(id, opts);
        self.switch_buffer(id);
        self.mode = Mode::Insert;
    }

    pub(crate) fn open_git_diff_buffer(&mut self, repo_root: PathBuf, title: String, diff_text: &str) {
        let text = if diff_text.trim().is_empty() {
            "(no diff)\n".to_string()
        } else {
            diff_text.to_string()
        };
        let hl = highlight_git_diff(&text);
        let id = self.create_buffer(BufferKind::GitDiff { title, repo_root }, &text);
        if let Some(b) = self.buffers.get_mut(&id) {
            b.readonly = true;
            b.highlights = hl;
        }
        self.switch_buffer(id);
    }

    pub(crate) fn open_git_object_buffer(
        &mut self,
        repo_root: PathBuf,
        spec: String,
        content: &str,
        highlight_as_diff: bool,
    ) {
        let hl = if highlight_as_diff {
            highlight_git_diff(content)
        } else {
            Vec::new()
        };
        let id = self.create_buffer(BufferKind::GitObject { spec, repo_root }, content);
        if let Some(b) = self.buffers.get_mut(&id) {
            b.readonly = true;
            b.highlights = hl;
        }
        self.switch_buffer(id);
    }

    pub(crate) fn open_git_blame_buffer(
        &mut self,
        repo_root: PathBuf,
        path: PathBuf,
        rev: Option<String>,
        extra_flags: &[&str],
    ) {
        match git_blame_at(&repo_root, &path, rev.as_deref(), extra_flags) {
            Ok(out) => {
                let hl = highlight_git_blame(&out);
                let id = self.create_buffer(
                    BufferKind::GitBlame {
                        path,
                        repo_root,
                        rev,
                    },
                    &out,
                );
                if let Some(b) = self.buffers.get_mut(&id) {
                    b.readonly = true;
                    b.highlights = hl;
                }
                self.switch_buffer(id);
            }
            Err(e) => self.status_message = format!("Gblame error: {e}"),
        }
    }

    pub(crate) fn open_git_log_buffer(&mut self, repo_root: PathBuf, args: &[&str]) {
        match git_log_args(&repo_root, args) {
            Ok(out) => {
                let hl = highlight_git_log(&out);
                let id = self.create_buffer(BufferKind::GitLog { repo_root }, &out);
                if let Some(b) = self.buffers.get_mut(&id) {
                    b.readonly = true;
                    b.highlights = hl;
                }
                self.switch_buffer(id);
            }
            Err(e) => self.status_message = format!("Gclog error: {e}"),
        }
    }

    pub(crate) fn open_git_grep_buffer(&mut self, repo_root: PathBuf, args: &[&str]) {
        match git_grep(&repo_root, args) {
            Ok(out) => {
                let hl = highlight_git_grep(&out);
                let query = args.join(" ");
                let id = self.create_buffer(BufferKind::GitGrep { query, repo_root }, &out);
                if let Some(b) = self.buffers.get_mut(&id) {
                    b.readonly = true;
                    b.highlights = hl;
                }
                self.switch_buffer(id);
            }
            Err(e) => self.status_message = format!("Ggrep error: {e}"),
        }
    }

    /// Returns `true` when the active buffer is a Fugitive git screen.
    pub(crate) fn is_fugitive_buffer(&self) -> bool {
        matches!(
            self.active().kind,
            BufferKind::GitStatus(_)
                | BufferKind::GitLog { .. }
                | BufferKind::GitBlame { .. }
                | BufferKind::GitDiff { .. }
                | BufferKind::GitObject { .. }
                | BufferKind::GitGrep { .. }
        )
    }

    /// Starts command mode pre-populated with `prefill` (e.g. `Git commit `).
    pub(crate) fn populate_ex_cmdline(&mut self, prefill: &str) {
        self.cmd_input = prefill.to_string();
        self.mode = Mode::Command(CmdKind::Ex);
        self.cmd_suggestion_idx = None;
        self.cmd_suggestion_base = self.cmd_input.clone();
        self.update_cmdline_suggestions();
    }

    /// Expands Fugitive template placeholders (`<commit>`, `<file>`, `<branch>`, `<head>`,
    /// `<upstream>`, `<stash>`, `<section>`, `<cword>`, `<root>`, `<line>`, and `{var}` forms).
    pub(crate) fn expand_fugitive_template(&mut self, template: &str) -> Result<String, String> {
        if !template.contains('<') && !template.contains('{') {
            return Ok(template.to_string());
        }

        let id = self.active_buffer;
        let head_char = self.active().cursors.primary().head;
        let (line, col) = self.active().cursor_line_col(head_char);
        let line_text = self
            .active()
            .rope
            .line(line.min(self.active().rope.len_lines().saturating_sub(1)))
            .to_string();
        let cword = extract_cword(&line_text, col);
        let kind = self.active().kind.clone();
        let line_info = self
            .git_status_views
            .get(&id)
            .and_then(|(_, info)| info.get(line).cloned());

        let repo_root = match &kind {
            BufferKind::GitStatus(r) => Some(r.clone()),
            BufferKind::GitBlame { repo_root, .. }
            | BufferKind::GitLog { repo_root }
            | BufferKind::GitDiff { repo_root, .. }
            | BufferKind::GitObject { repo_root, .. }
            | BufferKind::GitGrep { repo_root, .. } => Some(repo_root.clone()),
            _ => self.resolve_git_root().ok(),
        };

        let commit = match &kind {
            BufferKind::GitStatus(_) => line_info
                .as_ref()
                .and_then(|li| li.commit_hash())
                .map(String::from),
            BufferKind::GitLog { .. } => line_text
                .split_whitespace()
                .next()
                .filter(|t| is_hex_commit_hash(t))
                .map(String::from),
            BufferKind::GitBlame { .. } => extract_blame_hash(&line_text),
            _ => cword
                .as_deref()
                .filter(|w| is_hex_commit_hash(w))
                .map(String::from),
        };

        let file = match &kind {
            BufferKind::GitStatus(_) => line_info
                .as_ref()
                .and_then(|li| li.file_entry())
                .map(|e| e.path.clone()),
            BufferKind::GitBlame { path, repo_root, .. } => Some(
                path.strip_prefix(repo_root)
                    .unwrap_or(path)
                    .to_string_lossy()
                    .into_owned(),
            ),
            BufferKind::GitDiff { title, .. } if !title.is_empty() && title != "repo" => {
                Some(title.clone())
            }
            _ => kind.file_path().map(|p| {
                if let Some(root) = &repo_root {
                    p.strip_prefix(root)
                        .unwrap_or(p)
                        .to_string_lossy()
                        .into_owned()
                } else {
                    p.to_string_lossy().into_owned()
                }
            }),
        };

        let stash = line_info.as_ref().and_then(|li| match li {
            StatusLineInfo::Stash(s) => Some(s.reference.clone()),
            _ => None,
        });

        let section = line_info.as_ref().and_then(|li| {
            let s = match li {
                StatusLineInfo::SectionHeading { section, .. } => *section,
                StatusLineInfo::File(e)
                | StatusLineInfo::DiffHunkHeader { entry: e, .. }
                | StatusLineInfo::DiffLine { entry: e, .. } => e.section,
                StatusLineInfo::Commit(c) => c.section,
                StatusLineInfo::Stash(_) => StatusSection::Stashes,
                _ => return None,
            };
            Some(
                match s {
                    StatusSection::Rebasing => "rebasing",
                    StatusSection::Sequencing => "sequencing",
                    StatusSection::Untracked => "untracked",
                    StatusSection::Unstaged => "unstaged",
                    StatusSection::Staged => "staged",
                    StatusSection::Unpushed => "unpushed",
                    StatusSection::Unpulled => "unpulled",
                    StatusSection::Stashes => "stashes",
                    StatusSection::Recent => "recent",
                }
                .to_string(),
            )
        });

        let branch = self
            .git_branch
            .clone()
            .or_else(|| repo_root.as_deref().and_then(vee_git::current_branch));

        let mut head_cache: Option<Option<String>> = None;
        let mut upstream_cache: Option<Option<String>> = None;

        let mut out = String::with_capacity(template.len() + 16);
        let bytes = template.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let b = bytes[i];
            if b == b'<' || b == b'{' {
                let close = if b == b'<' { b'>' } else { b'}' };
                if let Some(rel_end) = bytes[i + 1..].iter().position(|&c| c == close) {
                    let end = i + 1 + rel_end;
                    let var_raw = &template[i + 1..end];
                    let var = var_raw.to_ascii_lowercase();
                    let resolved: Option<Result<String, String>> = match var.as_str() {
                        "commit" | "hash" => Some(
                            commit
                                .clone()
                                .ok_or_else(|| "Fugitive template: no <commit> under cursor".into()),
                        ),
                        "file" | "path" => Some(
                            file.clone()
                                .ok_or_else(|| "Fugitive template: no <file> under cursor".into()),
                        ),
                        "branch" => Some(
                            branch
                                .clone()
                                .ok_or_else(|| "Fugitive template: no active <branch>".into()),
                        ),
                        "head" => {
                            let val = head_cache.get_or_insert_with(|| {
                                repo_root.as_deref().and_then(|r| {
                                    run_git(r, &["rev-parse", "--short", "HEAD"])
                                        .ok()
                                        .map(|s| s.trim().to_string())
                                        .filter(|s| !s.is_empty())
                                })
                            });
                            Some(
                                val.clone()
                                    .ok_or_else(|| "Fugitive template: cannot resolve <head>".into()),
                            )
                        }
                        "upstream" => {
                            let val = upstream_cache.get_or_insert_with(|| {
                                repo_root.as_deref().and_then(|r| {
                                    run_git(r, &["rev-parse", "--abbrev-ref", "@{upstream}"])
                                        .ok()
                                        .map(|s| s.trim().to_string())
                                        .filter(|s| !s.is_empty())
                                })
                            });
                            Some(
                                val.clone().ok_or_else(|| {
                                    "Fugitive template: no <upstream> configured".into()
                                }),
                            )
                        }
                        "stash" => Some(
                            stash
                                .clone()
                                .ok_or_else(|| "Fugitive template: no <stash> under cursor".into()),
                        ),
                        "section" => Some(
                            section
                                .clone()
                                .ok_or_else(|| "Fugitive template: no <section> under cursor".into()),
                        ),
                        "cword" => Some(
                            cword
                                .clone()
                                .ok_or_else(|| "Fugitive template: no <cword> under cursor".into()),
                        ),
                        "root" => Some(
                            repo_root
                                .as_ref()
                                .map(|r| r.to_string_lossy().into_owned())
                                .ok_or_else(|| "Fugitive template: not in a git repository".into()),
                        ),
                        "line" => Some(Ok((line + 1).to_string())),
                        _ => None,
                    };
                    if let Some(res) = resolved {
                        out.push_str(&res?);
                        i = end + 1;
                        continue;
                    }
                }
            }
            let ch = template[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
        Ok(out)
    }

    /// Returns `true` when Ex command-line suggestions should be displayed
    /// (i.e. in `:` mode, non-empty, and `cmdline_completion_delay_ms` has elapsed).
    pub fn cmdline_suggestions_visible(&self) -> bool {
        if self.mode != Mode::Command(CmdKind::Ex) || self.cmd_suggestions.is_empty() {
            return false;
        }
        match self.cmd_suggestions_ready_at {
            Some(ready_at) => std::time::Instant::now() >= ready_at,
            None => true,
        }
    }

    fn schedule_cmdline_suggestions_visibility(&mut self, was_visible: bool, immediate: bool) {
        if self.cmd_suggestions.is_empty() {
            self.cmd_suggestions_ready_at = None;
        } else if immediate || was_visible || self.config.cmdline_completion_delay_ms == 0 {
            self.cmd_suggestions_ready_at = Some(std::time::Instant::now());
        } else {
            self.cmd_suggestions_ready_at = Some(
                std::time::Instant::now()
                    + std::time::Duration::from_millis(self.config.cmdline_completion_delay_ms),
            );
        }
    }

    /// Clears active Ex command-line suggestions.
    pub(crate) fn clear_cmdline_suggestions(&mut self) {
        self.cmd_suggestions.clear();
        self.cmd_suggestion_idx = None;
        self.cmd_suggestion_base.clear();
        self.cmd_suggestions_ready_at = None;
    }

    /// Invalidates cached git aliases and refs (e.g. after running a git command or `:reload`).
    pub(crate) fn invalidate_git_completion_caches(&mut self) {
        self.git_aliases_cache = None;
        self.git_refs_cache = None;
        self.git_files_cache = None;
    }

    fn cached_git_aliases(&mut self, root: &Path) -> Vec<(String, String)> {
        if let Some((cached_root, aliases)) = &self.git_aliases_cache {
            if cached_root == root {
                return aliases.clone();
            }
        }
        let aliases = list_git_aliases(root);
        self.git_aliases_cache = Some((root.to_path_buf(), aliases.clone()));
        aliases
    }

    fn cached_git_refs(&mut self, root: &Path) -> Vec<String> {
        if let Some((cached_root, refs)) = &self.git_refs_cache {
            if cached_root == root {
                return refs.clone();
            }
        }
        let refs = list_git_refs(root);
        self.git_refs_cache = Some((root.to_path_buf(), refs.clone()));
        refs
    }

    fn cached_git_files(&mut self, root: &Path) -> Vec<String> {
        if let Some((cached_root, files)) = &self.git_files_cache {
            if cached_root == root {
                return files.clone();
            }
        }
        let files = list_git_files(root, 400);
        self.git_files_cache = Some((root.to_path_buf(), files.clone()));
        files
    }

    /// Recomputes live Ex command-line auto-suggestions for all Ex commands,
    /// command arguments (`:set`, `:theme`, `:Grapple`, `:lsp`, file/dir paths),
    /// and `:Git` / `:G` passthrough (aliases, subcommands, refs, files, flags).
    pub(crate) fn update_cmdline_suggestions(&mut self) {
        self.update_cmdline_suggestions_inner(false);
    }

    pub(crate) fn update_cmdline_suggestions_inner(&mut self, allow_empty: bool) {
        if self.mode != Mode::Command(CmdKind::Ex) {
            self.clear_cmdline_suggestions();
            return;
        }

        let was_visible = self.cmdline_suggestions_visible();
        let input = self.cmd_input.clone();
        let trimmed_start = input.trim_start();

        if trimmed_start.is_empty() && !allow_empty {
            self.cmd_suggestions.clear();
            self.cmd_suggestion_idx = None;
            self.cmd_suggestions_ready_at = None;
            return;
        }

        // 1. `:Git ...` / `:G ...` passthrough keeps its dedicated Git completer
        if let Some(after_git) = strip_git_cmd_prefix(trimmed_start) {
            self.update_git_cmdline_suggestions(after_git, was_visible, allow_empty);
            return;
        }

        let mut suggestions: Vec<(u8, CmdSuggestion)> = Vec::new();

        // 2. First token (no whitespace yet) -> Ex command name completion
        if !trimmed_start.contains(char::is_whitespace) {
            let query_lower = trimmed_start.to_ascii_lowercase();
            for &(name, desc) in EX_COMMANDS {
                let name_lower = name.to_ascii_lowercase();
                if let Some(mut rank) = match_rank(&name_lower, &query_lower) {
                    // Slight preference for exact-case prefix matches when user typed uppercase
                    if !trimmed_start.is_empty() && name.starts_with(trimmed_start) {
                        rank = rank.saturating_sub(0);
                    } else if !trimmed_start.is_empty()
                        && trimmed_start.chars().any(char::is_uppercase)
                        && !name.starts_with(trimmed_start)
                    {
                        rank = rank.saturating_add(1);
                    }
                    suggestions.push((
                        rank,
                        CmdSuggestion {
                            label: name.to_string(),
                            kind: "cmd".into(),
                            detail: Some(desc.to_string()),
                        },
                    ));
                }
            }
        } else {
            // 3. Argument position -> dispatch by Ex command
            let mut parts = trimmed_start.splitn(2, char::is_whitespace);
            let cmd = parts.next().unwrap_or("");
            let rest = parts.next().unwrap_or("");
            let ends_with_space = rest.is_empty() || rest.ends_with(char::is_whitespace);
            let tokens: Vec<&str> = rest.split_whitespace().collect();
            let partial = if ends_with_space {
                ""
            } else {
                tokens.last().copied().unwrap_or("")
            };
            let partial_lower = partial.to_ascii_lowercase();

            match cmd {
                "set" => {
                    for &(opt, desc) in SET_OPTIONS {
                        if let Some(rank) = match_rank(&opt.to_ascii_lowercase(), &partial_lower) {
                            suggestions.push((
                                rank,
                                CmdSuggestion {
                                    label: opt.to_string(),
                                    kind: "opt".into(),
                                    detail: Some(desc.to_string()),
                                },
                            ));
                        }
                    }
                }
                "theme" | "colorscheme" | "colo" => {
                    let mut seen = std::collections::HashSet::new();
                    for &name in vee_ui::Theme::builtin_names() {
                        seen.insert(name.to_string());
                        if let Some(rank) = match_rank(&name.to_ascii_lowercase(), &partial_lower) {
                            suggestions.push((
                                rank,
                                CmdSuggestion {
                                    label: name.to_string(),
                                    kind: "theme".into(),
                                    detail: Some("built-in theme".into()),
                                },
                            ));
                        }
                    }
                    if let Some(dir) = crate::config::themes_dir()
                        && let Ok(entries) = std::fs::read_dir(&dir)
                    {
                        for entry in entries.flatten() {
                            let path = entry.path();
                            if path.extension().and_then(|e| e.to_str()) == Some("toml")
                                && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                                && seen.insert(stem.to_string())
                                && let Some(rank) =
                                    match_rank(&stem.to_ascii_lowercase(), &partial_lower)
                            {
                                suggestions.push((
                                    rank,
                                    CmdSuggestion {
                                        label: stem.to_string(),
                                        kind: "theme".into(),
                                        detail: Some("user theme".into()),
                                    },
                                ));
                            }
                        }
                    }
                }
                "Grapple" | "grapple" => {
                    for &(sub, desc) in GRAPPLE_SUBCOMMANDS {
                        if let Some(rank) = match_rank(&sub.to_ascii_lowercase(), &partial_lower) {
                            suggestions.push((
                                rank,
                                CmdSuggestion {
                                    label: sub.to_string(),
                                    kind: "sub".into(),
                                    detail: Some(desc.to_string()),
                                },
                            ));
                        }
                    }
                }
                "lsp" => {
                    for &(sub, desc) in LSP_SUBCOMMANDS {
                        if let Some(rank) = match_rank(&sub.to_ascii_lowercase(), &partial_lower) {
                            suggestions.push((
                                rank,
                                CmdSuggestion {
                                    label: sub.to_string(),
                                    kind: "sub".into(),
                                    detail: Some(desc.to_string()),
                                },
                            ));
                        }
                    }
                }
                "e" | "edit" | "e!" | "edit!" | "w" | "write" | "sp" | "split" | "vs" | "vsp"
                | "vsplit" | "Oil" | "oil" | "restart" | "restart!" | "GMove" | "Gmove"
                | "GRename" | "Grename" | "Gedit" | "Ge" | "Gsplit" | "Gvsplit" => {
                    let dirs_only = matches!(cmd, "Oil" | "oil");
                    complete_fs_paths(&self.workspace_root, partial, dirs_only, &mut suggestions);
                }
                _ => {}
            }
        }

        suggestions.sort_by(|(ra, a), (rb, b)| ra.cmp(rb).then_with(|| a.label.cmp(&b.label)));
        suggestions.truncate(50);
        self.cmd_suggestions = suggestions.into_iter().map(|(_, s)| s).collect();
        self.cmd_suggestion_idx = None;
        self.cmd_suggestion_base = self.cmd_input.clone();
        self.schedule_cmdline_suggestions_visibility(was_visible, allow_empty);
    }

    fn update_git_cmdline_suggestions(
        &mut self,
        after_git: &str,
        was_visible: bool,
        immediate: bool,
    ) {
        let Ok(root) = self.resolve_git_root() else {
            self.cmd_suggestions.clear();
            self.cmd_suggestion_idx = None;
            self.cmd_suggestions_ready_at = None;
            return;
        };

        let ends_with_space = after_git.ends_with(char::is_whitespace);
        let mut tokens = split_shell_args(after_git);
        let partial = if ends_with_space {
            String::new()
        } else {
            tokens.pop().unwrap_or_default()
        };

        // Strip leading fugitive wrapper flags so subcommand position is accurate
        let non_wrapper_tokens: Vec<&str> = tokens
            .iter()
            .map(String::as_str)
            .skip_while(|t| matches!(*t, "--paginate" | "-p" | "++curwin"))
            .collect();

        let partial_lower = partial.to_ascii_lowercase();
        let mut suggestions: Vec<(u8, CmdSuggestion)> = Vec::new();

        if non_wrapper_tokens.is_empty() {
            // Subcommand position: custom git aliases + standard git subcommands
            let aliases = self.cached_git_aliases(&root);
            let mut seen = std::collections::HashSet::new();
            for (name, expansion) in aliases {
                let name_lower = name.to_ascii_lowercase();
                if let Some(rank) = match_rank(&name_lower, &partial_lower) {
                    seen.insert(name.clone());
                    let detail = truncate_one_line(&expansion, 52);
                    suggestions.push((
                        rank,
                        CmdSuggestion {
                            label: name,
                            kind: "alias".into(),
                            detail: Some(detail),
                        },
                    ));
                }
            }
            for &(sub, desc) in STANDARD_GIT_SUBCOMMANDS {
                if seen.contains(sub) {
                    continue;
                }
                if let Some(rank) = match_rank(sub, &partial_lower) {
                    suggestions.push((
                        rank + 1,
                        CmdSuggestion {
                            label: sub.to_string(),
                            kind: "git".into(),
                            detail: Some(desc.to_string()),
                        },
                    ));
                }
            }
        } else {
            let subcmd = non_wrapper_tokens[0];
            if partial.starts_with('-') {
                for &(flag, desc) in git_flags_for_subcommand(subcmd) {
                    if let Some(rank) = match_rank(&flag.to_ascii_lowercase(), &partial_lower) {
                        suggestions.push((
                            rank,
                            CmdSuggestion {
                                label: flag.to_string(),
                                kind: "flag".into(),
                                detail: Some(desc.to_string()),
                            },
                        ));
                    }
                }
            } else {
                let want_files = matches!(
                    subcmd,
                    "add" | "restore" | "diff" | "blame" | "rm" | "mv" | "checkout" | "reset"
                );
                let want_refs = !matches!(subcmd, "add" | "rm" | "mv" | "clean" | "init");
                if want_refs {
                    for r in self.cached_git_refs(&root) {
                        if let Some(rank) = match_rank(&r.to_ascii_lowercase(), &partial_lower) {
                            suggestions.push((
                                rank,
                                CmdSuggestion {
                                    label: r,
                                    kind: "ref".into(),
                                    detail: None,
                                },
                            ));
                        }
                    }
                }
                if want_files {
                    for f in self.cached_git_files(&root) {
                        if let Some(rank) = match_rank(&f.to_ascii_lowercase(), &partial_lower) {
                            suggestions.push((
                                rank + 1,
                                CmdSuggestion {
                                    label: f,
                                    kind: "file".into(),
                                    detail: None,
                                },
                            ));
                        }
                    }
                }
            }
        }

        suggestions.sort_by(|(ra, a), (rb, b)| ra.cmp(rb).then_with(|| a.label.cmp(&b.label)));
        suggestions.truncate(50);
        self.cmd_suggestions = suggestions.into_iter().map(|(_, s)| s).collect();
        self.cmd_suggestion_idx = None;
        self.cmd_suggestion_base = self.cmd_input.clone();
        self.schedule_cmdline_suggestions_visibility(was_visible, immediate);
    }

    /// Cycles Ex command-line auto-suggestions (`<Tab>`/`<C-n>` forward, `<S-Tab>`/`<C-p>` backward)
    /// and replaces the current token in `cmd_input` with the selected suggestion.
    pub(crate) fn apply_cmdline_suggestion(&mut self, forward: bool) -> bool {
        if self.cmd_suggestions.is_empty() {
            self.update_cmdline_suggestions_inner(true);
        }
        if self.cmd_suggestions.is_empty() {
            return false;
        }
        // Explicit completion cycling reveals the suggestion popup immediately.
        self.cmd_suggestions_ready_at = Some(std::time::Instant::now());
        let len = self.cmd_suggestions.len();
        let next_idx = match self.cmd_suggestion_idx {
            None => {
                if forward {
                    0
                } else {
                    len - 1
                }
            }
            Some(i) => {
                if forward {
                    (i + 1) % len
                } else {
                    (i + len - 1) % len
                }
            }
        };
        self.cmd_suggestion_idx = Some(next_idx);
        let chosen = self.cmd_suggestions[next_idx].label.clone();

        // Replace the trailing partial token in `cmd_suggestion_base`
        let base = &self.cmd_suggestion_base;
        let prefix = if base.ends_with(char::is_whitespace) {
            base.as_str()
        } else if let Some(pos) = base.rfind(char::is_whitespace) {
            &base[..=pos]
        } else {
            ""
        };
        self.cmd_input = format!("{prefix}{chosen}");
        true
    }

    /// Re-highlights non-Tree-sitter git buffers (like `GitCommit` or `git-rebase-todo`) lazily.
    pub(crate) fn refresh_git_buffer_highlights(&mut self, id: BufferId) {
        let Some(buf) = self.buffers.get_mut(&id) else {
            return;
        };
        match &buf.kind {
            BufferKind::GitCommit { .. } => {
                let text = buf.text();
                buf.highlights = highlight_git_commit(&text);
            }
            BufferKind::File(p)
                if p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n == "git-rebase-todo" || n == "COMMIT_EDITMSG") =>
            {
                let text = buf.text();
                if p.file_name().and_then(|n| n.to_str()) == Some("git-rebase-todo") {
                    buf.highlights = highlight_git_rebase_todo(&text);
                } else {
                    buf.highlights = highlight_git_commit(&text);
                }
            }
            _ => {}
        }
    }

    // =========================================================================
    // Status buffer: Normal-mode key handler
    // =========================================================================

    pub(crate) async fn handle_fugitive_normal_key(&mut self, key: KeyEvent) -> bool {
        if key.modifiers.contains(KeyModifiers::ALT) {
            return false;
        }
        let id = self.active_buffer;
        let line = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head)
            .0;
        let line_info = self
            .git_status_views
            .get(&id)
            .and_then(|(_, info)| info.get(line).cloned());

        // Ctrl-P / Ctrl-N navigation in status buffer
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('p') => {
                    let count = self.take_count();
                    if let Some(target) = self
                        .git_status_views
                        .get(&id)
                        .and_then(|(_, info)| prev_item_line(info, line, count))
                    {
                        self.move_cursor_to_line(id, target);
                    }
                    return true;
                }
                KeyCode::Char('n') => {
                    let count = self.take_count();
                    if let Some(target) = self
                        .git_status_views
                        .get(&id)
                        .and_then(|(_, info)| next_item_line(info, line, count))
                    {
                        self.move_cursor_to_line(id, target);
                    }
                    return true;
                }
                _ => return false,
            }
        }

        match key.code {
            // Staging / unstaging / toggling (supports hunk, file, and section heading!)
            KeyCode::Char('s') => {
                self.fugitive_stage_at_line(id, line_info);
                true
            }
            KeyCode::Char('u') => {
                self.fugitive_unstage_at_line(id, line_info);
                true
            }
            KeyCode::Char('-') => {
                self.fugitive_toggle_stage_at_line(id, line_info);
                true
            }
            KeyCode::Char('U') => {
                if let Ok(root) = self.resolve_git_root() {
                    match git_unstage_all(&root) {
                        Ok(_) => {
                            self.refresh_fugitive_status_buffer(id);
                            self.status_message = "Unstaged all changes".into();
                        }
                        Err(e) => self.status_message = format!("Unstage all failed: {e}"),
                    }
                }
                true
            }
            KeyCode::Char('X') => {
                let raw_count = self.count.take();
                self.fugitive_discard_at_line(id, line_info, raw_count);
                true
            }

            // Inline diffs (`=`, `>`, `<`)
            KeyCode::Char('=') => {
                self.fugitive_inline_diff_at_line(id, line_info, None);
                true
            }
            KeyCode::Char('>') => {
                self.fugitive_inline_diff_at_line(id, line_info, Some(true));
                true
            }
            KeyCode::Char('<') => {
                self.fugitive_inline_diff_at_line(id, line_info, Some(false));
                true
            }

            // Intent-to-add (`I` / `P` on untracked, or expand inline diff for hunk staging)
            KeyCode::Char('I') | KeyCode::Char('P') => {
                if let Some(ref li) = line_info {
                    if let Some(e) = li.file_entry() {
                        if e.section == StatusSection::Untracked {
                            if let Some((view, _)) = self.git_status_views.get_mut(&id) {
                                match view.intent_to_add(e) {
                                    Ok(()) => {
                                        self.rerender_fugitive_status_buffer(id, None);
                                        self.status_message = format!("Intent-to-add {}", e.path);
                                    }
                                    Err(err) => self.status_message = format!("add -N failed: {err}"),
                                }
                            }
                        } else {
                            self.fugitive_inline_diff_at_line(id, line_info, Some(true));
                        }
                    } else if let StatusLineInfo::Commit(c) = li {
                        if c.section == StatusSection::Unpushed {
                            self.populate_ex_cmdline(&format!("Git push origin {}:HEAD", c.hash));
                        }
                    }
                }
                true
            }

            // Open item under cursor (`<CR>`, `o`, `O`)
            KeyCode::Enter | KeyCode::Char('o') | KeyCode::Char('O') => {
                self.fugitive_open_line_info(line_info).await;
                true
            }

            // Navigation (`(`, `)`, `i`, `J`, `K`)
            KeyCode::Char('(') => {
                let count = self.take_count();
                if let Some(target) = self
                    .git_status_views
                    .get(&id)
                    .and_then(|(_, info)| prev_item_line(info, line, count))
                {
                    self.move_cursor_to_line(id, target);
                }
                true
            }
            KeyCode::Char(')') => {
                let count = self.take_count();
                if let Some(target) = self
                    .git_status_views
                    .get(&id)
                    .and_then(|(_, info)| next_item_line(info, line, count))
                {
                    self.move_cursor_to_line(id, target);
                }
                true
            }
            KeyCode::Char('i') => {
                // Jump to next file or hunk, auto-expanding inline diffs
                self.fugitive_next_hunk_auto_expand(id, line);
                true
            }
            KeyCode::Char('J') => {
                self.fugitive_next_hunk_auto_expand(id, line);
                true
            }
            KeyCode::Char('K') => {
                self.fugitive_prev_hunk_auto_expand(id, line);
                true
            }

            // Prefixes (`c`, `p`, `r`, `d`, `g`, `[`, `]`)
            KeyCode::Char('c') => {
                self.pending = Pending::FugitivePrefix(FugitivePrefix::C);
                true
            }
            KeyCode::Char('p') => {
                self.pending = Pending::FugitivePrefix(FugitivePrefix::P);
                true
            }
            KeyCode::Char('r') => {
                self.pending = Pending::FugitivePrefix(FugitivePrefix::R);
                true
            }
            KeyCode::Char('d') => {
                self.pending = Pending::FugitivePrefix(FugitivePrefix::D);
                true
            }
            KeyCode::Char('g') => {
                self.pending = Pending::FugitivePrefix(FugitivePrefix::G);
                true
            }
            KeyCode::Char('[') => {
                self.pending = Pending::FugitivePrefix(FugitivePrefix::BracketPrev);
                true
            }
            KeyCode::Char(']') => {
                self.pending = Pending::FugitivePrefix(FugitivePrefix::BracketNext);
                true
            }

            // Refresh (`R`)
            KeyCode::Char('R') => {
                self.refresh_fugitive_status_buffer(id);
                self.status_message = "Refreshed git status".into();
                true
            }

            // Prepopulate command line with file/commit under cursor (`.`)
            KeyCode::Char('.') => {
                if let Some(li) = line_info {
                    if let Some(e) = li.file_entry() {
                        self.populate_ex_cmdline(&format!("Git  {}", e.path));
                    } else if let Some(h) = li.commit_hash() {
                        self.populate_ex_cmdline(&format!("Git  {h}"));
                    }
                }
                true
            }

            // Close (`q`)
            KeyCode::Char('q') => {
                if !self.window_close() {
                    if let Some(prev) = self.previous_buffer {
                        self.switch_buffer(prev);
                    }
                }
                true
            }

            _ => false,
        }
    }

    // =========================================================================
    // Status buffer: Visual-mode key handler (multi-file staging/unstaging/etc.)
    // =========================================================================

    pub(crate) fn handle_fugitive_visual_key(&mut self, key: KeyEvent) -> bool {
        let id = self.active_buffer;
        let (start_char, end_char) = self.active().cursors.primary().range();
        let start_line = self.active().rope.char_to_line(start_char.min(self.active().rope.len_chars()));
        let end_line = self.active().rope.char_to_line(end_char.min(self.active().rope.len_chars()));

        let entries: Vec<vee_git::StatusEntry> = {
            let mut seen = std::collections::HashSet::new();
            let mut list = Vec::new();
            if let Some((_, info)) = self.git_status_views.get(&id) {
                for l in start_line..=end_line {
                    if let Some(Some(e)) = info.get(l).map(|i| i.file_entry()) {
                        let key = (e.section, e.path.clone());
                        if seen.insert(key) {
                            list.push(e.clone());
                        }
                    }
                }
            }
            list
        };

        match key.code {
            KeyCode::Char('s') => {
                for e in &entries {
                    if let Some((view, _)) = self.git_status_views.get_mut(&id) {
                        let _ = view.stage_entry(e);
                    }
                }
                self.rerender_fugitive_status_buffer(id, Some(start_line));
                self.mode = Mode::Normal;
                self.status_message = format!("Staged {} file(s)", entries.len());
                true
            }
            KeyCode::Char('u') => {
                for e in &entries {
                    if let Some((view, _)) = self.git_status_views.get_mut(&id) {
                        let _ = view.unstage_entry(e);
                    }
                }
                self.rerender_fugitive_status_buffer(id, Some(start_line));
                self.mode = Mode::Normal;
                self.status_message = format!("Unstaged {} file(s)", entries.len());
                true
            }
            KeyCode::Char('-') => {
                for e in &entries {
                    if let Some((view, _)) = self.git_status_views.get_mut(&id) {
                        let _ = view.toggle_stage(e);
                    }
                }
                self.rerender_fugitive_status_buffer(id, Some(start_line));
                self.mode = Mode::Normal;
                true
            }
            KeyCode::Char('=') | KeyCode::Char('>') | KeyCode::Char('<') => {
                let mode = match key.code {
                    KeyCode::Char('>') => Some(true),
                    KeyCode::Char('<') => Some(false),
                    _ => None,
                };
                if let Some((view, _)) = self.git_status_views.get_mut(&id) {
                    for e in &entries {
                        match mode {
                            Some(true) => view.expand_inline_diff(e),
                            Some(false) => view.collapse_inline_diff(e),
                            None => view.toggle_inline_diff(e),
                        }
                    }
                }
                self.rerender_fugitive_status_buffer(id, Some(start_line));
                self.mode = Mode::Normal;
                true
            }
            KeyCode::Char('X') => {
                let raw_count = self.count.take();
                for e in &entries {
                    if let Some((view, _)) = self.git_status_views.get_mut(&id) {
                        let _ = view.discard_entry_with_count(e, raw_count);
                    }
                }
                self.rerender_fugitive_status_buffer(id, Some(start_line));
                self.mode = Mode::Normal;
                self.status_message = format!("Discarded {} file(s)", entries.len());
                true
            }
            _ => false,
        }
    }

    // =========================================================================
    // Multi-key prefix dispatcher (`c*`, `r*`, `d*`, `g*`, `[*`, `]*`)
    // =========================================================================

    pub(crate) async fn handle_fugitive_prefix(&mut self, prefix: FugitivePrefix, key: KeyEvent) {
        self.pending = Pending::None;
        let id = self.active_buffer;
        let kind = self.active().kind.clone();
        let line = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head)
            .0;

        let line_info = if matches!(kind, BufferKind::GitStatus(_)) {
            self.git_status_views
                .get(&id)
                .and_then(|(_, info)| info.get(line).cloned())
        } else {
            None
        };

        let commit_under_cursor = self.commit_hash_under_cursor(id, line);

        match prefix {
            // ---------------- Commit / Revert / Merge / Branch / Checkout / Stash ----------------
            FugitivePrefix::C => match key.code {
                KeyCode::Char('c') | KeyCode::Enter => {
                    if let Ok(root) = self.resolve_git_root() {
                        let has_staged = self
                            .git_status_views
                            .get(&id)
                            .map(|(v, _)| !v.staged.is_empty())
                            .unwrap_or_else(|| {
                                GitStatusView::load(&root)
                                    .map(|v| !v.staged.is_empty())
                                    .unwrap_or(false)
                            });
                        if !has_staged {
                            self.status_message = "git: nothing staged to commit".into();
                        } else {
                            self.open_git_commit_buffer_with_opts(root, CommitOptions::default());
                        }
                    }
                }
                KeyCode::Char('a') => {
                    if let Ok(root) = self.resolve_git_root() {
                        self.open_git_commit_buffer_with_opts(
                            root,
                            CommitOptions {
                                amend: true,
                                ..Default::default()
                            },
                        );
                    }
                }
                KeyCode::Char('e') => {
                    if let Ok(root) = self.resolve_git_root() {
                        match git_commit_amend_no_edit(&root, false) {
                            Ok(out) => {
                                self.status_message =
                                    out.lines().next().unwrap_or("Amended HEAD").into();
                                self.refresh_fugitive_status_buffer(id);
                            }
                            Err(e) => self.status_message = format!("Amend failed: {e}"),
                        }
                    }
                }
                KeyCode::Char('w') => {
                    if let Ok(root) = self.resolve_git_root() {
                        self.open_git_commit_buffer_with_opts(
                            root,
                            CommitOptions {
                                amend: true,
                                only: true,
                                ..Default::default()
                            },
                        );
                    }
                }
                KeyCode::Char('W') => {
                    if let (Ok(root), Some(hash)) = (self.resolve_git_root(), commit_under_cursor) {
                        self.open_git_commit_buffer_with_opts(
                            root,
                            CommitOptions {
                                reword_target: Some(hash),
                                ..Default::default()
                            },
                        );
                    } else {
                        self.status_message = "No commit under cursor for cW".into();
                    }
                }
                KeyCode::Char('f') => {
                    if let (Ok(root), Some(hash)) = (self.resolve_git_root(), commit_under_cursor) {
                        match git_commit_fixup(&root, &hash) {
                            Ok(out) => {
                                self.status_message =
                                    out.lines().next().unwrap_or("Created fixup commit").into();
                                self.refresh_fugitive_status_buffer(id);
                            }
                            Err(e) => self.status_message = format!("Fixup failed: {e}"),
                        }
                    } else {
                        self.status_message = "No commit under cursor for cf".into();
                    }
                }
                KeyCode::Char('F') => {
                    if let (Ok(root), Some(hash)) = (self.resolve_git_root(), commit_under_cursor) {
                        match git_commit_fixup(&root, &hash) {
                            Ok(_) => {
                                let up = rebase_upstream_for_commit(&root, &hash);
                                match git_rebase_autosquash(&root, &up) {
                                    Ok(_) => {
                                        self.status_message =
                                            format!("Fixup & autosquashed into {hash}");
                                        self.refresh_fugitive_status_buffer(id);
                                    }
                                    Err(e) => self.status_message = format!("Autosquash failed: {e}"),
                                }
                            }
                            Err(e) => self.status_message = format!("Fixup failed: {e}"),
                        }
                    } else {
                        self.status_message = "No commit under cursor for cF".into();
                    }
                }
                KeyCode::Char('s') => {
                    if let (Ok(root), Some(hash)) = (self.resolve_git_root(), commit_under_cursor) {
                        match git_commit_squash_no_edit(&root, &hash) {
                            Ok(out) => {
                                self.status_message =
                                    out.lines().next().unwrap_or("Created squash commit").into();
                                self.refresh_fugitive_status_buffer(id);
                            }
                            Err(e) => self.status_message = format!("Squash failed: {e}"),
                        }
                    } else {
                        self.status_message = "No commit under cursor for cs".into();
                    }
                }
                KeyCode::Char('S') => {
                    if let (Ok(root), Some(hash)) = (self.resolve_git_root(), commit_under_cursor) {
                        match git_commit_squash_no_edit(&root, &hash) {
                            Ok(_) => {
                                let up = rebase_upstream_for_commit(&root, &hash);
                                match git_rebase_autosquash(&root, &up) {
                                    Ok(_) => {
                                        self.status_message =
                                            format!("Squashed & autosquashed into {hash}");
                                        self.refresh_fugitive_status_buffer(id);
                                    }
                                    Err(e) => self.status_message = format!("Autosquash failed: {e}"),
                                }
                            }
                            Err(e) => self.status_message = format!("Squash failed: {e}"),
                        }
                    } else {
                        self.status_message = "No commit under cursor for cS".into();
                    }
                }
                KeyCode::Char('n') => {
                    if let (Ok(root), Some(hash)) = (self.resolve_git_root(), commit_under_cursor) {
                        self.open_git_commit_buffer_with_opts(
                            root,
                            CommitOptions {
                                squash: Some(hash),
                                ..Default::default()
                            },
                        );
                    } else {
                        self.status_message = "No commit under cursor for cn".into();
                    }
                }
                KeyCode::Char('v') => self.pending = Pending::FugitivePrefix(FugitivePrefix::Cv),
                KeyCode::Char('R') => self.pending = Pending::FugitivePrefix(FugitivePrefix::CR),
                KeyCode::Char('r') => self.pending = Pending::FugitivePrefix(FugitivePrefix::Cr),
                KeyCode::Char('m') => self.pending = Pending::FugitivePrefix(FugitivePrefix::Cm),
                KeyCode::Char('b') => self.pending = Pending::FugitivePrefix(FugitivePrefix::Cb),
                KeyCode::Char('o') => self.pending = Pending::FugitivePrefix(FugitivePrefix::Co),
                KeyCode::Char('z') => self.pending = Pending::FugitivePrefix(FugitivePrefix::Cz),
                KeyCode::Char(' ') => self.populate_ex_cmdline("Git commit "),
                KeyCode::Char('?') => self.show_fugitive_help_section("Commit"),
                _ => {}
            },
            FugitivePrefix::Cv => match key.code {
                KeyCode::Char('c') | KeyCode::Enter => {
                    if let Ok(root) = self.resolve_git_root() {
                        self.open_git_commit_buffer_with_opts(
                            root,
                            CommitOptions {
                                verbose: true,
                                ..Default::default()
                            },
                        );
                    }
                }
                KeyCode::Char('a') => {
                    if let Ok(root) = self.resolve_git_root() {
                        self.open_git_commit_buffer_with_opts(
                            root,
                            CommitOptions {
                                amend: true,
                                verbose: true,
                                ..Default::default()
                            },
                        );
                    }
                }
                KeyCode::Char(' ') => self.populate_ex_cmdline("Git commit -v "),
                _ => {}
            },
            FugitivePrefix::CR => match key.code {
                KeyCode::Char('a') => {
                    if let Ok(root) = self.resolve_git_root() {
                        self.open_git_commit_buffer_with_opts(
                            root,
                            CommitOptions {
                                amend: true,
                                reset_author: true,
                                ..Default::default()
                            },
                        );
                    }
                }
                KeyCode::Char('e') => {
                    if let Ok(root) = self.resolve_git_root() {
                        match git_commit_amend_no_edit(&root, true) {
                            Ok(out) => {
                                self.status_message =
                                    out.lines().next().unwrap_or("Amended (reset author)").into();
                                self.refresh_fugitive_status_buffer(id);
                            }
                            Err(e) => self.status_message = format!("Amend failed: {e}"),
                        }
                    }
                }
                KeyCode::Char('w') => {
                    if let Ok(root) = self.resolve_git_root() {
                        self.open_git_commit_buffer_with_opts(
                            root,
                            CommitOptions {
                                amend: true,
                                only: true,
                                reset_author: true,
                                ..Default::default()
                            },
                        );
                    }
                }
                _ => {}
            },
            FugitivePrefix::Cr => match key.code {
                KeyCode::Char('c') => {
                    if let (Ok(root), Some(hash)) = (self.resolve_git_root(), commit_under_cursor) {
                        match git_revert(&root, &hash, false) {
                            Ok(out) => {
                                self.status_message =
                                    out.lines().next().unwrap_or("Reverted commit").into();
                                self.refresh_fugitive_status_buffer(id);
                            }
                            Err(e) => self.status_message = format!("Revert failed: {e}"),
                        }
                    } else {
                        self.status_message = "No commit under cursor for crc".into();
                    }
                }
                KeyCode::Char('n') => {
                    if let (Ok(root), Some(hash)) = (self.resolve_git_root(), commit_under_cursor) {
                        match git_revert(&root, &hash, true) {
                            Ok(_) => {
                                self.status_message = format!("Reverted {hash} (no commit)");
                                self.refresh_fugitive_status_buffer(id);
                            }
                            Err(e) => self.status_message = format!("Revert failed: {e}"),
                        }
                    } else {
                        self.status_message = "No commit under cursor for crn".into();
                    }
                }
                KeyCode::Char(' ') | KeyCode::Enter => self.populate_ex_cmdline("Git revert "),
                KeyCode::Char('?') => self.show_fugitive_help_section("Revert"),
                _ => {}
            },
            FugitivePrefix::Cm => match key.code {
                KeyCode::Char(' ') | KeyCode::Enter => self.populate_ex_cmdline("Git merge "),
                KeyCode::Char('t') => self.execute_ex_command("Git mergetool").await,
                KeyCode::Char('?') => self.show_fugitive_help_section("Merge"),
                _ => {}
            },
            FugitivePrefix::Cb => match key.code {
                KeyCode::Char(' ') | KeyCode::Enter => self.populate_ex_cmdline("Git branch "),
                KeyCode::Char('?') => self.show_fugitive_help_section("Branch/Checkout"),
                _ => {}
            },
            FugitivePrefix::Co => match key.code {
                KeyCode::Char('o') => {
                    if let (Ok(root), Some(hash)) = (self.resolve_git_root(), commit_under_cursor) {
                        match git_checkout(&root, &hash) {
                            Ok(out) => {
                                self.status_message =
                                    out.lines().next().unwrap_or("Checked out").into();
                                self.refresh_fugitive_status_buffer(id);
                            }
                            Err(e) => self.status_message = format!("Checkout failed: {e}"),
                        }
                    } else {
                        self.status_message = "No commit/ref under cursor for coo".into();
                    }
                }
                KeyCode::Char(' ') | KeyCode::Enter => self.populate_ex_cmdline("Git checkout "),
                KeyCode::Char('?') => self.show_fugitive_help_section("Branch/Checkout"),
                _ => {}
            },
            FugitivePrefix::Cz => {
                let raw_count = self.count.take();
                let stash_idx = match line_info {
                    Some(StatusLineInfo::Stash(ref s)) => s.index,
                    _ => raw_count.unwrap_or(0),
                };
                match key.code {
                    KeyCode::Char('z') => {
                        if let Ok(root) = self.resolve_git_root() {
                            let untracked = raw_count == Some(1);
                            let all = raw_count.is_some_and(|c| c >= 2);
                            match git_stash_push(&root, false, false, untracked, all) {
                                Ok(out) => {
                                    self.status_message =
                                        out.lines().next().unwrap_or("Stashed").into();
                                    self.refresh_fugitive_status_buffer(id);
                                }
                                Err(e) => self.status_message = format!("Stash failed: {e}"),
                            }
                        }
                    }
                    KeyCode::Char('w') => {
                        if let Ok(root) = self.resolve_git_root() {
                            let untracked = raw_count == Some(1);
                            let all = raw_count.is_some_and(|c| c >= 2);
                            match git_stash_push(&root, true, false, untracked, all) {
                                Ok(out) => {
                                    self.status_message =
                                        out.lines().next().unwrap_or("Stashed worktree").into();
                                    self.refresh_fugitive_status_buffer(id);
                                }
                                Err(e) => self.status_message = format!("Stash failed: {e}"),
                            }
                        }
                    }
                    KeyCode::Char('s') => {
                        if let Ok(root) = self.resolve_git_root() {
                            match git_stash_push(&root, false, true, false, false) {
                                Ok(out) => {
                                    self.status_message =
                                        out.lines().next().unwrap_or("Stashed stage").into();
                                    self.refresh_fugitive_status_buffer(id);
                                }
                                Err(e) => self.status_message = format!("Stash --staged failed: {e}"),
                            }
                        }
                    }
                    KeyCode::Char('a') => {
                        if let Ok(root) = self.resolve_git_root() {
                            match git_stash_apply(&root, stash_idx, true) {
                                Ok(out) => {
                                    self.status_message =
                                        out.lines().next().unwrap_or("Applied stash").into();
                                    self.refresh_fugitive_status_buffer(id);
                                }
                                Err(e) => self.status_message = format!("Stash apply failed: {e}"),
                            }
                        }
                    }
                    KeyCode::Char('A') => {
                        if let Ok(root) = self.resolve_git_root() {
                            match git_stash_apply(&root, stash_idx, false) {
                                Ok(out) => {
                                    self.status_message =
                                        out.lines().next().unwrap_or("Applied stash").into();
                                    self.refresh_fugitive_status_buffer(id);
                                }
                                Err(e) => self.status_message = format!("Stash apply failed: {e}"),
                            }
                        }
                    }
                    KeyCode::Char('p') => {
                        if let Ok(root) = self.resolve_git_root() {
                            match git_stash_pop(&root, stash_idx, true) {
                                Ok(out) => {
                                    self.status_message =
                                        out.lines().next().unwrap_or("Popped stash").into();
                                    self.refresh_fugitive_status_buffer(id);
                                }
                                Err(e) => self.status_message = format!("Stash pop failed: {e}"),
                            }
                        }
                    }
                    KeyCode::Char('P') => {
                        if let Ok(root) = self.resolve_git_root() {
                            match git_stash_pop(&root, stash_idx, false) {
                                Ok(out) => {
                                    self.status_message =
                                        out.lines().next().unwrap_or("Popped stash").into();
                                    self.refresh_fugitive_status_buffer(id);
                                }
                                Err(e) => self.status_message = format!("Stash pop failed: {e}"),
                            }
                        }
                    }
                    KeyCode::Char('v') => {
                        if let Ok(root) = self.resolve_git_root() {
                            match git_stash_show(&root, stash_idx) {
                                Ok(out) => {
                                    self.open_git_object_buffer(
                                        root,
                                        format!("stash@{{{stash_idx}}}"),
                                        &out,
                                        true,
                                    );
                                }
                                Err(e) => self.status_message = format!("Stash show failed: {e}"),
                            }
                        }
                    }
                    KeyCode::Char(' ') | KeyCode::Enter => self.populate_ex_cmdline("Git stash "),
                    KeyCode::Char('?') => self.show_fugitive_help_section("Stash"),
                    _ => {}
                }
            }

            // ---------------- Push maps (`p*`) ----------------
            FugitivePrefix::P => match key.code {
                KeyCode::Char('p') | KeyCode::Enter => {
                    self.fugitive_push(id, PushOptions::default());
                }
                KeyCode::Char('u') => {
                    self.fugitive_push(
                        id,
                        PushOptions {
                            set_upstream: true,
                            ..Default::default()
                        },
                    );
                }
                KeyCode::Char('f') => {
                    self.fugitive_push(
                        id,
                        PushOptions {
                            force_with_lease: true,
                            ..Default::default()
                        },
                    );
                }
                KeyCode::Char('F') => {
                    self.fugitive_push(
                        id,
                        PushOptions {
                            force: true,
                            ..Default::default()
                        },
                    );
                }
                KeyCode::Char('t') => {
                    self.fugitive_push(
                        id,
                        PushOptions {
                            tags: true,
                            ..Default::default()
                        },
                    );
                }
                KeyCode::Char(' ') => self.populate_ex_cmdline("Git push "),
                KeyCode::Char('?') => self.show_fugitive_help_section("Push"),
                _ => {}
            },

            // ---------------- Rebase maps (`r*`) ----------------
            FugitivePrefix::R => match key.code {
                KeyCode::Char('r') => {
                    if let Ok(root) = self.resolve_git_root() {
                        match git_rebase_continue(&root) {
                            Ok(out) => {
                                self.status_message =
                                    out.lines().next().unwrap_or("Rebase continued").into();
                                self.refresh_fugitive_status_buffer(id);
                            }
                            Err(e) => self.status_message = format!("Rebase continue failed: {e}"),
                        }
                    }
                }
                KeyCode::Char('s') => {
                    if let Ok(root) = self.resolve_git_root() {
                        match git_rebase_skip(&root) {
                            Ok(out) => {
                                self.status_message =
                                    out.lines().next().unwrap_or("Rebase skipped").into();
                                self.refresh_fugitive_status_buffer(id);
                            }
                            Err(e) => self.status_message = format!("Rebase skip failed: {e}"),
                        }
                    }
                }
                KeyCode::Char('a') => {
                    if let Ok(root) = self.resolve_git_root() {
                        match git_rebase_abort(&root) {
                            Ok(_) => {
                                self.status_message = "Rebase aborted".into();
                                self.refresh_fugitive_status_buffer(id);
                            }
                            Err(e) => self.status_message = format!("Rebase abort failed: {e}"),
                        }
                    }
                }
                KeyCode::Char('e') => {
                    if let Ok(root) = self.resolve_git_root() {
                        if let Some(gdir) = git_dir(&root) {
                            let todo = gdir.join("rebase-merge/git-rebase-todo");
                            if todo.is_file() {
                                let _ = self.open_path(todo).await;
                            } else {
                                self.status_message = "No active rebase todo file".into();
                            }
                        }
                    }
                }
                KeyCode::Char('f') => {
                    if let Ok(root) = self.resolve_git_root() {
                        let up = commit_under_cursor
                            .as_deref()
                            .map(|h| rebase_upstream_for_commit(&root, h))
                            .unwrap_or_else(|| "@{upstream}".into());
                        match git_rebase_autosquash(&root, &up) {
                            Ok(_) => {
                                self.status_message = format!("Autosquash rebase ({up}) complete");
                                self.refresh_fugitive_status_buffer(id);
                            }
                            Err(e) => self.status_message = format!("Autosquash failed: {e}"),
                        }
                    }
                }
                KeyCode::Char('d') | KeyCode::Char('k') | KeyCode::Char('x') => {
                    if let (Ok(root), Some(hash)) = (self.resolve_git_root(), commit_under_cursor) {
                        match git_rebase_drop_commit(&root, &hash) {
                            Ok(_) => {
                                self.status_message = format!("Dropped commit {hash}");
                                self.refresh_fugitive_status_buffer(id);
                            }
                            Err(e) => self.status_message = format!("Drop failed: {e}"),
                        }
                    } else {
                        self.status_message = "No commit under cursor to drop".into();
                    }
                }
                KeyCode::Char('i') => {
                    if let Ok(root) = self.resolve_git_root() {
                        let up = commit_under_cursor
                            .as_deref()
                            .map(|h| rebase_upstream_for_commit(&root, h))
                            .unwrap_or_else(|| "@{upstream}".into());
                        self.populate_ex_cmdline(&format!("Git rebase -i {up}"));
                    }
                }
                KeyCode::Char('u') => self.populate_ex_cmdline("Git rebase -i @{upstream}"),
                KeyCode::Char('p') => self.populate_ex_cmdline("Git rebase -i @{push}"),
                KeyCode::Char('w') => {
                    if let Some(hash) = commit_under_cursor {
                        self.populate_ex_cmdline(&format!("Git rebase -i {hash}^"));
                    }
                }
                KeyCode::Char('m') => {
                    if let Some(hash) = commit_under_cursor {
                        self.populate_ex_cmdline(&format!("Git rebase -i {hash}^"));
                    }
                }
                KeyCode::Char(' ') | KeyCode::Enter => self.populate_ex_cmdline("Git rebase "),
                KeyCode::Char('?') => self.show_fugitive_help_section("Rebase"),
                _ => {}
            },

            // ---------------- Diff maps (`d*`) ----------------
            FugitivePrefix::D => match key.code {
                KeyCode::Char('d')
                | KeyCode::Char('v')
                | KeyCode::Char('s')
                | KeyCode::Char('h')
                | KeyCode::Char('p') => {
                    if let (Ok(root), Some(ref li)) = (self.resolve_git_root(), line_info) {
                        if let Some(e) = li.file_entry() {
                            let full_path = root.join(&e.path);
                            let diff = match e.section {
                                StatusSection::Staged => {
                                    git_diff_staged(&root, Some(&full_path)).unwrap_or_default()
                                }
                                StatusSection::Untracked => std::fs::read_to_string(&full_path)
                                    .map(|c| {
                                        c.lines()
                                            .map(|l| format!("+{l}"))
                                            .collect::<Vec<_>>()
                                            .join("\n")
                                    })
                                    .unwrap_or_default(),
                                _ => git_diff(&root, Some(&full_path)).unwrap_or_default(),
                            };
                            self.open_git_diff_buffer(root, e.path.clone(), &diff);
                        }
                    }
                }
                KeyCode::Char('q') => {
                    if let Some(prev) = self.previous_buffer {
                        self.switch_buffer(prev);
                    }
                }
                KeyCode::Char('?') => self.show_fugitive_help_section("Diff"),
                _ => {}
            },

            // ---------------- `g*` maps in Fugitive buffers ----------------
            FugitivePrefix::G => {
                let raw_count = self.count.take();
                let count = raw_count.unwrap_or(1);
                match key.code {
                    KeyCode::Char('q') => {
                        if !self.window_close() {
                            if let Some(prev) = self.previous_buffer {
                                self.switch_buffer(prev);
                            }
                        }
                    }
                    KeyCode::Char('h') => {
                        self.window_focus(FocusDir::Left);
                    }
                    KeyCode::Char('j') => {
                        self.window_focus(FocusDir::Down);
                    }
                    KeyCode::Char('k') => {
                        self.window_focus(FocusDir::Up);
                    }
                    KeyCode::Char('l') => {
                        self.window_focus(FocusDir::Right);
                    }
                    KeyCode::Char('?') => self.show_fugitive_help_overlay(),
                    KeyCode::Char('O') => {
                        self.fugitive_open_line_info(line_info).await;
                    }
                    KeyCode::Char('u') => {
                        if let Some(target) = self.git_status_views.get(&id).and_then(|(_, info)| {
                            section_first_item_line(
                                info,
                                &[StatusSection::Untracked, StatusSection::Unstaged],
                                count,
                            )
                        }) {
                            self.move_cursor_to_line(id, target);
                        }
                    }
                    KeyCode::Char('U') => {
                        if let Some(target) = self.git_status_views.get(&id).and_then(|(_, info)| {
                            section_first_item_line(
                                info,
                                &[StatusSection::Unstaged, StatusSection::Untracked],
                                count,
                            )
                        }) {
                            self.move_cursor_to_line(id, target);
                        }
                    }
                    KeyCode::Char('s') => {
                        if let Some(target) = self.git_status_views.get(&id).and_then(|(_, info)| {
                            section_first_item_line(info, &[StatusSection::Staged], count)
                        }) {
                            self.move_cursor_to_line(id, target);
                        }
                    }
                    KeyCode::Char('p') => {
                        if let Some(target) = self.git_status_views.get(&id).and_then(|(_, info)| {
                            section_first_item_line(
                                info,
                                &[StatusSection::Unpushed, StatusSection::Recent],
                                count,
                            )
                        }) {
                            self.move_cursor_to_line(id, target);
                        }
                    }
                    KeyCode::Char('P') => {
                        if let Some(target) = self.git_status_views.get(&id).and_then(|(_, info)| {
                            section_first_item_line(info, &[StatusSection::Unpulled], count)
                        }) {
                            self.move_cursor_to_line(id, target);
                        }
                    }
                    KeyCode::Char('r') => {
                        if let Some(target) = self.git_status_views.get(&id).and_then(|(_, info)| {
                            section_first_item_line(
                                info,
                                &[StatusSection::Rebasing, StatusSection::Sequencing],
                                count,
                            )
                        }) {
                            self.move_cursor_to_line(id, target);
                        }
                    }
                    KeyCode::Char('i') => {
                        if let Ok(root) = self.resolve_git_root() {
                            let target = git_exclude_path(&root, raw_count.is_some());
                            let _ = self.open_path(target).await;
                        }
                    }
                    KeyCode::Char('I') => {
                        if let (Ok(root), Some(ref li)) = (self.resolve_git_root(), line_info) {
                            if let Some(e) = li.file_entry() {
                                match append_to_exclude(&root, &e.path, raw_count.is_some()) {
                                    Ok(p) => {
                                        self.status_message =
                                            format!("Added {} to {}", e.path, p.display());
                                        self.refresh_fugitive_status_buffer(id);
                                    }
                                    Err(err) => self.status_message = format!("Exclude failed: {err}"),
                                }
                            }
                        }
                    }
                    KeyCode::Char('g') => {
                        self.move_cursor_to_line(id, count.saturating_sub(1));
                    }
                    _ => {}
                }
            }

            // ---------------- `[` and `]` navigation maps ----------------
            FugitivePrefix::BracketPrev => {
                let count = self.take_count();
                match key.code {
                    KeyCode::Char('c') => self.fugitive_prev_hunk_auto_expand(id, line),
                    KeyCode::Char('/') | KeyCode::Char('m') => {
                        if let Some(target) = self
                            .git_status_views
                            .get(&id)
                            .and_then(|(_, info)| prev_file_line(info, line, count))
                        {
                            self.move_cursor_to_line(id, target);
                        }
                    }
                    KeyCode::Char('[') => {
                        if let Some(target) = self
                            .git_status_views
                            .get(&id)
                            .and_then(|(_, info)| prev_section_line(info, line, count))
                        {
                            self.move_cursor_to_line(id, target);
                        }
                    }
                    _ => {}
                }
            }
            FugitivePrefix::BracketNext => {
                let count = self.take_count();
                match key.code {
                    KeyCode::Char('c') => self.fugitive_next_hunk_auto_expand(id, line),
                    KeyCode::Char('/') | KeyCode::Char('m') => {
                        if let Some(target) = self
                            .git_status_views
                            .get(&id)
                            .and_then(|(_, info)| next_file_line(info, line, count))
                        {
                            self.move_cursor_to_line(id, target);
                        }
                    }
                    KeyCode::Char(']') => {
                        if let Some(target) = self
                            .git_status_views
                            .get(&id)
                            .and_then(|(_, info)| next_section_line(info, line, count))
                        {
                            self.move_cursor_to_line(id, target);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    // =========================================================================
    // Other Fugitive buffer keymaps (GitBlame, GitLog, GitObject, GitDiff, GitGrep)
    // =========================================================================

    pub(crate) async fn handle_fugitive_aux_normal_key(&mut self, key: KeyEvent) -> bool {
        if key.modifiers.contains(KeyModifiers::ALT) {
            return false;
        }
        let id = self.active_buffer;
        let kind = self.active().kind.clone();
        let line = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head)
            .0;

        match kind {
            BufferKind::GitBlame {
                path,
                repo_root,
                rev: _,
            } => {
                let line_text = self.active().rope.line(line).to_string();
                let hash = extract_blame_hash(&line_text);
                match key.code {
                    KeyCode::Enter | KeyCode::Char('o') | KeyCode::Char('O') => {
                        if let Some(h) = hash {
                            if let Ok(out) = git_show(&repo_root, &h) {
                                self.open_git_object_buffer(repo_root, h, &out, true);
                            }
                        }
                        true
                    }
                    KeyCode::Char('-') | KeyCode::Char('s') | KeyCode::Char('u') => {
                        if let Some(h) = hash {
                            self.open_git_blame_buffer(repo_root, path, Some(h), &[]);
                        }
                        true
                    }
                    KeyCode::Char('~') => {
                        let count = self.take_count();
                        if let Some(h) = hash {
                            let target = format!("{h}~{count}");
                            self.open_git_blame_buffer(repo_root, path, Some(target), &[]);
                        }
                        true
                    }
                    KeyCode::Char('P') => {
                        let count = self.take_count();
                        if let Some(h) = hash {
                            let target = format!("{h}^{count}");
                            self.open_git_blame_buffer(repo_root, path, Some(target), &[]);
                        }
                        true
                    }
                    KeyCode::Char('c') => {
                        self.pending = Pending::FugitivePrefix(FugitivePrefix::C);
                        true
                    }
                    KeyCode::Char('r') => {
                        self.pending = Pending::FugitivePrefix(FugitivePrefix::R);
                        true
                    }
                    KeyCode::Char('g') => {
                        self.pending = Pending::FugitivePrefix(FugitivePrefix::G);
                        true
                    }
                    KeyCode::Char('.') => {
                        if let Some(h) = hash {
                            self.populate_ex_cmdline(&format!("Git  {h}"));
                        }
                        true
                    }
                    KeyCode::Char('q') => {
                        if let Some(prev) = self.previous_buffer {
                            self.switch_buffer(prev);
                        }
                        true
                    }
                    _ => false,
                }
            }
            BufferKind::GitLog { repo_root } | BufferKind::GitObject { repo_root, .. } => {
                match key.code {
                    KeyCode::Enter | KeyCode::Char('o') => {
                        if let Some(hash) = self.commit_hash_under_cursor(id, line) {
                            if let Ok(out) = git_show(&repo_root, &hash) {
                                self.open_git_object_buffer(repo_root, hash, &out, true);
                            }
                        }
                        true
                    }
                    KeyCode::Char('c') => {
                        self.pending = Pending::FugitivePrefix(FugitivePrefix::C);
                        true
                    }
                    KeyCode::Char('r') => {
                        self.pending = Pending::FugitivePrefix(FugitivePrefix::R);
                        true
                    }
                    KeyCode::Char('g') => {
                        self.pending = Pending::FugitivePrefix(FugitivePrefix::G);
                        true
                    }
                    KeyCode::Char('q') => {
                        if let Some(prev) = self.previous_buffer {
                            self.switch_buffer(prev);
                        }
                        true
                    }
                    _ => false,
                }
            }
            BufferKind::GitDiff { .. } => match key.code {
                KeyCode::Char('q') => {
                    if let Some(prev) = self.previous_buffer {
                        self.switch_buffer(prev);
                    }
                    true
                }
                KeyCode::Char('g') => {
                    self.pending = Pending::FugitivePrefix(FugitivePrefix::G);
                    true
                }
                _ => false,
            },
            BufferKind::GitGrep { repo_root, .. } => match key.code {
                KeyCode::Enter | KeyCode::Char('o') => {
                    let line_text = self.active().rope.line(line).to_string();
                    if let Some((file_part, rest)) = line_text.split_once(':') {
                        let line_num = rest
                            .split_once(':')
                            .and_then(|(n, _)| n.parse::<usize>().ok())
                            .unwrap_or(1)
                            .saturating_sub(1);
                        let target_path = repo_root.join(file_part);
                        if let Ok(opened) = self.open_path(target_path).await {
                            self.move_cursor_to_line(opened, line_num);
                        }
                    }
                    true
                }
                KeyCode::Char('q') => {
                    if let Some(prev) = self.previous_buffer {
                        self.switch_buffer(prev);
                    }
                    true
                }
                _ => false,
            },
            _ => false,
        }
    }

    // =========================================================================
    // Ex commands (`:Git`, `:G`, `:Gedit`, `:Gwrite`, `:Gread`, `:GMove`, `:GBrowse`, etc.)
    // =========================================================================

    pub(crate) async fn execute_fugitive_ex_command(&mut self, cmd: &str, arg: &str) -> bool {
        let (base_cmd, bang) = match cmd.strip_suffix('!') {
            Some(c) => (c, true),
            None => (cmd, false),
        };

        match base_cmd {
            "Git" | "G" => {
                self.execute_git_subcommand(arg, bang).await;
                true
            }
            "Gstatus" => {
                if let Err(e) = self.open_git_status() {
                    self.status_message = format!("Git error: {e}");
                }
                true
            }
            "Gwrite" | "Gw" | "Gwq" => {
                self.save_active_buffer(None).await;
                if let (Ok(root), Some(path)) = (
                    self.resolve_git_root(),
                    self.active().kind.file_path().map(PathBuf::from),
                ) {
                    let target = if arg.is_empty() {
                        path
                    } else {
                        root.join(arg)
                    };
                    match git_write(&root, &target) {
                        Ok(_) => {
                            self.reload_git_base_and_signs(self.active_buffer);
                            self.status_message = format!("Gwrite: staged {}", target.display());
                            if base_cmd == "Gwq" {
                                if let Some(prev) = self.previous_buffer {
                                    self.switch_buffer(prev);
                                }
                            }
                        }
                        Err(e) => self.status_message = format!("Gwrite error: {e}"),
                    }
                }
                true
            }
            "Gread" | "Gr" => {
                if let Ok(root) = self.resolve_git_root() {
                    let current_file = self.active().kind.file_path().map(PathBuf::from);
                    let res = if arg.is_empty() {
                        match current_file.as_deref() {
                            Some(p) => git_read(&root, p),
                            None => Err(anyhow::anyhow!("No file in current buffer")),
                        }
                    } else {
                        resolve_fugitive_object(&root, arg, current_file.as_deref()).map(|o| match o {
                            ResolvedFugitiveObject::GitObject { content, .. } => content,
                            ResolvedFugitiveObject::WorktreeFile(p) => {
                                std::fs::read_to_string(p).unwrap_or_default()
                            }
                            ResolvedFugitiveObject::Status => String::new(),
                        })
                    };
                    match res {
                        Ok(orig) => {
                            let tx = vee_format::diff_to_transaction(&self.active().text(), &orig);
                            self.apply_tx(tx, "Gread", Assoc::Before);
                            self.status_message = "Gread: restored content".into();
                        }
                        Err(e) => self.status_message = format!("Gread error: {e}"),
                    }
                }
                true
            }
            "Gedit" | "Ge" | "Gsplit" | "Gvsplit" | "Gtabedit" | "Gpedit" | "Gdrop" => {
                if let Ok(root) = self.resolve_git_root() {
                    let current_file = self.active().kind.file_path().map(PathBuf::from);
                    match resolve_fugitive_object(&root, arg, current_file.as_deref()) {
                        Ok(ResolvedFugitiveObject::Status) => {
                            let _ = self.open_git_status();
                        }
                        Ok(ResolvedFugitiveObject::WorktreeFile(p)) => {
                            let _ = self.open_path(p).await;
                        }
                        Ok(ResolvedFugitiveObject::GitObject {
                            spec,
                            content,
                            is_diff_or_commit,
                            ..
                        }) => {
                            self.open_git_object_buffer(root, spec, &content, is_diff_or_commit);
                        }
                        Err(e) => self.status_message = format!("Gedit error: {e}"),
                    }
                }
                true
            }
            "GMove" | "Gmove" => {
                if !arg.is_empty() {
                    if let (Ok(root), Some(path)) = (
                        self.resolve_git_root(),
                        self.active().kind.file_path().map(PathBuf::from),
                    ) {
                        let dst = root.join(arg);
                        match git_move_force(&root, &path, &dst, bang) {
                            Ok(_) => {
                                self.active_mut().kind = BufferKind::File(dst);
                                self.status_message = format!("GMove -> {arg}");
                            }
                            Err(e) => self.status_message = format!("GMove error: {e}"),
                        }
                    }
                }
                true
            }
            "GRename" | "Grename" => {
                if !arg.is_empty() {
                    if let (Ok(root), Some(path)) = (
                        self.resolve_git_root(),
                        self.active().kind.file_path().map(PathBuf::from),
                    ) {
                        let dst = path
                            .parent()
                            .unwrap_or(Path::new(&root))
                            .join(arg);
                        match git_move_force(&root, &path, &dst, bang) {
                            Ok(_) => {
                                self.active_mut().kind = BufferKind::File(dst.clone());
                                self.status_message = format!("GRename -> {}", dst.display());
                            }
                            Err(e) => self.status_message = format!("GRename error: {e}"),
                        }
                    }
                }
                true
            }
            "GDelete" | "Gdelete" | "GRemove" | "Gremove" | "GUnlink" => {
                if let (Ok(root), Some(path)) = (
                    self.resolve_git_root(),
                    self.active().kind.file_path().map(PathBuf::from),
                ) {
                    match git_delete_opts(&root, &path, bang || base_cmd == "GDelete", false) {
                        Ok(_) => {
                            self.status_message = format!("{base_cmd}: removed {}", path.display());
                            if matches!(base_cmd, "GDelete" | "Gdelete") {
                                if let Some(prev) = self.previous_buffer {
                                    self.switch_buffer(prev);
                                }
                            }
                        }
                        Err(e) => self.status_message = format!("{base_cmd} error: {e}"),
                    }
                }
                true
            }
            "Gblame" => {
                if let (Ok(root), Some(path)) = (
                    self.resolve_git_root(),
                    self.active().kind.file_path().map(PathBuf::from),
                ) {
                    let flags: Vec<&str> = arg.split_whitespace().collect();
                    self.open_git_blame_buffer(root, path, None, &flags);
                }
                true
            }
            "Gclog" | "Gllog" | "Glog" => {
                if let Ok(root) = self.resolve_git_root() {
                    let args: Vec<&str> = arg.split_whitespace().collect();
                    self.open_git_log_buffer(root, &args);
                }
                true
            }
            "Ggrep" | "Glgrep" => {
                if let Ok(root) = self.resolve_git_root() {
                    let args: Vec<&str> = arg.split_whitespace().collect();
                    if args.is_empty() {
                        self.status_message = "Usage: :Ggrep <pattern>".into();
                    } else {
                        self.open_git_grep_buffer(root, &args);
                    }
                }
                true
            }
            "Gdiff" | "Gdiffsplit" | "Gvdiffsplit" | "Gvdiff" | "Ghdiffsplit" | "Gsdiff" => {
                if let Ok(root) = self.resolve_git_root() {
                    let path = self.active().kind.file_path().map(PathBuf::from);
                    let diff_res = if arg.is_empty() {
                        git_diff(&root, path.as_deref())
                    } else {
                        git_diff_against(&root, arg, path.as_deref())
                    };
                    match diff_res {
                        Ok(out) => {
                            let title = path
                                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                                .unwrap_or_else(|| "repo".into());
                            self.open_git_diff_buffer(root, title, &out);
                        }
                        Err(e) => self.status_message = format!("Gdiff error: {e}"),
                    }
                }
                true
            }
            "Gcd" | "Glcd" => {
                if let Ok(root) = self.resolve_git_root() {
                    let target = if arg.is_empty() { root } else { root.join(arg) };
                    if target.is_dir() {
                        self.workspace_root = target.clone();
                        self.status_message = format!("cd {}", target.display());
                    } else {
                        self.status_message = format!("Not a directory: {}", target.display());
                    }
                }
                true
            }
            "GBrowse" | "Gbrowse" => {
                if let Ok(root) = self.resolve_git_root() {
                    let path = self.active().kind.file_path().map(PathBuf::from);
                    let line_1based = Some(
                        self.active()
                            .cursor_line_col(self.active().cursors.primary().head)
                            .0
                            + 1,
                    );
                    let remote_override = arg.strip_prefix('@');
                    match build_browse_url(&root, path.as_deref(), line_1based, remote_override) {
                        Ok(url) => {
                            if bang {
                                self.registers
                                    .set_yank(None, RegisterContent::charwise(url.clone()));
                                self.status_message = format!("Copied URL: {url}");
                            } else {
                                let opener = if cfg!(target_os = "macos") {
                                    "open"
                                } else {
                                    "xdg-open"
                                };
                                let _ = std::process::Command::new(opener).arg(&url).spawn();
                                self.status_message = format!("GBrowse: {url}");
                            }
                        }
                        Err(e) => self.status_message = format!("GBrowse error: {e}"),
                    }
                }
                true
            }
            // Legacy deprecated aliases from `doc/fugitive.txt`
            "Gcommit" => {
                self.execute_git_subcommand(&format!("commit {arg}"), bang).await;
                true
            }
            "Gpush" => {
                self.execute_git_subcommand(&format!("push {arg}"), bang).await;
                true
            }
            "Gpull" => {
                self.execute_git_subcommand(&format!("pull {arg}"), bang).await;
                true
            }
            "Gfetch" => {
                self.execute_git_subcommand(&format!("fetch {arg}"), bang).await;
                true
            }
            "Gmerge" => {
                self.execute_git_subcommand(&format!("merge {arg}"), bang).await;
                true
            }
            "Grebase" => {
                self.execute_git_subcommand(&format!("rebase {arg}"), bang).await;
                true
            }
            "Grevert" => {
                self.execute_git_subcommand(&format!("revert {arg}"), bang).await;
                true
            }
            _ => false,
        }
    }

    async fn execute_git_subcommand(&mut self, arg: &str, _bang: bool) {
        let trimmed = arg.trim();
        if trimmed.is_empty() {
            if let Err(e) = self.open_git_status() {
                self.status_message = format!("Git error: {e}");
            }
            return;
        }

        let Ok(root) = self.resolve_git_root() else {
            self.status_message = "Not inside a git repository".into();
            return;
        };

        let mut owned_tokens = split_shell_args(trimmed);
        let mut paginate = false;
        // Strip fugitive `--paginate` / `-p` / `++curwin` leading flags
        while let Some(first) = owned_tokens.first().map(String::as_str) {
            if matches!(first, "--paginate" | "-p" | "++curwin") {
                if matches!(first, "--paginate" | "-p") {
                    paginate = true;
                }
                owned_tokens.remove(0);
            } else {
                break;
            }
        }
        let tokens: Vec<&str> = owned_tokens.iter().map(String::as_str).collect();
        let Some(&subcmd) = tokens.first() else {
            let _ = self.open_git_status();
            return;
        };
        let rest = &tokens[1..];

        match subcmd {
            "status" if rest.is_empty() => {
                let _ = self.open_git_status();
            }
            "blame" => {
                let file_arg = rest.iter().rfind(|a| !a.starts_with('-')).copied();
                let target = file_arg
                    .map(|f| root.join(f))
                    .or_else(|| self.active().kind.file_path().map(PathBuf::from));
                let flags: Vec<&str> = rest
                    .iter()
                    .copied()
                    .filter(|a| a.starts_with('-'))
                    .collect();
                if let Some(p) = target {
                    self.open_git_blame_buffer(root, p, None, &flags);
                } else {
                    self.status_message = "Git blame: no file specified".into();
                }
            }
            "commit" => {
                // If `-m` or `--no-edit` or `--fixup=` is passed, run directly; otherwise open commit buffer
                let has_direct_flag = rest.iter().any(|a| {
                    *a == "-m"
                        || a.starts_with("-m")
                        || *a == "--message"
                        || *a == "--no-edit"
                        || a.starts_with("--fixup=")
                });
                if has_direct_flag {
                    match run_git(&root, &tokens) {
                        Ok(out) => {
                            self.status_message =
                                out.lines().next().unwrap_or("Committed").into();
                            if matches!(self.active().kind, BufferKind::GitStatus(_)) {
                                self.refresh_fugitive_status_buffer(self.active_buffer);
                            }
                        }
                        Err(e) => self.status_message = format!("{e}"),
                    }
                } else {
                    let opts = CommitOptions {
                        amend: rest.contains(&"--amend"),
                        verbose: rest.contains(&"-v") || rest.contains(&"--verbose"),
                        only: rest.contains(&"--only"),
                        reset_author: rest.contains(&"--reset-author"),
                        ..Default::default()
                    };
                    self.open_git_commit_buffer_with_opts(root, opts);
                }
            }
            "diff" | "difftool" => {
                let mut diff_args = vec!["diff"];
                diff_args.extend_from_slice(rest);
                match run_git(&root, &diff_args) {
                    Ok(out) => self.open_git_diff_buffer(root, rest.join(" "), &out),
                    Err(e) => self.status_message = format!("{e}"),
                }
            }
            "show" => match run_git(&root, &tokens) {
                Ok(out) => {
                    let spec = rest.first().copied().unwrap_or("HEAD").to_string();
                    self.open_git_object_buffer(root, spec, &out, true);
                }
                Err(e) => self.status_message = format!("{e}"),
            },
            "log" => {
                self.open_git_log_buffer(root, rest);
            }
            "grep" => {
                self.open_git_grep_buffer(root, rest);
            }
            "push" => {
                let args: Vec<String> = tokens.iter().map(|s| (*s).to_string()).collect();
                let label = if rest.is_empty() {
                    "Pushing...".to_string()
                } else {
                    format!("Pushing {}...", rest.join(" "))
                };
                self.spawn_git_push_args(root, args, label);
            }
            _ => match run_git_with_env(&root, &tokens, &[("GIT_TERMINAL_PROMPT", "0")]) {
                Ok(out) => {
                    self.git_branch = vee_git::current_branch(&root);
                    self.invalidate_git_completion_caches();
                    // Refresh all open Fugitive status buffers for this repo
                    let status_ids: Vec<BufferId> = self
                        .buffers
                        .iter()
                        .filter_map(|(&bid, b)| {
                            matches!(&b.kind, BufferKind::GitStatus(r) if r == &root)
                                .then_some(bid)
                        })
                        .collect();
                    for sid in status_ids {
                        self.refresh_fugitive_status_buffer(sid);
                    }
                    let line_count = out.lines().count();
                    if out.trim().is_empty() {
                        self.status_message = format!("git {trimmed}: ok");
                    } else if !paginate && line_count <= 2 {
                        self.status_message = out.lines().next().unwrap_or("ok").to_string();
                    } else {
                        let is_diff = out.contains("diff --git ") || out.contains("@@ ");
                        self.open_git_object_buffer(root, format!("git {trimmed}"), &out, is_diff);
                    }
                }
                Err(e) => self.status_message = format!("{e}"),
            },
        }
    }

    // =========================================================================
    // Internal helpers for status actions & help overlay
    // =========================================================================

    fn spawn_git_push_args(&mut self, root: PathBuf, args: Vec<String>, label: String) {
        if self.git_push_in_flight.is_some() {
            self.status_message = "Git push already in progress...".into();
            return;
        }
        self.git_push_in_flight = Some(GitPushState {
            repo_root: root.clone(),
            started_at: std::time::Instant::now(),
            label: label.clone(),
        });
        self.status_message = label;
        let tx = self.git_push_tx.clone();
        std::thread::spawn(move || {
            let refs: Vec<&str> = args.iter().map(String::as_str).collect();
            let outcome = run_git_with_env(&root, &refs, &[("GIT_TERMINAL_PROMPT", "0")])
                .map_err(|e| e.to_string());
            let _ = tx.send(GitPushResult {
                repo_root: root,
                outcome,
            });
        });
    }

    fn fugitive_push(&mut self, _id: BufferId, opts: PushOptions) {
        let Ok(root) = self.resolve_git_root() else {
            self.status_message = "Not inside a git repository".into();
            return;
        };
        if self.git_push_in_flight.is_some() {
            self.status_message = "Git push already in progress...".into();
            return;
        }
        let label = if opts.force_with_lease {
            "Pushing (--force-with-lease)...".to_string()
        } else if opts.force {
            "Pushing (--force)...".to_string()
        } else if opts.set_upstream {
            "Pushing (-u)...".to_string()
        } else if opts.tags {
            "Pushing (--tags)...".to_string()
        } else {
            "Pushing...".to_string()
        };
        self.git_push_in_flight = Some(GitPushState {
            repo_root: root.clone(),
            started_at: std::time::Instant::now(),
            label: label.clone(),
        });
        self.status_message = label;
        let tx = self.git_push_tx.clone();
        std::thread::spawn(move || {
            let outcome = git_push(&root, &opts).map_err(|e| e.to_string());
            let _ = tx.send(GitPushResult {
                repo_root: root,
                outcome,
            });
        });
    }

    fn fugitive_stage_at_line(&mut self, id: BufferId, line_info: Option<StatusLineInfo>) {
        let Some(li) = line_info else { return };
        match li {
            StatusLineInfo::SectionHeading { section, .. } => {
                if let Some((view, _)) = self.git_status_views.get_mut(&id) {
                    if let Ok(()) = view.stage_section(section) {
                        self.rerender_fugitive_status_buffer(id, None);
                        self.status_message = format!("Staged section {section:?}");
                    }
                }
            }
            StatusLineInfo::DiffHunkHeader { entry, patch, .. }
            | StatusLineInfo::DiffLine { entry, patch, .. } => {
                if entry.section != StatusSection::Staged {
                    if let Some((view, _)) = self.git_status_views.get_mut(&id) {
                        match view.stage_hunk_patch(&entry, &patch) {
                            Ok(()) => {
                                self.rerender_fugitive_status_buffer(id, None);
                                self.status_message = format!("Staged hunk in {}", entry.path);
                            }
                            Err(e) => self.status_message = format!("Stage hunk failed: {e}"),
                        }
                    }
                }
            }
            StatusLineInfo::File(e) => {
                if let Some((view, _)) = self.git_status_views.get_mut(&id) {
                    if let Ok(()) = view.stage_entry(&e) {
                        self.rerender_fugitive_status_buffer(id, None);
                        self.status_message = format!("Staged {}", e.path);
                    }
                }
            }
            _ => {}
        }
    }

    fn fugitive_unstage_at_line(&mut self, id: BufferId, line_info: Option<StatusLineInfo>) {
        let Some(li) = line_info else { return };
        match li {
            StatusLineInfo::SectionHeading { section, .. } => {
                if let Some((view, _)) = self.git_status_views.get_mut(&id) {
                    if let Ok(()) = view.unstage_section(section) {
                        self.rerender_fugitive_status_buffer(id, None);
                        self.status_message = "Unstaged all staged files".into();
                    }
                }
            }
            StatusLineInfo::DiffHunkHeader { entry, patch, .. }
            | StatusLineInfo::DiffLine { entry, patch, .. } => {
                if entry.section == StatusSection::Staged {
                    if let Some((view, _)) = self.git_status_views.get_mut(&id) {
                        match view.unstage_hunk_patch(&entry, &patch) {
                            Ok(()) => {
                                self.rerender_fugitive_status_buffer(id, None);
                                self.status_message = format!("Unstaged hunk in {}", entry.path);
                            }
                            Err(e) => self.status_message = format!("Unstage hunk failed: {e}"),
                        }
                    }
                }
            }
            StatusLineInfo::File(e) => {
                if let Some((view, _)) = self.git_status_views.get_mut(&id) {
                    if let Ok(()) = view.unstage_entry(&e) {
                        self.rerender_fugitive_status_buffer(id, None);
                        self.status_message = format!("Unstaged {}", e.path);
                    }
                }
            }
            _ => {}
        }
    }

    fn fugitive_toggle_stage_at_line(&mut self, id: BufferId, line_info: Option<StatusLineInfo>) {
        let Some(li) = line_info else { return };
        match li {
            StatusLineInfo::SectionHeading { section, .. } => match section {
                StatusSection::Staged => self.fugitive_unstage_at_line(id, Some(li)),
                StatusSection::Untracked | StatusSection::Unstaged => {
                    self.fugitive_stage_at_line(id, Some(li))
                }
                _ => {}
            },
            StatusLineInfo::DiffHunkHeader { ref entry, .. }
            | StatusLineInfo::DiffLine { ref entry, .. } => {
                if entry.section == StatusSection::Staged {
                    self.fugitive_unstage_at_line(id, Some(li));
                } else {
                    self.fugitive_stage_at_line(id, Some(li));
                }
            }
            StatusLineInfo::File(e) => {
                if let Some((view, _)) = self.git_status_views.get_mut(&id) {
                    if let Ok(()) = view.toggle_stage(&e) {
                        self.rerender_fugitive_status_buffer(id, None);
                    }
                }
            }
            _ => {}
        }
    }

    fn fugitive_discard_at_line(
        &mut self,
        id: BufferId,
        line_info: Option<StatusLineInfo>,
        raw_count: Option<usize>,
    ) {
        let Some(li) = line_info else { return };
        match li {
            StatusLineInfo::DiffHunkHeader { entry, patch, .. }
            | StatusLineInfo::DiffLine { entry, patch, .. } => {
                if let Some((view, _)) = self.git_status_views.get_mut(&id) {
                    match view.discard_hunk_patch(&entry, &patch) {
                        Ok(()) => {
                            self.rerender_fugitive_status_buffer(id, None);
                            self.status_message = format!("Discarded hunk in {}", entry.path);
                        }
                        Err(e) => self.status_message = format!("Discard hunk failed: {e}"),
                    }
                }
            }
            StatusLineInfo::File(e) => {
                if let Some((view, _)) = self.git_status_views.get_mut(&id) {
                    match view.discard_entry_with_count(&e, raw_count) {
                        Ok(()) => {
                            self.rerender_fugitive_status_buffer(id, None);
                            self.status_message = format!("Discarded {}", e.path);
                        }
                        Err(err) => self.status_message = format!("Discard failed: {err}"),
                    }
                }
            }
            _ => {}
        }
    }

    fn fugitive_inline_diff_at_line(
        &mut self,
        id: BufferId,
        line_info: Option<StatusLineInfo>,
        mode: Option<bool>,
    ) {
        let Some(li) = line_info else { return };
        match li {
            StatusLineInfo::SectionHeading { section, .. } => {
                if let Some((view, _)) = self.git_status_views.get_mut(&id) {
                    view.toggle_section_diffs(section, mode);
                }
                self.rerender_fugitive_status_buffer(id, None);
            }
            _ => {
                if let Some(e) = li.file_entry() {
                    if let Some((view, _)) = self.git_status_views.get_mut(&id) {
                        match mode {
                            Some(true) => view.expand_inline_diff(e),
                            Some(false) => view.collapse_inline_diff(e),
                            None => view.toggle_inline_diff(e),
                        }
                    }
                    self.rerender_fugitive_status_buffer(id, None);
                }
            }
        }
    }

    /// Focuses the window below the Fugitive status split so opening a file replaces that
    /// window's buffer instead of replacing Fugitive or creating a new split.
    fn focus_window_below_fugitive(&mut self) {
        if !matches!(self.active().kind, BufferKind::GitStatus(_)) {
            return;
        }
        if self.windows.window_count() <= 1 {
            return;
        }
        let cur_win = self.windows.active;
        let (w, h) = self.last_surface_size;
        let area = vee_ui::Rect {
            x: 0,
            y: 0,
            width: w.max(80),
            height: h.max(24),
        };
        if self.windows.focus_direction(FocusDir::Down, area) && self.windows.active != cur_win {
            self.sync_active_buffer_from_window();
            return;
        }
        let fallback = self.windows.leaf_order().into_iter().find(|&wid| {
            wid != cur_win
                && self
                    .windows
                    .windows
                    .get(&wid)
                    .and_then(|w| self.buffers.get(&w.buffer))
                    .is_some_and(|b| {
                        !matches!(b.kind, BufferKind::GitStatus(_) | BufferKind::UndoTree { .. })
                    })
        });
        if let Some(wid) = fallback {
            self.windows.active = wid;
            self.sync_active_buffer_from_window();
        }
    }

    async fn fugitive_open_line_info(&mut self, line_info: Option<StatusLineInfo>) {
        let Some(li) = line_info else { return };
        let Ok(root) = self.resolve_git_root() else {
            return;
        };
        match li {
            StatusLineInfo::File(e)
            | StatusLineInfo::DiffHunkHeader { entry: e, .. }
            | StatusLineInfo::DiffLine { entry: e, .. } => {
                self.focus_window_below_fugitive();
                let _ = self.open_path(root.join(&e.path)).await;
            }
            StatusLineInfo::Commit(c) => {
                if let Ok(out) = git_show(&root, &c.hash) {
                    self.focus_window_below_fugitive();
                    self.open_git_object_buffer(root, c.hash, &out, true);
                }
            }
            StatusLineInfo::Stash(s) => {
                if let Ok(out) = git_stash_show(&root, s.index) {
                    self.focus_window_below_fugitive();
                    self.open_git_object_buffer(root, s.reference, &out, true);
                }
            }
            _ => {}
        }
    }

    fn fugitive_next_hunk_auto_expand(&mut self, id: BufferId, cur_line: usize) {
        // First check if there's an already-expanded hunk after cur_line
        let next_hunk = self.git_status_views.get(&id).and_then(|(_, info)| {
            info.iter()
                .enumerate()
                .skip(cur_line + 1)
                .find_map(|(i, li)| matches!(li, StatusLineInfo::DiffHunkHeader { .. }).then_some(i))
        });
        if let Some(h) = next_hunk {
            self.move_cursor_to_line(id, h);
            return;
        }
        // Otherwise expand next file and jump to its first hunk (or the file line)
        let next_file = self.git_status_views.get(&id).and_then(|(_, info)| {
            info.iter().enumerate().skip(cur_line + 1).find_map(|(i, li)| {
                if let StatusLineInfo::File(e) = li {
                    Some((i, e.clone()))
                } else {
                    None
                }
            })
        });
        if let Some((f_idx, entry)) = next_file {
            if let Some((view, _)) = self.git_status_views.get_mut(&id) {
                view.expand_inline_diff(&entry);
            }
            self.rerender_fugitive_status_buffer(id, Some(f_idx + 1));
        }
    }

    fn fugitive_prev_hunk_auto_expand(&mut self, id: BufferId, cur_line: usize) {
        let prev_hunk = self.git_status_views.get(&id).and_then(|(_, info)| {
            (0..cur_line)
                .rev()
                .find(|&i| matches!(info[i], StatusLineInfo::DiffHunkHeader { .. }))
        });
        if let Some(h) = prev_hunk {
            self.move_cursor_to_line(id, h);
            return;
        }
        if let Some(f_idx) = self
            .git_status_views
            .get(&id)
            .and_then(|(_, info)| prev_file_line(info, cur_line, 1))
        {
            self.move_cursor_to_line(id, f_idx);
        }
    }

    fn commit_hash_under_cursor(&self, id: BufferId, line: usize) -> Option<String> {
        let buf = self.buffers.get(&id)?;
        match &buf.kind {
            BufferKind::GitStatus(_) => self
                .git_status_views
                .get(&id)
                .and_then(|(_, info)| info.get(line))
                .and_then(|li| li.commit_hash())
                .map(String::from),
            BufferKind::GitBlame { .. } => {
                let text = buf.rope.line(line).to_string();
                extract_blame_hash(&text)
            }
            BufferKind::GitLog { .. } | BufferKind::GitObject { .. } => {
                let text = buf.rope.line(line).to_string();
                let trimmed = text.trim();
                let candidate = if let Some(rest) = trimmed.strip_prefix("commit ") {
                    rest.split_whitespace().next()
                } else {
                    trimmed.split_whitespace().next()
                }?;
                if candidate.len() >= 6 && candidate.bytes().all(|b| b.is_ascii_hexdigit()) {
                    Some(candidate.to_string())
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn show_fugitive_help_section(&mut self, section: &str) {
        let lines: Vec<String> = match section {
            "Commit" => vec![
                "cc / cvc   Commit (cvc: verbose with diff)".into(),
                "ca / cva   Amend last commit & edit message".into(),
                "ce / cw    Amend --no-edit / Reword (--amend --only)".into(),
                "cRa/cRe/cRw Amend with --reset-author".into(),
                "cf / cF    Fixup commit under cursor (cF: +autosquash)".into(),
                "cs / cS    Squash commit under cursor (cS: +autosquash)".into(),
                "cn / cW    Squash + edit / Reword commit under cursor".into(),
                "c<Space>   Populate :Git commit ".into(),
            ],
            "Revert" => vec![
                "crc        Revert commit under cursor".into(),
                "crn        Revert commit without committing".into(),
                "cr<Space>  Populate :Git revert ".into(),
            ],
            "Merge" => vec![
                "cm<Space>  Populate :Git merge ".into(),
                "cmt        Run :Git mergetool".into(),
            ],
            "Branch/Checkout" => vec![
                "coo        Checkout commit/ref under cursor".into(),
                "co<Space>  Populate :Git checkout ".into(),
                "cb<Space>  Populate :Git branch ".into(),
            ],
            "Stash" => vec![
                "czz / czw  Push stash (czw: --keep-index; 1=untracked, 2=all)".into(),
                "czs        Push stash of staged changes (--staged)".into(),
                "cza / czA  Apply stash (cza: --index)".into(),
                "czp / czP  Pop stash (czp: --index)".into(),
                "czv        Show stash diff".into(),
                "cz<Space>  Populate :Git stash ".into(),
            ],
            "Push" => vec![
                "pp / p<CR> Push current branch (git push)".into(),
                "pu         Push & set upstream (git push -u <remote> <branch>)".into(),
                "pf         Force push safely (--force-with-lease)".into(),
                "pF         Force push (--force)".into(),
                "pt         Push tags (--tags)".into(),
                "p<Space>   Populate :Git push ".into(),
            ],
            "Rebase" => vec![
                "ri / ru/rp Interactive rebase (cursor / @{upstream} / @{push})".into(),
                "rf         Autosquash rebase".into(),
                "rr/rs/ra   Rebase --continue / --skip / --abort".into(),
                "re         Edit rebase todo file".into(),
                "rd/rw/rm   Drop / Reword / Edit commit under cursor".into(),
                "r<Space>   Populate :Git rebase ".into(),
            ],
            "Diff" => vec![
                "dd/dv/ds/dh Open diff for file under cursor".into(),
                "= / > / <  Toggle / expand / collapse inline diff".into(),
                "dq         Close diff buffer".into(),
            ],
            _ => return self.show_fugitive_help_overlay(),
        };
        self.overlay = Some(Overlay::Popup {
            title: format!("vim-fugitive: {section} maps (press Esc/q to close)"),
            lines,
        });
    }

    pub(crate) fn show_fugitive_help_overlay(&mut self) {
        self.overlay = Some(Overlay::Popup {
            title: "vim-fugitive Help (press Esc/q to close)".into(),
            lines: vec![
                "Staging:   s=stage  u=unstage  -=toggle  U=unstage all  X=discard (2X=ours 3X=theirs)".into(),
                "Diffs:     ==toggle  >=expand  <=collapse  dd/dv/ds=diff  I=intent-to-add".into(),
                "Open/Nav:  <CR>/o=open  (/)=prev/next item  [c/]c=prev/next hunk  [[/]]=sections".into(),
                "Jumps:     gu=untracked  gU=unstaged  gs=staged  gp=unpushed  gP=unpulled  gr=rebasing".into(),
                "Commit:    cc=commit  cvc=verbose  ca=amend  ce=no-edit  cw=reword  cf/cs/cF/cS/cn".into(),
                "Push:      pp=push  pu=set-upstream  pf=force-with-lease  pF=force  pt=tags  p<Space>=:Git push".into(),
                "Ops:       crc/crn=revert  coo=checkout  czz/czp/cza/czv=stash  rr/rs/ra/rf/rd=rebase".into(),
                "Misc:      gi/gI=exclude(.gitignore with count)  .=cmdline  R=refresh  gq/q=close".into(),
                "Commands:  :Git :G :Gedit :Gread :Gwrite :Gwq :Gdiffsplit :Gblame :Gclog :Ggrep :GMove :GRename :GDelete :GBrowse :Gcd".into(),
            ],
        });
    }
}

/// Splits a shell-like argument string into tokens, respecting single quotes,
/// double quotes, and backslash escapes.
pub(crate) fn split_shell_args(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut has_token = false;
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_single {
            if ch == '\'' {
                in_single = false;
            } else {
                cur.push(ch);
            }
            continue;
        }
        if in_double {
            match ch {
                '"' => in_double = false,
                '\\' => {
                    if let Some(&next) = chars.peek() {
                        if matches!(next, '"' | '\\' | '$' | '`') {
                            cur.push(chars.next().unwrap());
                        } else {
                            cur.push('\\');
                        }
                    } else {
                        cur.push('\\');
                    }
                }
                _ => cur.push(ch),
            }
            continue;
        }
        match ch {
            '\'' => {
                in_single = true;
                has_token = true;
            }
            '"' => {
                in_double = true;
                has_token = true;
            }
            '\\' => {
                has_token = true;
                if let Some(next) = chars.next() {
                    cur.push(next);
                }
            }
            c if c.is_whitespace() => {
                if has_token {
                    out.push(std::mem::take(&mut cur));
                    has_token = false;
                }
            }
            _ => {
                has_token = true;
                cur.push(ch);
            }
        }
    }
    if has_token {
        out.push(cur);
    }
    out
}

fn strip_git_cmd_prefix(trimmed_start: &str) -> Option<&str> {
    for prefix in ["Git! ", "Git ", "G! ", "G "] {
        if let Some(rest) = trimmed_start.strip_prefix(prefix) {
            return Some(rest);
        }
    }
    None
}

fn is_hex_commit_hash(s: &str) -> bool {
    let len = s.len();
    (7..=40).contains(&len) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn extract_cword(line: &str, col_chars: usize) -> Option<String> {
    let chars: Vec<char> = line.trim_end_matches(['\n', '\r']).chars().collect();
    if chars.is_empty() {
        return None;
    }
    let is_word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '/');
    let mut idx = col_chars.min(chars.len().saturating_sub(1));
    if !is_word(chars[idx]) {
        // Scan forward to next word char on line (matching Vim's `<cword>`)
        while idx < chars.len() && !is_word(chars[idx]) {
            idx += 1;
        }
        if idx >= chars.len() {
            return None;
        }
    }
    let mut start = idx;
    while start > 0 && is_word(chars[start - 1]) {
        start -= 1;
    }
    let mut end = idx + 1;
    while end < chars.len() && is_word(chars[end]) {
        end += 1;
    }
    let word: String = chars[start..end].iter().collect();
    if word.is_empty() { None } else { Some(word) }
}

/// Returns a match rank (lower is better): 0 = exact, 1 = prefix, 2 = substring.
fn match_rank(candidate_lower: &str, query_lower: &str) -> Option<u8> {
    if query_lower.is_empty() {
        return Some(1);
    }
    if candidate_lower == query_lower {
        Some(0)
    } else if candidate_lower.starts_with(query_lower) {
        Some(1)
    } else if candidate_lower.contains(query_lower) {
        Some(2)
    } else {
        None
    }
}

fn truncate_one_line(s: &str, max_chars: usize) -> String {
    let flat: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    for (i, ch) in flat.chars().enumerate() {
        if i + 1 >= max_chars && flat.chars().count() > max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

fn git_flags_for_subcommand(subcmd: &str) -> &'static [(&'static str, &'static str)] {
    match subcmd {
        "push" => &[
            ("--force-with-lease", "Force push safely if remote matches expected"),
            ("--force", "Force update remote refs"),
            ("--set-upstream", "Set upstream tracking reference"),
            ("--tags", "Push all tags"),
            ("--delete", "Delete remote ref"),
            ("--dry-run", "Do everything except actually send the updates"),
        ],
        "pull" => &[
            ("--rebase", "Rebase the current branch on top of upstream"),
            ("--ff-only", "Refuse to merge unless fast-forward is possible"),
            ("--autostash", "Automatically stash/pop before and after"),
            ("--no-rebase", "Merge instead of rebase"),
        ],
        "reset" => &[
            ("--soft", "Reset HEAD only; keep index and working tree"),
            ("--mixed", "Reset HEAD and index; keep working tree"),
            ("--hard", "Reset HEAD, index, and working tree"),
            ("--keep", "Reset index entries and update files that differ"),
        ],
        "commit" => &[
            ("--amend", "Amend previous commit"),
            ("--no-edit", "Use existing commit message without editing"),
            ("--all", "Automatically stage modified and deleted files"),
            ("--verbose", "Show unified diff in commit template"),
            ("--fixup=", "Construct a commit message for rebase --autosquash"),
            ("--no-verify", "Bypass pre-commit and commit-msg hooks"),
        ],
        "rebase" => &[
            ("--interactive", "Make a list of commits to be rebased"),
            ("--continue", "Restart the rebasing process after resolving conflicts"),
            ("--abort", "Abort the rebase operation and reset HEAD"),
            ("--skip", "Restart the rebasing process by skipping the current patch"),
            ("--autosquash", "Automatically squash fixup!/squash! commits"),
            ("--autostash", "Automatically stash/pop before and after"),
        ],
        "diff" | "show" => &[
            ("--staged", "Show changes staged for the next commit"),
            ("--cached", "Show changes staged for the next commit"),
            ("--stat", "Generate a diffstat"),
            ("--name-only", "Show only names of changed files"),
            ("--name-status", "Show only names and status of changed files"),
        ],
        "log" => &[
            ("--oneline", "Condense each commit to a single line"),
            ("--graph", "Draw a text-based graphical representation of history"),
            ("--all", "Show all refs in refs/"),
            ("--stat", "Show diffstat for each commit"),
            ("--patch", "Show patch for each commit"),
        ],
        "checkout" | "switch" => &[
            ("-b", "Create and switch to a new branch"),
            ("-c", "Create and switch to a new branch"),
            ("--track", "Set up upstream tracking configuration"),
            ("--force", "Proceed even if index or working tree differs"),
        ],
        "stash" => &[
            ("push", "Save local modifications to a new stash entry"),
            ("pop", "Remove a single stashed state and apply it"),
            ("apply", "Apply a stashed state without removing it"),
            ("list", "List stash entries"),
            ("drop", "Remove a single stash entry"),
            ("--include-untracked", "Include untracked files in stash"),
        ],
        _ => &[
            ("--all", "Apply to all items/refs"),
            ("--force", "Force operation"),
            ("--verbose", "Be verbose"),
            ("--dry-run", "Show what would be done without making changes"),
            ("--stat", "Show diffstat"),
            ("--name-only", "Show file names only"),
            ("--help", "Show git help"),
        ],
    }
}

const EX_COMMANDS: &[(&str, &str)] = &[
    ("w", "Write current buffer"),
    ("write", "Write current buffer"),
    ("update", "Write buffer if modified"),
    ("q", "Close window or quit"),
    ("quit", "Close window or quit"),
    ("q!", "Force close window or quit"),
    ("quit!", "Force close window or quit"),
    ("qa", "Quit all windows"),
    ("qall", "Quit all windows"),
    ("qa!", "Force quit all windows"),
    ("qall!", "Force quit all windows"),
    ("wq", "Write and quit"),
    ("x", "Write and quit"),
    ("restart", "Restart editor in-place"),
    ("restart!", "Force restart editor in-place"),
    ("e", "Edit file or reload current buffer"),
    ("edit", "Edit file or reload current buffer"),
    ("e!", "Force reload current buffer"),
    ("edit!", "Force reload current buffer"),
    ("checktime", "Check buffers for external modifications"),
    ("sp", "Horizontal split"),
    ("split", "Horizontal split"),
    ("vs", "Vertical split"),
    ("vsp", "Vertical split"),
    ("vsplit", "Vertical split"),
    ("clo", "Close current window"),
    ("close", "Close current window"),
    ("only", "Close all other windows"),
    ("on", "Close all other windows"),
    ("bn", "Next buffer"),
    ("bnext", "Next buffer"),
    ("bp", "Previous buffer"),
    ("bprev", "Previous buffer"),
    ("%bd", "Close all buffers"),
    ("set", "Set editor option"),
    ("theme", "Switch colorscheme"),
    ("colorscheme", "Switch colorscheme"),
    ("colo", "Switch colorscheme"),
    ("reload", "Reload config.toml and keymaps"),
    ("config-reload", "Reload config.toml and keymaps"),
    ("Oil", "Open oil.nvim directory buffer"),
    ("oil", "Open oil.nvim directory buffer"),
    ("Undotree", "Open interactive non-linear undotree"),
    ("undotree", "Open interactive non-linear undotree"),
    ("Format", "Format current buffer"),
    ("format", "Format current buffer"),
    ("Grapple", "Manage per-branch Grapple quick list"),
    ("grapple", "Manage per-branch Grapple quick list"),
    ("FindFiles", "Open file finder"),
    ("LiveGrep", "Open live grep finder"),
    ("Buffers", "Open buffer switcher"),
    ("LspInfo", "Show active LSP servers"),
    ("LspRestart", "Restart LSP server for current buffer"),
    ("lsp", "LSP control commands"),
    ("trim", "Trim trailing whitespace"),
    ("TrimWhitespace", "Trim trailing whitespace"),
    ("Git", "Open Fugitive status or run git command"),
    ("G", "Open Fugitive status or run git command"),
    ("Gstatus", "Open Fugitive status"),
    ("Gwrite", "Write and stage current file"),
    ("Gw", "Write and stage current file"),
    ("Gwq", "Write, stage, and close"),
    ("Gread", "Checkout current file from index"),
    ("Gr", "Checkout current file from index"),
    ("Gedit", "Edit git object or file"),
    ("Ge", "Edit git object or file"),
    ("Gsplit", "Open git object in horizontal split"),
    ("Gvsplit", "Open git object in vertical split"),
    ("Gdiff", "Diff current buffer against index"),
    ("Gdiffsplit", "Diff current buffer in split"),
    ("Gvdiffsplit", "Diff current buffer in vertical split"),
    ("Ghdiffsplit", "Diff current buffer in horizontal split"),
    ("Gblame", "Open interactive git blame"),
    ("Gclog", "Open git commit log"),
    ("Glog", "Open git commit log"),
    ("Ggrep", "Search repository with git grep"),
    ("GMove", "Move/rename file in git"),
    ("GRename", "Rename file in git"),
    ("GDelete", "Delete file in git"),
    ("GBrowse", "Open file/commit in browser"),
    ("Gcd", "Change directory to git root"),
    ("Gcommit", "Open git commit buffer"),
    ("Gpush", "Push to git remote"),
    ("Gpull", "Pull from git remote"),
    ("Gfetch", "Fetch from git remote"),
    ("Gmerge", "Merge git branch"),
    ("Grebase", "Rebase git branch"),
    ("Grevert", "Revert git commit"),
];

const SET_OPTIONS: &[(&str, &str)] = &[
    ("ic", "Case-insensitive search"),
    ("ignorecase", "Case-insensitive search"),
    ("noic", "Case-sensitive search"),
    ("noignorecase", "Case-sensitive search"),
    ("ic!", "Toggle ignorecase"),
    ("ignorecase!", "Toggle ignorecase"),
    ("scs", "Smart-case search (uppercase => case-sensitive)"),
    ("smartcase", "Smart-case search (uppercase => case-sensitive)"),
    ("noscs", "Disable smartcase"),
    ("nosmartcase", "Disable smartcase"),
    ("scs!", "Toggle smartcase"),
    ("smartcase!", "Toggle smartcase"),
    ("nu", "Show line numbers"),
    ("number", "Show line numbers"),
    ("nonu", "Hide line numbers"),
    ("nonumber", "Hide line numbers"),
    ("rnu", "Show relative line numbers"),
    ("relativenumber", "Show relative line numbers"),
    ("nornu", "Hide relative line numbers"),
    ("norelativenumber", "Hide relative line numbers"),
    ("wrap", "Enable line wrapping"),
    ("nowrap", "Disable line wrapping"),
    ("wrap!", "Toggle line wrapping"),
    ("list", "Show invisible whitespace symbols"),
    ("nolist", "Hide invisible whitespace symbols"),
    ("list!", "Toggle listchars"),
    ("trim", "Trim trailing whitespace on save"),
    ("notrim", "Disable trim trailing whitespace on save"),
    ("undofile", "Enable persistent undo history"),
    ("noundofile", "Disable persistent undo history"),
    ("undofile!", "Toggle persistent undo history"),
    ("format_on_save", "Enable format on save"),
    ("noformat_on_save", "Disable format on save"),
    ("format_on_save!", "Toggle format on save"),
    ("fos", "Enable format on save"),
    ("nofos", "Disable format on save"),
    ("fos!", "Toggle format on save"),
    ("hide_cmdline", "Hide cmdline when idle (cmdheight=0)"),
    ("nohide_cmdline", "Always show cmdline (cmdheight=1)"),
    ("cmdheight=0", "Hide cmdline when idle"),
    ("cmdheight=1", "Always show cmdline"),
    ("clipboard=unnamedplus", "Sync default register with system clipboard"),
    ("clipboard=unnamed", "Sync default register with primary clipboard"),
    ("clipboard=none", "Disable automatic clipboard sync"),
];

const GRAPPLE_SUBCOMMANDS: &[(&str, &str)] = &[
    ("toggle", "Toggle tag on current file"),
    ("tag", "Tag current file"),
    ("untag", "Untag current file"),
    ("toggle_tags", "Open/close Grapple tag menu"),
    ("open_tags", "Open Grapple tag menu"),
    ("tags", "Open Grapple tag menu"),
    ("cycle_tags", "Cycle to next/prev tagged file"),
    ("cycle", "Cycle to next/prev tagged file"),
    ("select", "Jump to tagged file by index or name"),
    ("reset", "Clear all tags in current scope"),
    ("prune", "Remove tags pointing to deleted files"),
];

const LSP_SUBCOMMANDS: &[(&str, &str)] = &[("restart", "Restart LSP server for current buffer")];

fn complete_fs_paths(
    workspace_root: &Path,
    partial: &str,
    dirs_only: bool,
    out: &mut Vec<(u8, CmdSuggestion)>,
) {
    let (dir_prefix, file_prefix) = match partial.rfind('/') {
        Some(idx) => (&partial[..=idx], &partial[idx + 1..]),
        None => ("", partial),
    };

    let search_dir = if dir_prefix.is_empty() {
        workspace_root.to_path_buf()
    } else if let Some(rest) = dir_prefix.strip_prefix("~/") {
        std::env::var_os("HOME")
            .map(|h| PathBuf::from(h).join(rest))
            .unwrap_or_else(|| PathBuf::from(dir_prefix))
    } else if dir_prefix.starts_with('/') {
        PathBuf::from(dir_prefix)
    } else {
        workspace_root.join(dir_prefix)
    };

    let Ok(entries) = std::fs::read_dir(&search_dir) else {
        return;
    };

    let show_hidden = file_prefix.starts_with('.');
    let prefix_lower = file_prefix.to_ascii_lowercase();

    for entry in entries.flatten().take(200) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        let is_dir = entry.file_type().is_ok_and(|ft| ft.is_dir());
        if dirs_only && !is_dir {
            continue;
        }
        if let Some(rank) = match_rank(&name.to_ascii_lowercase(), &prefix_lower) {
            let label = if is_dir {
                format!("{dir_prefix}{name}/")
            } else {
                format!("{dir_prefix}{name}")
            };
            out.push((
                if is_dir { rank } else { rank + 1 },
                CmdSuggestion {
                    label,
                    kind: if is_dir { "dir".into() } else { "file".into() },
                    detail: None,
                },
            ));
        }
    }
}

#[cfg(test)]
mod fugitive_helper_tests {
    use super::*;

    #[test]
    fn split_shell_args_handles_quotes_and_escapes() {
        assert_eq!(
            split_shell_args(r#"auto-commit "fix bug in parser" --all"#),
            vec!["auto-commit", "fix bug in parser", "--all"]
        );
        assert_eq!(
            split_shell_args("commit -m 'hello world'"),
            vec!["commit", "-m", "hello world"]
        );
        assert_eq!(
            split_shell_args(r#"log --format="hello \"world\"" -n 5"#),
            vec!["log", r#"--format=hello "world""#, "-n", "5"]
        );
    }

    #[test]
    fn extract_cword_finds_commit_hash_and_words() {
        assert_eq!(
            extract_cword("abc1234 feat: add feature", 2).as_deref(),
            Some("abc1234")
        );
        assert_eq!(
            extract_cword("  def5678 fix bug", 0).as_deref(),
            Some("def5678")
        );
        assert!(is_hex_commit_hash("abc1234"));
        assert!(!is_hex_commit_hash("notahash"));
    }
}
