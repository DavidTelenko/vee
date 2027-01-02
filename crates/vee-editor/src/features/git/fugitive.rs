use std::path::{Path, PathBuf};

use anyhow::Result;
use vee_core::{
    Assoc, Buffer, BufferId, BufferKind, Cursor, CursorSet, RegisterContent,
    detect_language_from_path,
};
use vee_git::{
    CommitOptions, DiffHighlightResult, DiffJumpTarget, GitStatusView, PushOptions,
    ResolvedFugitiveObject, STANDARD_GIT_SUBCOMMANDS, StatusLineInfo, StatusSection,
    append_to_exclude, apply_patch, build_browse_url, build_new_file_patch,
    combine_file_hunk_patches, extract_blame_hash, extract_diff_hunk_at_line,
    extract_diff_patch_for_range, git_blame_at, git_checkout, git_commit_amend_no_edit,
    git_commit_fixup, git_commit_squash_no_edit, git_delete_opts, git_diff, git_diff_staged,
    git_dir, git_exclude_path, git_grep, git_log_args, git_move_force, git_read, git_rebase_abort,
    git_rebase_autosquash, git_rebase_continue, git_rebase_drop_commit, git_rebase_skip,
    git_revert, git_show, git_stash_apply, git_stash_pop, git_stash_push, git_stash_show,
    git_unstage_all, git_write, highlight_fugitive_status_with_syntax, highlight_git_blame,
    highlight_git_commit_with_syntax, highlight_git_diff_with_syntax, highlight_git_grep,
    highlight_git_log_with_syntax, highlight_git_rebase_todo, list_git_aliases, list_git_files,
    list_git_refs, next_file_line, next_item_line, next_section_line, prev_file_line,
    prev_item_line, prev_section_line, rebase_upstream_for_commit, resolve_diff_jump_target,
    resolve_fugitive_object, run_git, section_first_item_line,
};
use vee_ui::CmdSuggestion;

use crate::editor::window::{FocusDir, SplitDirection, SplitPlacement};

use crate::config::keymap::FugitiveAction;
use crate::editor::{CmdKind, Editor, Mode};

/// Default height ratio for the top Git Fugitive status split (48% of screen).
const FUGITIVE_SPLIT_RATIO: f32 = 0.48;

pub(crate) fn apply_diff_highlights(buf: &mut Buffer, res: DiffHighlightResult) {
    buf.highlights = res.spans;
    buf.diff_lines = res.diff_lines;
    buf.diff_emphasis = res.diff_emphasis;
}

impl Editor {
    pub(crate) fn highlight_git_diff_syntax(
        &self,
        text: &str,
        default_lang: Option<&str>,
    ) -> DiffHighlightResult {
        let reg = &self.syntax_registry;
        highlight_git_diff_with_syntax(text, default_lang, |lang, src| reg.highlight_str(lang, src))
    }

    pub(crate) fn highlight_fugitive_status_syntax(&self, text: &str) -> DiffHighlightResult {
        let reg = &self.syntax_registry;
        highlight_fugitive_status_with_syntax(text, |lang, src| reg.highlight_str(lang, src))
    }

    pub(crate) fn highlight_git_commit_syntax(&self, text: &str) -> DiffHighlightResult {
        let reg = &self.syntax_registry;
        highlight_git_commit_with_syntax(text, |lang, src| reg.highlight_str(lang, src))
    }

    pub(crate) fn highlight_git_log_syntax(&self, text: &str) -> DiffHighlightResult {
        let reg = &self.syntax_registry;
        highlight_git_log_with_syntax(text, |lang, src| reg.highlight_str(lang, src))
    }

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
            let refreshed_text = if let Some((view, line_info)) = self.git_status_views.get_mut(&id)
            {
                view.refresh()?;
                let (text, new_info) = view.render();
                *line_info = new_info;
                Some(text)
            } else {
                None
            };
            if let Some(text) = refreshed_text {
                let hl = self.highlight_fugitive_status_syntax(&text);
                if let Some(b) = self.buffers.get_mut(&id) {
                    b.set_virtual_content(&text);
                    apply_diff_highlights(b, hl);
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
        let hl = self.highlight_fugitive_status_syntax(&text);
        let id = self.create_buffer(BufferKind::GitStatus(root), &text);
        if let Some(b) = self.buffers.get_mut(&id) {
            b.readonly = true;
            apply_diff_highlights(b, hl);
            // Position cursor on first actionable item (Untracked / Unstaged / Staged / Unpushed)
            if let Some(first_line) = line_info.iter().position(|i| i.is_navigable_item()) {
                let ch = b
                    .rope
                    .line_to_char(first_line.min(b.rope.len_lines().saturating_sub(1)));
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
        self.check_git_index_changed();
    }

    fn try_refresh_fugitive_status_buffer(&mut self, id: BufferId) -> Result<()> {
        let cur_line = self
            .buffers
            .get(&id)
            .map(|b| b.cursor_line_col(b.cursors.primary().head).0)
            .unwrap_or(0);
        let mut refreshed_root = None;
        let refreshed_text = if let Some((view, info)) = self.git_status_views.get_mut(&id) {
            view.refresh()?;
            refreshed_root = Some(view.repo_root.clone());
            let (txt, new_info) = view.render();
            *info = new_info;
            Some(txt)
        } else {
            None
        };
        if let Some(txt) = refreshed_text {
            let hl = self.highlight_fugitive_status_syntax(&txt);
            if let Some(b) = self.buffers.get_mut(&id) {
                b.set_virtual_content(&txt);
                apply_diff_highlights(b, hl);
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

    fn update_virtual_diff_buffer_preserving_line(
        &mut self,
        id: BufferId,
        text: &str,
        highlights: DiffHighlightResult,
    ) {
        let cur_line = self
            .buffers
            .get(&id)
            .map(|b| b.cursor_line_col(b.cursors.primary().head).0)
            .unwrap_or(0);
        if let Some(b) = self.buffers.get_mut(&id) {
            b.set_virtual_content(text);
            apply_diff_highlights(b, highlights);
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
                    let hl = self.highlight_git_log_syntax(&out);
                    self.update_virtual_diff_buffer_preserving_line(id, &out, hl);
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
                        let default_lang = detect_language_from_path(Path::new(&title));
                        let hl = self.highlight_git_diff_syntax(&text, default_lang);
                        self.update_virtual_diff_buffer_preserving_line(id, &text, hl);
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
                            self.highlight_git_diff_syntax(&content, None)
                        } else {
                            DiffHighlightResult::default()
                        };
                        self.update_virtual_diff_buffer_preserving_line(id, &content, hl);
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
        let rendered_text = if let Some((view, info)) = self.git_status_views.get_mut(&id) {
            let (txt, new_info) = view.render();
            *info = new_info;
            Some(txt)
        } else {
            None
        };
        if let Some(txt) = rendered_text {
            let hl = self.highlight_fugitive_status_syntax(&txt);
            if let Some(b) = self.buffers.get_mut(&id) {
                b.set_virtual_content(&txt);
                apply_diff_highlights(b, hl);
                let clamped = cur_line.min(b.rope.len_lines().saturating_sub(1));
                let ch = b.rope.line_to_char(clamped);
                b.cursors = CursorSet::single(Cursor::point(ch));
            }
        }
    }

    fn move_cursor_to_line(&mut self, id: BufferId, line: usize) {
        if let Some(b) = self.buffers.get_mut(&id) {
            let clamped = line.min(b.line_count().saturating_sub(1));
            let ch = b.rope.line_to_char(clamped);
            b.cursors = CursorSet::single(Cursor::point(ch));
        }
    }

    pub(crate) fn open_git_commit_buffer_with_opts(
        &mut self,
        repo_root: PathBuf,
        opts: CommitOptions,
    ) {
        let mut args: Vec<String> = vec!["commit".into()];
        if opts.amend {
            args.push("--amend".into());
        }
        if opts.verbose {
            args.push("--verbose".into());
        }
        if opts.only {
            args.push("--only".into());
        }
        if opts.reset_author {
            args.push("--reset-author".into());
        }
        if opts.no_edit {
            args.push("--no-edit".into());
        }
        if let Some(ref target) = opts.fixup {
            args.push(format!("--fixup={target}"));
        }
        if let Some(ref target) = opts.squash {
            args.push(format!("--squash={target}"));
        }
        if let Some(ref target) = opts.reword_target {
            args.push(format!("--reedit-message={target}"));
        }
        let title = if opts.amend {
            "git commit --amend".to_string()
        } else {
            "git commit".to_string()
        };
        self.spawn_git_command(repo_root, args, title, Some(true), true);
    }

    pub(crate) fn open_git_diff_buffer(
        &mut self,
        repo_root: PathBuf,
        title: String,
        diff_text: &str,
    ) {
        let text = if diff_text.trim().is_empty() {
            "(no diff)\n".to_string()
        } else {
            diff_text.to_string()
        };
        let default_lang = detect_language_from_path(Path::new(&title));
        let hl = self.highlight_git_diff_syntax(&text, default_lang);
        let id = self.create_buffer(BufferKind::GitDiff { title, repo_root }, &text);
        if let Some(b) = self.buffers.get_mut(&id) {
            b.readonly = true;
            apply_diff_highlights(b, hl);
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
            self.highlight_git_diff_syntax(content, None)
        } else {
            DiffHighlightResult::default()
        };
        let id = self.create_buffer(BufferKind::GitObject { spec, repo_root }, content);
        if let Some(b) = self.buffers.get_mut(&id) {
            b.readonly = true;
            apply_diff_highlights(b, hl);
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
        let cur_line = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head)
            .0;
        let already_in_blame = matches!(self.active().kind, BufferKind::GitBlame { .. });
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
                if already_in_blame {
                    self.switch_buffer(id);
                } else {
                    self.window_split(SplitDirection::Vertical, SplitPlacement::Before, Some(id));
                }
                self.move_cursor_to_line(id, cur_line);
            }
            Err(e) => self.status_message = format!("Git blame error: {e}"),
        }
    }

    async fn open_fugitive_object_with_split(
        &mut self,
        root: PathBuf,
        spec: &str,
        split: Option<(SplitDirection, SplitPlacement)>,
    ) {
        let current_file = self.active().kind.file_path().map(PathBuf::from);
        match resolve_fugitive_object(&root, spec, current_file.as_deref()) {
            Ok(ResolvedFugitiveObject::Status) => {
                let _ = self.open_git_status();
            }
            Ok(ResolvedFugitiveObject::WorktreeFile(p)) => {
                if let Some((dir, place)) = split {
                    self.window_split(dir, place, None);
                }
                let _ = self.open_path(p).await;
            }
            Ok(ResolvedFugitiveObject::GitObject {
                spec,
                content,
                is_diff_or_commit,
                ..
            }) => {
                let hl = if is_diff_or_commit {
                    self.highlight_git_diff_syntax(&content, None)
                } else {
                    DiffHighlightResult::default()
                };
                let id = self.create_buffer(
                    BufferKind::GitObject {
                        spec,
                        repo_root: root,
                    },
                    &content,
                );
                if let Some(b) = self.buffers.get_mut(&id) {
                    b.readonly = true;
                    apply_diff_highlights(b, hl);
                }
                if let Some((dir, place)) = split {
                    self.window_split(dir, place, Some(id));
                } else {
                    self.switch_buffer(id);
                }
            }
            Err(e) => self.status_message = format!("Git object error: {e}"),
        }
    }

    pub(crate) fn open_git_log_buffer(&mut self, repo_root: PathBuf, args: &[&str]) {
        match git_log_args(&repo_root, args) {
            Ok(out) => {
                let hl = self.highlight_git_log_syntax(&out);
                let id = self.create_buffer(BufferKind::GitLog { repo_root }, &out);
                if let Some(b) = self.buffers.get_mut(&id) {
                    b.readonly = true;
                    apply_diff_highlights(b, hl);
                }
                self.switch_buffer(id);
            }
            Err(e) => self.status_message = format!("Git log error: {e}"),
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
            Err(e) => self.status_message = format!("Git grep error: {e}"),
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
        self.cmd_set_input(prefill.to_string());
        self.mode = Mode::Command(CmdKind::Ex);
        self.cmd_suggestion_idx = None;
        self.cmd_suggestion_base = self.cmd_input.clone();
        self.update_cmdline_suggestions();
    }

    /// Expands Fugitive template placeholders (`<commit>`, `<file>`, `<branch>`, `<head>`,
    /// `<upstream>`, `<stash>`, `<section>`, `<cword>`, `<root>`, `<line>`, and `{var}` forms).
    pub(crate) fn expand_fugitive_template(&self, template: &str) -> Result<String, String> {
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
            _ => self
                .active()
                .kind
                .file_path()
                .and_then(vee_git::find_repo_root)
                .or_else(|| self.git_root.clone())
                .or_else(|| vee_git::find_repo_root(&self.workspace_root)),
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
            BufferKind::GitBlame {
                path, repo_root, ..
            } => Some(
                vee_git::repo_rel_path(repo_root, path)
                    .unwrap_or_else(|| path.to_string_lossy().into_owned()),
            ),
            BufferKind::GitDiff { title, .. } if !title.is_empty() && title != "repo" => {
                Some(title.clone())
            }
            _ => kind.file_path().map(|p| {
                if let Some(root) = &repo_root {
                    vee_git::repo_rel_path(root, p)
                        .unwrap_or_else(|| p.to_string_lossy().into_owned())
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
                    let resolved: Option<Result<String, String>> =
                        match var.as_str() {
                            "commit" | "hash" => Some(commit.clone().ok_or_else(|| {
                                "Fugitive template: no <commit> under cursor".into()
                            })),
                            "file" | "path" => {
                                Some(file.clone().ok_or_else(|| {
                                    "Fugitive template: no <file> under cursor".into()
                                }))
                            }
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
                                Some(val.clone().ok_or_else(|| {
                                    "Fugitive template: cannot resolve <head>".into()
                                }))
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
                                Some(val.clone().ok_or_else(|| {
                                    "Fugitive template: no <upstream> configured".into()
                                }))
                            }
                            "stash" => Some(stash.clone().ok_or_else(|| {
                                "Fugitive template: no <stash> under cursor".into()
                            })),
                            "section" => Some(section.clone().ok_or_else(|| {
                                "Fugitive template: no <section> under cursor".into()
                            })),
                            "cword" => Some(cword.clone().ok_or_else(|| {
                                "Fugitive template: no <cword> under cursor".into()
                            })),
                            "root" => Some(
                                repo_root
                                    .as_ref()
                                    .map(|r| r.to_string_lossy().into_owned())
                                    .ok_or_else(|| {
                                        "Fugitive template: not in a git repository".into()
                                    }),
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
            None => false,
        }
    }

    fn schedule_cmdline_suggestions_visibility(&mut self, was_visible: bool, immediate: bool) {
        if self.cmd_suggestions.is_empty() {
            self.cmd_suggestions_ready_at = None;
            return;
        }
        if immediate || was_visible {
            self.cmd_suggestions_ready_at = Some(std::time::Instant::now());
            return;
        }
        // Never auto-popup on a single-character Ex command (e.g. `:w`, `:q`, `:x`, `:e`)
        // unless explicitly requested via `<Tab>` / `<C-n>` / `<C-p>` / `<C-y>`.
        let trimmed = self.cmd_input.trim_start();
        let has_space = trimmed.contains(char::is_whitespace);
        if !has_space && trimmed.chars().count() < 2 {
            self.cmd_suggestions_ready_at = None;
            return;
        }
        if self.config.cmdline_completion_delay_ms == 0 {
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
        if let Some((cached_root, aliases)) = &self.git_aliases_cache
            && cached_root == root
        {
            return aliases.clone();
        }
        let aliases = list_git_aliases(root);
        self.git_aliases_cache = Some((root.to_path_buf(), aliases.clone()));
        aliases
    }

    fn cached_git_refs(&mut self, root: &Path) -> Vec<String> {
        if let Some((cached_root, refs)) = &self.git_refs_cache
            && cached_root == root
        {
            return refs.clone();
        }
        let refs = list_git_refs(root);
        self.git_refs_cache = Some((root.to_path_buf(), refs.clone()));
        refs
    }

    fn cached_git_files(&mut self, root: &Path) -> Vec<String> {
        if let Some((cached_root, files)) = &self.git_files_cache
            && cached_root == root
        {
            return files.clone();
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

        let mut suggestions: Vec<(u16, CmdSuggestion)> = Vec::new();

        // 2. First token (no whitespace yet) -> Ex command name completion
        //    (strip optional leading range like `'<,'>`, `%`, `3,10` so `:'<,'>so<Tab>` completes `sort`)
        if !trimmed_start.contains(char::is_whitespace) {
            let (_, after_range) = crate::editor::split_ex_range(trimmed_start);
            let cmd_query = if after_range.len() < trimmed_start.len() && !after_range.is_empty() {
                after_range
            } else {
                trimmed_start
            };
            let query_lower = cmd_query.to_ascii_lowercase();
            for &(name, desc) in EX_COMMANDS {
                let name_lower = name.to_ascii_lowercase();
                if let Some(mut rank) = match_rank(&name_lower, &query_lower) {
                    // Slight preference for exact-case prefix matches when user typed uppercase
                    if !cmd_query.is_empty() && name.starts_with(cmd_query) {
                        rank = rank.saturating_sub(0);
                    } else if !cmd_query.is_empty()
                        && cmd_query.chars().any(char::is_uppercase)
                        && !name.starts_with(cmd_query)
                    {
                        rank = rank.saturating_add(1);
                    }
                    suggestions.push((
                        u16::from(rank),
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
                "set" | "setlocal" | "setl" => {
                    if let Some(ft_prefix) = partial_lower
                        .strip_prefix("ft=")
                        .or_else(|| partial_lower.strip_prefix("filetype="))
                    {
                        let key = if partial_lower.starts_with("ft=") {
                            "ft="
                        } else {
                            "filetype="
                        };
                        let mut langs: Vec<String> = self.syntax_registry.supported_languages();
                        for &builtin in vee_core::supported_languages() {
                            if !langs.iter().any(|l| l == builtin) {
                                langs.push(builtin.to_string());
                            }
                        }
                        langs.sort();
                        for lang in langs {
                            if let Some(rank) = match_rank(&lang, ft_prefix) {
                                suggestions.push((
                                    u16::from(rank),
                                    CmdSuggestion {
                                        label: format!("{key}{lang}"),
                                        kind: "ft".into(),
                                        detail: Some("filetype".into()),
                                    },
                                ));
                            }
                        }
                    } else {
                        for &(opt, desc) in SET_OPTIONS {
                            if let Some(rank) =
                                match_rank(&opt.to_ascii_lowercase(), &partial_lower)
                            {
                                suggestions.push((
                                    u16::from(rank),
                                    CmdSuggestion {
                                        label: opt.to_string(),
                                        kind: "opt".into(),
                                        detail: Some(desc.to_string()),
                                    },
                                ));
                            }
                        }
                    }
                }
                "setf" | "setfiletype" => {
                    let mut langs: Vec<String> = self.syntax_registry.supported_languages();
                    for &builtin in vee_core::supported_languages() {
                        if !langs.iter().any(|l| l == builtin) {
                            langs.push(builtin.to_string());
                        }
                    }
                    langs.sort();
                    for lang in langs {
                        if let Some(rank) = match_rank(&lang, &partial_lower) {
                            suggestions.push((
                                u16::from(rank),
                                CmdSuggestion {
                                    label: lang,
                                    kind: "ft".into(),
                                    detail: Some("filetype".into()),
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
                                u16::from(rank),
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
                                    u16::from(rank),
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
                "grapple" => {
                    for &(sub, desc) in GRAPPLE_SUBCOMMANDS {
                        if let Some(rank) = match_rank(&sub.to_ascii_lowercase(), &partial_lower) {
                            suggestions.push((
                                u16::from(rank),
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
                    let is_second_arg = (tokens.len() == 1 && ends_with_space) || tokens.len() >= 2;
                    if is_second_arg && matches!(tokens[0], "restart" | "stop" | "start") {
                        for (name, status) in
                            self.lsp_completion_candidates_for_active_buffer(tokens[0])
                        {
                            if let Some(rank) =
                                match_rank(&name.to_ascii_lowercase(), &partial_lower)
                            {
                                suggestions.push((
                                    u16::from(rank),
                                    CmdSuggestion {
                                        label: name,
                                        kind: "lsp".into(),
                                        detail: Some(status),
                                    },
                                ));
                            }
                        }
                    } else if is_second_arg && tokens[0] == "action" {
                        for (kind_name, detail) in self.lsp_code_action_kind_candidates() {
                            if let Some(rank) =
                                match_rank(&kind_name.to_ascii_lowercase(), &partial_lower)
                            {
                                suggestions.push((
                                    u16::from(rank),
                                    CmdSuggestion {
                                        label: kind_name,
                                        kind: "kind".into(),
                                        detail: Some(detail),
                                    },
                                ));
                            }
                        }
                    } else if !is_second_arg {
                        for &(sub, desc) in LSP_SUBCOMMANDS {
                            if let Some(rank) =
                                match_rank(&sub.to_ascii_lowercase(), &partial_lower)
                            {
                                suggestions.push((
                                    u16::from(rank),
                                    CmdSuggestion {
                                        label: sub.to_string(),
                                        kind: "sub".into(),
                                        detail: Some(desc.to_string()),
                                    },
                                ));
                            }
                        }
                    }
                }
                "finder" => {
                    for &(sub, desc) in FINDER_SUBCOMMANDS {
                        if let Some(rank) = match_rank(&sub.to_ascii_lowercase(), &partial_lower) {
                            suggestions.push((
                                u16::from(rank),
                                CmdSuggestion {
                                    label: sub.to_string(),
                                    kind: "sub".into(),
                                    detail: Some(desc.to_string()),
                                },
                            ));
                        }
                    }
                }
                "treesitter" => {
                    for &(sub, desc) in TREESITTER_SUBCOMMANDS {
                        if let Some(rank) = match_rank(&sub.to_ascii_lowercase(), &partial_lower) {
                            suggestions.push((
                                u16::from(rank),
                                CmdSuggestion {
                                    label: sub.to_string(),
                                    kind: "sub".into(),
                                    detail: Some(desc.to_string()),
                                },
                            ));
                        }
                    }
                }
                "spell" => {
                    for &(sub, desc) in SPELL_SUBCOMMANDS {
                        if let Some(rank) = match_rank(&sub.to_ascii_lowercase(), &partial_lower) {
                            suggestions.push((
                                u16::from(rank),
                                CmdSuggestion {
                                    label: sub.to_string(),
                                    kind: "sub".into(),
                                    detail: Some(desc.to_string()),
                                },
                            ));
                        }
                    }
                }
                "svg" => {
                    let is_second_arg = (tokens.len() == 1 && ends_with_space) || tokens.len() >= 2;
                    if is_second_arg && tokens[0] == "preview" {
                        push_cmp_path_suggestions(
                            &self.config.cmp,
                            &self.workspace_root,
                            partial,
                            false,
                            0,
                            &mut suggestions,
                        );
                    } else if !is_second_arg {
                        for &(sub, desc) in SVG_SUBCOMMANDS {
                            if let Some(rank) =
                                match_rank(&sub.to_ascii_lowercase(), &partial_lower)
                            {
                                suggestions.push((
                                    u16::from(rank),
                                    CmdSuggestion {
                                        label: sub.to_string(),
                                        kind: "sub".into(),
                                        detail: Some(desc.to_string()),
                                    },
                                ));
                            }
                        }
                    }
                }
                "quickfix" | "qf" => {
                    for &(sub, desc) in QUICKFIX_SUBCOMMANDS {
                        if let Some(rank) = match_rank(&sub.to_ascii_lowercase(), &partial_lower) {
                            suggestions.push((
                                u16::from(rank),
                                CmdSuggestion {
                                    label: sub.to_string(),
                                    kind: "sub".into(),
                                    detail: Some(desc.to_string()),
                                },
                            ));
                        }
                    }
                }
                "config" => {
                    for &(sub, desc) in CONFIG_SUBCOMMANDS {
                        if let Some(rank) = match_rank(&sub.to_ascii_lowercase(), &partial_lower) {
                            suggestions.push((
                                u16::from(rank),
                                CmdSuggestion {
                                    label: sub.to_string(),
                                    kind: "sub".into(),
                                    detail: Some(desc.to_string()),
                                },
                            ));
                        }
                    }
                }
                "cd" | "chdir" => {
                    push_cmp_path_suggestions(
                        &self.config.cmp,
                        &self.workspace_root,
                        rest.trim_start(),
                        true,
                        0,
                        &mut suggestions,
                    );
                }
                "oil" => {
                    for &(sub, desc) in OIL_SUBCOMMANDS {
                        if let Some(rank) = match_rank(&sub.to_ascii_lowercase(), &partial_lower) {
                            suggestions.push((
                                u16::from(rank),
                                CmdSuggestion {
                                    label: sub.to_string(),
                                    kind: "sub".into(),
                                    detail: Some(desc.to_string()),
                                },
                            ));
                        }
                    }
                    push_cmp_path_suggestions(
                        &self.config.cmp,
                        &self.workspace_root,
                        partial,
                        true,
                        10,
                        &mut suggestions,
                    );
                }
                "e" | "edit" | "e!" | "edit!" | "w" | "write" | "new" | "enew" | "vnew" | "sp"
                | "split" | "vs" | "vsp" | "vsplit" | "restart" | "restart!" => {
                    push_cmp_path_suggestions(
                        &self.config.cmp,
                        &self.workspace_root,
                        partial,
                        false,
                        0,
                        &mut suggestions,
                    );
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
        // When a unique directory match is already inserted in `cmd_input`,
        // pressing `<Tab>` again descends into that directory instead of staying stuck.
        if forward
            && self.cmd_suggestions.len() == 1
            && self.cmd_suggestion_idx == Some(0)
            && self.cmd_suggestions[0].label.ends_with(['/', '\\'])
            && self.cmd_input.ends_with(&self.cmd_suggestions[0].label)
        {
            self.update_cmdline_suggestions_inner(true);
            if self.cmd_suggestions.is_empty() {
                return false;
            }
        }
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
        // (preserving any leading range prefix like `'<,'>` or `3,10` when completing the command,
        // and treating `:cd`'s full argument as a single path token so spaces work cleanly)
        let base = &self.cmd_suggestion_base;
        let prefix = if let Some(p) = single_path_arg_prefix(base) {
            p
        } else if base.ends_with(char::is_whitespace) {
            base.as_str()
        } else if let Some(pos) = base.rfind(char::is_whitespace) {
            &base[..=pos]
        } else {
            let trimmed = base.trim_start();
            let (_, after_range) = crate::editor::split_ex_range(trimmed);
            if after_range.len() < trimmed.len() && !after_range.is_empty() {
                let prefix_len = base.len() - after_range.len();
                &base[..prefix_len]
            } else {
                ""
            }
        };
        self.cmd_set_input(format!("{prefix}{chosen}"));
        true
    }

    /// Re-highlights non-Tree-sitter git buffers (like `COMMIT_EDITMSG`, `git-rebase-todo`,
    /// and `.diff`/`.patch` files) lazily.
    pub(crate) fn refresh_git_buffer_highlights(&mut self, id: BufferId) {
        let Some((mode, text)) = self.buffers.get(&id).and_then(|buf| {
            if let BufferKind::File(p) = &buf.kind
                && let Some(name) = p.file_name().and_then(|n| n.to_str())
                && (name == "git-rebase-todo" || name == "COMMIT_EDITMSG" || name == "TAG_EDITMSG")
            {
                let mode = if name == "git-rebase-todo" { 0u8 } else { 1u8 };
                return Some((mode, buf.text()));
            }
            if buf.language.as_deref() == Some("diff") {
                return Some((2u8, buf.text()));
            }
            None
        }) else {
            return;
        };

        match mode {
            0 => {
                let hl = highlight_git_rebase_todo(&text);
                if let Some(buf) = self.buffers.get_mut(&id) {
                    buf.highlights = hl;
                    buf.diff_lines.clear();
                    buf.diff_emphasis.clear();
                }
            }
            1 => {
                let hl = self.highlight_git_commit_syntax(&text);
                if let Some(buf) = self.buffers.get_mut(&id) {
                    apply_diff_highlights(buf, hl);
                }
            }
            2 => {
                let hl = self.highlight_git_diff_syntax(&text, None);
                if let Some(buf) = self.buffers.get_mut(&id) {
                    apply_diff_highlights(buf, hl);
                }
            }
            _ => {}
        }
    }

    // =========================================================================
    // Unified SpecialBuffer Fugitive action dispatcher
    // =========================================================================

    pub(crate) async fn execute_fugitive_action(&mut self, action: FugitiveAction) {
        use FugitiveAction as F;
        let id = self.active_buffer;
        let kind = self.active().kind.clone();
        let line = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head)
            .0;
        let line_info = self
            .git_status_views
            .get(&id)
            .and_then(|(_, info)| info.get(line).cloned());
        let commit_under_cursor = self.commit_hash_under_cursor(id, line);

        match action {
            // ---------------- Status staging / discard / inline diff ----------------
            F::Stage => {
                if matches!(kind, BufferKind::GitDiff { .. }) {
                    self.fugitive_diff_stage_action(id, F::Stage, None);
                } else {
                    self.fugitive_stage_at_line(id, line_info);
                }
            }
            F::Unstage => {
                if matches!(kind, BufferKind::GitDiff { .. }) {
                    self.fugitive_diff_stage_action(id, F::Unstage, None);
                } else {
                    self.fugitive_unstage_at_line(id, line_info);
                }
            }
            F::ToggleStage => {
                if matches!(kind, BufferKind::GitDiff { .. }) {
                    self.fugitive_diff_stage_action(id, F::ToggleStage, None);
                } else {
                    self.fugitive_toggle_stage_at_line(id, line_info);
                }
            }
            F::UnstageAll => {
                if let Ok(root) = self.resolve_git_root() {
                    match git_unstage_all(&root) {
                        Ok(_) => {
                            self.refresh_fugitive_status_buffer(id);
                            self.status_message = "Unstaged all changes".into();
                        }
                        Err(e) => self.set_status_error(format!("Unstage all failed: {e}")),
                    }
                }
            }
            F::Discard => {
                let raw_count = self.count.take();
                if matches!(kind, BufferKind::GitDiff { .. }) {
                    self.fugitive_diff_stage_action(id, F::Discard, None);
                } else {
                    self.fugitive_discard_at_line(id, line_info, raw_count);
                }
            }
            F::InlineDiffToggle => self.fugitive_inline_diff_at_line(id, line_info, None),
            F::InlineDiffExpand => self.fugitive_inline_diff_at_line(id, line_info, Some(true)),
            F::InlineDiffCollapse => self.fugitive_inline_diff_at_line(id, line_info, Some(false)),
            F::IntentToAddOrExpand => {
                if let Some(ref li) = line_info {
                    if let Some(e) = li.file_entry() {
                        if e.section == StatusSection::Untracked {
                            if let Some((view, _)) = self.git_status_views.get_mut(&id) {
                                match view.intent_to_add(e) {
                                    Ok(()) => {
                                        self.rerender_fugitive_status_buffer(id, None);
                                        self.status_message = format!("Intent-to-add {}", e.path);
                                    }
                                    Err(err) => {
                                        self.status_message = format!("add -N failed: {err}")
                                    }
                                }
                            }
                        } else {
                            self.fugitive_inline_diff_at_line(id, line_info, Some(true));
                        }
                    } else if let StatusLineInfo::Commit(c) = li
                        && c.section == StatusSection::Unpushed
                    {
                        self.populate_ex_cmdline(&format!("git push origin {}:HEAD", c.hash));
                    }
                }
            }
            F::OpenItem => {
                if let BufferKind::GitDiff { title, repo_root } = &kind {
                    self.fugitive_open_diff_buffer_location(repo_root, title, line)
                        .await;
                } else {
                    self.fugitive_open_line_info(line_info).await;
                }
            }
            F::Refresh => {
                if matches!(kind, BufferKind::GitDiff { .. }) {
                    let _ = self.reload_fugitive_buffer(id);
                } else {
                    self.refresh_fugitive_status_buffer(id);
                    self.status_message = "Refreshed git status".into();
                }
            }
            F::CmdlinePrepopulate => {
                if let Some(li) = line_info {
                    if let Some(e) = li.file_entry() {
                        self.populate_ex_cmdline(&format!("git  {}", e.path));
                    } else if let Some(h) = li.commit_hash() {
                        self.populate_ex_cmdline(&format!("git  {h}"));
                    }
                }
            }
            F::Close => {
                if !self.window_close()
                    && let Some(prev) = self.previous_buffer
                {
                    self.switch_buffer(prev);
                }
            }

            // ---------------- Navigation ----------------
            F::PrevItem => {
                let count = self.take_count();
                if let Some(target) = self
                    .git_status_views
                    .get(&id)
                    .and_then(|(_, info)| prev_item_line(info, line, count))
                {
                    self.move_cursor_to_line(id, target);
                }
            }
            F::NextItem => {
                let count = self.take_count();
                if let Some(target) = self
                    .git_status_views
                    .get(&id)
                    .and_then(|(_, info)| next_item_line(info, line, count))
                {
                    self.move_cursor_to_line(id, target);
                }
            }
            F::NextHunkAutoExpand => {
                if matches!(kind, BufferKind::GitDiff { .. }) {
                    self.jump_git_diff_hunk(id, line, true);
                } else {
                    self.fugitive_next_hunk_auto_expand(id, line);
                }
            }
            F::PrevHunkAutoExpand => {
                if matches!(kind, BufferKind::GitDiff { .. }) {
                    self.jump_git_diff_hunk(id, line, false);
                } else {
                    self.fugitive_prev_hunk_auto_expand(id, line);
                }
            }
            F::PrevFile => {
                let count = self.take_count();
                if let Some(target) = self
                    .git_status_views
                    .get(&id)
                    .and_then(|(_, info)| prev_file_line(info, line, count))
                {
                    self.move_cursor_to_line(id, target);
                }
            }
            F::NextFile => {
                let count = self.take_count();
                if let Some(target) = self
                    .git_status_views
                    .get(&id)
                    .and_then(|(_, info)| next_file_line(info, line, count))
                {
                    self.move_cursor_to_line(id, target);
                }
            }
            F::PrevSection => {
                let count = self.take_count();
                if let Some(target) = self
                    .git_status_views
                    .get(&id)
                    .and_then(|(_, info)| prev_section_line(info, line, count))
                {
                    self.move_cursor_to_line(id, target);
                }
            }
            F::NextSection => {
                let count = self.take_count();
                if let Some(target) = self
                    .git_status_views
                    .get(&id)
                    .and_then(|(_, info)| next_section_line(info, line, count))
                {
                    self.move_cursor_to_line(id, target);
                }
            }
            F::GotoUntracked => {
                let count = self.take_count();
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
            F::GotoUnstaged => {
                let count = self.take_count();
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
            F::GotoStaged => {
                let count = self.take_count();
                if let Some(target) = self.git_status_views.get(&id).and_then(|(_, info)| {
                    section_first_item_line(info, &[StatusSection::Staged], count)
                }) {
                    self.move_cursor_to_line(id, target);
                }
            }
            F::GotoUnpushed => {
                let count = self.take_count();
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
            F::GotoUnpulled => {
                let count = self.take_count();
                if let Some(target) = self.git_status_views.get(&id).and_then(|(_, info)| {
                    section_first_item_line(info, &[StatusSection::Unpulled], count)
                }) {
                    self.move_cursor_to_line(id, target);
                }
            }
            F::GotoRecent => {
                let count = self.take_count();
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
            F::OpenGitignore => {
                let raw_count = self.count.take();
                if let Ok(root) = self.resolve_git_root() {
                    let target = git_exclude_path(&root, raw_count.is_some());
                    let _ = self.open_path(target).await;
                }
            }
            F::AddToExclude => {
                let raw_count = self.count.take();
                if let (Ok(root), Some(ref li)) = (self.resolve_git_root(), line_info)
                    && let Some(e) = li.file_entry()
                {
                    match append_to_exclude(&root, &e.path, raw_count.is_some()) {
                        Ok(p) => {
                            self.status_message = format!("Added {} to {}", e.path, p.display());
                            self.refresh_fugitive_status_buffer(id);
                        }
                        Err(err) => self.status_message = format!("Exclude failed: {err}"),
                    }
                }
            }

            // ---------------- Help ----------------
            F::Help => self.show_fugitive_help_overlay(),
            F::HelpCommit => self.show_fugitive_help_section("Commit"),
            F::HelpRevert => self.show_fugitive_help_section("Revert"),
            F::HelpMerge => self.show_fugitive_help_section("Merge"),
            F::HelpBranch => self.show_fugitive_help_section("Branch/Checkout"),
            F::HelpPush => self.show_fugitive_help_section("Push"),
            F::HelpRebase => self.show_fugitive_help_section("Rebase"),
            F::HelpDiff => self.show_fugitive_help_section("Diff"),
            F::HelpStash => self.show_fugitive_help_section("Stash"),

            // ---------------- Commit / Revert / Checkout / Stash ----------------
            F::Commit => {
                if let Ok(root) = self.resolve_git_root() {
                    let has_staged = git_diff_staged(&root, None)
                        .map(|d| !d.trim().is_empty())
                        .unwrap_or(false);
                    let in_merge_or_seq = git_dir(&root).is_some_and(|gdir| {
                        gdir.join("MERGE_HEAD").is_file()
                            || gdir.join("CHERRY_PICK_HEAD").is_file()
                            || gdir.join("REVERT_HEAD").is_file()
                    });
                    if !has_staged && !in_merge_or_seq {
                        self.status_message = "Git commit: nothing staged to commit".into();
                    } else {
                        self.open_git_commit_buffer_with_opts(root, CommitOptions::default());
                    }
                }
            }
            F::CommitAmend => {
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
            F::CommitAmendNoEdit => {
                if let Ok(root) = self.resolve_git_root() {
                    match git_commit_amend_no_edit(&root, false) {
                        Ok(out) => {
                            self.status_message =
                                out.lines().next().unwrap_or("Amended (no edit)").into();
                            self.refresh_fugitive_status_buffer(id);
                        }
                        Err(e) => self.status_message = format!("Amend failed: {e}"),
                    }
                }
            }
            F::CommitReword => {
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
            F::CommitRewordTarget => {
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
            F::CommitFixup => {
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
            F::CommitFixupRebase => {
                if let (Ok(root), Some(hash)) = (self.resolve_git_root(), commit_under_cursor) {
                    match git_commit_fixup(&root, &hash) {
                        Ok(_) => {
                            let up = rebase_upstream_for_commit(&root, &hash);
                            match git_rebase_autosquash(&root, &up) {
                                Ok(_) => {
                                    self.status_message =
                                        format!("Fixup & autosquash rebased onto {up}");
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
            F::CommitSquash => {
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
            F::CommitSquashRebase => {
                if let (Ok(root), Some(hash)) = (self.resolve_git_root(), commit_under_cursor) {
                    match git_commit_squash_no_edit(&root, &hash) {
                        Ok(_) => {
                            let up = rebase_upstream_for_commit(&root, &hash);
                            match git_rebase_autosquash(&root, &up) {
                                Ok(_) => {
                                    self.status_message = format!("Squashed & rebased onto {up}");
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
            F::CommitInstantFixup => {
                if let (Ok(root), Some(hash)) = (self.resolve_git_root(), commit_under_cursor) {
                    self.open_git_commit_buffer_with_opts(
                        root,
                        CommitOptions {
                            fixup: Some(hash),
                            ..Default::default()
                        },
                    );
                } else {
                    self.status_message = "No commit under cursor for cn".into();
                }
            }
            F::CommitVerbose => {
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
            F::CommitVerboseAmend => {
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
            F::CommitResetAuthorAmend => {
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
            F::CommitResetAuthorNoEdit => {
                if let Ok(root) = self.resolve_git_root() {
                    match git_commit_amend_no_edit(&root, true) {
                        Ok(out) => {
                            self.status_message = out
                                .lines()
                                .next()
                                .unwrap_or("Amended (reset author)")
                                .into();
                            self.refresh_fugitive_status_buffer(id);
                        }
                        Err(e) => self.status_message = format!("Amend failed: {e}"),
                    }
                }
            }
            F::CommitResetAuthorReword => {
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
            F::RevertCommit => {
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
                    self.status_message = "No commit under cursor to revert".into();
                }
            }
            F::RevertCommitNoCommit => {
                if let (Ok(root), Some(hash)) = (self.resolve_git_root(), commit_under_cursor) {
                    match git_revert(&root, &hash, true) {
                        Ok(_) => {
                            self.status_message =
                                format!("Reverted {hash} into working tree (--no-commit)");
                            self.refresh_fugitive_status_buffer(id);
                        }
                        Err(e) => self.status_message = format!("Revert failed: {e}"),
                    }
                } else {
                    self.status_message = "No commit under cursor to revert".into();
                }
            }
            F::CheckoutCommit => {
                if let (Ok(root), Some(hash)) = (self.resolve_git_root(), commit_under_cursor) {
                    match git_checkout(&root, &hash) {
                        Ok(_) => {
                            self.status_message = format!("Checked out {hash}");
                            self.git_branch = vee_git::current_branch(&root);
                            self.refresh_fugitive_status_buffer(id);
                        }
                        Err(e) => self.status_message = format!("Checkout failed: {e}"),
                    }
                } else {
                    self.status_message = "No commit under cursor to checkout".into();
                }
            }
            F::StashPush => {
                let raw_count = self.count.take();
                if let Ok(root) = self.resolve_git_root() {
                    let untracked = raw_count == Some(1);
                    let all = raw_count.is_some_and(|c| c >= 2);
                    match git_stash_push(&root, false, false, untracked, all) {
                        Ok(out) => {
                            self.status_message = out.lines().next().unwrap_or("Stashed").into();
                            self.refresh_fugitive_status_buffer(id);
                        }
                        Err(e) => self.status_message = format!("Stash failed: {e}"),
                    }
                }
            }
            F::StashPushWorktree => {
                let raw_count = self.count.take();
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
            F::StashPushAll => {
                if let Ok(root) = self.resolve_git_root() {
                    match git_stash_push(&root, false, false, true, false) {
                        Ok(out) => {
                            self.status_message =
                                out.lines().next().unwrap_or("Stashed all").into();
                            self.refresh_fugitive_status_buffer(id);
                        }
                        Err(e) => self.status_message = format!("Stash failed: {e}"),
                    }
                }
            }
            F::StashPop => {
                let raw_count = self.count.take();
                let stash_idx = match line_info {
                    Some(StatusLineInfo::Stash(ref s)) => s.index,
                    _ => raw_count.unwrap_or(0),
                };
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
            F::StashApply => {
                let raw_count = self.count.take();
                let stash_idx = match line_info {
                    Some(StatusLineInfo::Stash(ref s)) => s.index,
                    _ => raw_count.unwrap_or(0),
                };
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
            F::StashShow => {
                let raw_count = self.count.take();
                let stash_idx = match line_info {
                    Some(StatusLineInfo::Stash(ref s)) => s.index,
                    _ => raw_count.unwrap_or(0),
                };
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
            F::StashDrop => {
                let raw_count = self.count.take();
                let stash_idx = match line_info {
                    Some(StatusLineInfo::Stash(ref s)) => s.index,
                    _ => raw_count.unwrap_or(0),
                };
                if let Ok(root) = self.resolve_git_root() {
                    let target = format!("stash@{{{stash_idx}}}");
                    self.spawn_git_command(
                        root,
                        vec!["stash".into(), "drop".into(), target.clone()],
                        format!("git stash drop {target}"),
                        Some(true),
                        false,
                    );
                }
            }

            // ---------------- Push ----------------
            F::Push => self.fugitive_push(id, PushOptions::default()),
            F::PushSetUpstream => self.fugitive_push(
                id,
                PushOptions {
                    set_upstream: true,
                    ..Default::default()
                },
            ),
            F::PushForceWithLease => self.fugitive_push(
                id,
                PushOptions {
                    force_with_lease: true,
                    ..Default::default()
                },
            ),
            F::PushForce => self.fugitive_push(
                id,
                PushOptions {
                    force: true,
                    ..Default::default()
                },
            ),
            F::PushTags => self.fugitive_push(
                id,
                PushOptions {
                    tags: true,
                    ..Default::default()
                },
            ),

            // ---------------- Rebase ----------------
            F::RebaseContinue => {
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
            F::RebaseSkip => {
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
            F::RebaseAbort => {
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
            F::RebaseEditTodo => {
                if let Ok(root) = self.resolve_git_root()
                    && let Some(gdir) = git_dir(&root)
                {
                    let todo = gdir.join("rebase-merge/git-rebase-todo");
                    if todo.is_file() {
                        let _ = self.open_path(todo).await;
                    } else {
                        self.status_message = "No active rebase todo file".into();
                    }
                }
            }
            F::RebaseAutosquash => {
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
            F::RebaseDrop => {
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
            F::RebaseInteractive => {
                if let Ok(root) = self.resolve_git_root() {
                    let up = commit_under_cursor
                        .as_deref()
                        .map(|h| rebase_upstream_for_commit(&root, h))
                        .unwrap_or_else(|| "@{upstream}".into());
                    self.populate_ex_cmdline(&format!("git rebase -i {up}"));
                }
            }
            F::RebaseInteractiveReword | F::RebaseInteractiveModify => {
                if let Some(hash) = commit_under_cursor {
                    self.populate_ex_cmdline(&format!("git rebase -i {hash}^"));
                }
            }

            // ---------------- Diff ----------------
            F::DiffOpen => {
                if let (Ok(root), Some(ref li)) = (self.resolve_git_root(), line_info)
                    && let Some(e) = li.file_entry()
                {
                    let full_path = root.join(&e.path);
                    let (title, diff) = if e.is_conflict {
                        (
                            e.path.clone(),
                            git_diff(&root, Some(&full_path)).unwrap_or_default(),
                        )
                    } else {
                        match e.section {
                            StatusSection::Staged => (
                                format!("--cached -- {}", e.path),
                                git_diff_staged(&root, Some(&full_path)).unwrap_or_default(),
                            ),
                            StatusSection::Untracked => (
                                e.path.clone(),
                                std::fs::read_to_string(&full_path)
                                    .map(|c| {
                                        c.lines()
                                            .map(|l| format!("+{l}"))
                                            .collect::<Vec<_>>()
                                            .join("\n")
                                    })
                                    .unwrap_or_default(),
                            ),
                            _ => (
                                e.path.clone(),
                                git_diff(&root, Some(&full_path)).unwrap_or_default(),
                            ),
                        }
                    };
                    self.open_git_diff_buffer(root, title, &diff);
                }
            }
            F::DiffClose => {
                if let Some(prev) = self.previous_buffer {
                    self.switch_buffer(prev);
                }
            }

            // ---------------- Visual status actions ----------------
            F::VisualStage
            | F::VisualUnstage
            | F::VisualToggleStage
            | F::VisualDiscard
            | F::VisualInlineDiffToggle
            | F::VisualInlineDiffExpand
            | F::VisualInlineDiffCollapse => {
                self.execute_fugitive_visual_action(id, action);
            }

            // ---------------- Aux buffers: Blame / Log / Object / Grep ----------------
            F::BlameOpenCommit => {
                if let BufferKind::GitBlame { repo_root, .. } = kind {
                    let line_text = self.active().rope.line(line).to_string();
                    if let Some(h) = extract_blame_hash(&line_text)
                        && let Ok(out) = git_show(&repo_root, &h)
                    {
                        self.open_git_object_buffer(repo_root, h, &out, true);
                    }
                }
            }
            F::BlameReblame => {
                if let BufferKind::GitBlame {
                    path, repo_root, ..
                } = kind
                {
                    let line_text = self.active().rope.line(line).to_string();
                    if let Some(h) = extract_blame_hash(&line_text) {
                        self.open_git_blame_buffer(repo_root, path, Some(h), &[]);
                    }
                }
            }
            F::BlameParentTilde => {
                let count = self.take_count();
                if let BufferKind::GitBlame {
                    path, repo_root, ..
                } = kind
                {
                    let line_text = self.active().rope.line(line).to_string();
                    if let Some(h) = extract_blame_hash(&line_text) {
                        self.open_git_blame_buffer(
                            repo_root,
                            path,
                            Some(format!("{h}~{count}")),
                            &[],
                        );
                    }
                }
            }
            F::BlameParentCaret => {
                let count = self.take_count();
                if let BufferKind::GitBlame {
                    path, repo_root, ..
                } = kind
                {
                    let line_text = self.active().rope.line(line).to_string();
                    if let Some(h) = extract_blame_hash(&line_text) {
                        self.open_git_blame_buffer(
                            repo_root,
                            path,
                            Some(format!("{h}^{count}")),
                            &[],
                        );
                    }
                }
            }
            F::BlameCmdlinePrepopulate => {
                let line_text = self.active().rope.line(line).to_string();
                if let Some(h) = extract_blame_hash(&line_text) {
                    self.populate_ex_cmdline(&format!("git  {h}"));
                }
            }
            F::BlameResetParent => {
                let line_text = self.active().rope.line(line).to_string();
                if let Some(h) = extract_blame_hash(&line_text) {
                    self.populate_ex_cmdline(&format!("git reset {h}^"));
                }
            }
            F::LogOpenCommit => {
                if let BufferKind::GitObject { repo_root, .. } = &kind {
                    let diff_text = self.active().text();
                    if let Some(target) = resolve_diff_jump_target(&diff_text, line, None) {
                        self.open_diff_jump_target(repo_root, &target, false).await;
                        return;
                    }
                }
                if let BufferKind::GitLog { repo_root } | BufferKind::GitObject { repo_root, .. } =
                    kind
                    && let Some(hash) = commit_under_cursor
                    && let Ok(out) = git_show(&repo_root, &hash)
                {
                    self.open_git_object_buffer(repo_root, hash, &out, true);
                }
            }
            F::LogResetParent => {
                if let Some(hash) = commit_under_cursor {
                    self.populate_ex_cmdline(&format!("git reset {hash}^"));
                }
            }
            F::GrepOpenLocation => {
                if let BufferKind::GitGrep { repo_root, .. } = kind {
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
                }
            }
        }
    }

    fn collapse_active_selection_to_normal(&mut self) {
        self.mode = Mode::Normal;
        let head = self.active().cursors.primary().head;
        self.active_mut().cursors = CursorSet::single(Cursor::point(head));
    }

    fn sync_open_buffers_after_git_change(&mut self, skip_buf: BufferId) {
        let status_ids: Vec<BufferId> = self
            .buffers
            .iter()
            .filter_map(|(&bid, b)| {
                (bid != skip_buf && matches!(b.kind, BufferKind::GitStatus(_))).then_some(bid)
            })
            .collect();
        for sid in status_ids {
            self.refresh_fugitive_status_buffer(sid);
        }

        let diff_ids: Vec<BufferId> = self
            .buffers
            .iter()
            .filter_map(|(&bid, b)| {
                (bid != skip_buf && matches!(b.kind, BufferKind::GitDiff { .. })).then_some(bid)
            })
            .collect();
        for did in diff_ids {
            let _ = self.reload_fugitive_buffer(did);
        }

        let file_ids: Vec<BufferId> = self
            .buffers
            .iter()
            .filter_map(|(&bid, b)| matches!(b.kind, BufferKind::File(_)).then_some(bid))
            .collect();
        for fid in file_ids {
            self.reload_git_base_and_signs(fid);
        }
    }

    fn jump_git_diff_hunk(&mut self, id: BufferId, cur_line: usize, forward: bool) {
        let Some(buf) = self.buffers.get(&id) else {
            return;
        };
        let total = buf.rope.len_lines();
        let target = if forward {
            ((cur_line + 1)..total).find(|&l| buf.rope.line(l).to_string().starts_with("@@ "))
        } else {
            (0..cur_line)
                .rev()
                .find(|&l| buf.rope.line(l).to_string().starts_with("@@ "))
        };
        if let Some(t) = target {
            self.move_cursor_to_line(id, t);
        }
    }

    pub(crate) fn fugitive_diff_stage_action(
        &mut self,
        id: BufferId,
        action: FugitiveAction,
        visual_range: Option<(usize, usize)>,
    ) {
        use FugitiveAction as F;
        let Some((title, repo_root)) = self.buffers.get(&id).and_then(|b| match &b.kind {
            BufferKind::GitDiff { title, repo_root } => Some((title.clone(), repo_root.clone())),
            _ => None,
        }) else {
            return;
        };

        let is_staged_diff = title
            .split_whitespace()
            .any(|tok| matches!(tok, "--cached" | "--staged"));
        let diff_text = self.buffers.get(&id).map(|b| b.text()).unwrap_or_default();
        let cur_line = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head)
            .0;

        enum Op {
            Stage,
            Unstage,
            Discard,
        }

        let op = match action {
            F::Stage | F::VisualStage => Op::Stage,
            F::Unstage | F::VisualUnstage => Op::Unstage,
            F::ToggleStage | F::VisualToggleStage => {
                if is_staged_diff {
                    Op::Unstage
                } else {
                    Op::Stage
                }
            }
            F::Discard | F::VisualDiscard => Op::Discard,
            _ => return,
        };

        let (cached, reverse, verb_ok, verb_err) = match op {
            Op::Stage => {
                if is_staged_diff {
                    if visual_range.is_some() {
                        self.collapse_active_selection_to_normal();
                    }
                    self.status_message = "Diff is already staged (use u to unstage)".into();
                    return;
                }
                (true, false, "Staged", "Stage")
            }
            Op::Unstage => {
                if !is_staged_diff {
                    if visual_range.is_some() {
                        self.collapse_active_selection_to_normal();
                    }
                    self.status_message = "Diff is unstaged (use s to stage)".into();
                    return;
                }
                (true, true, "Unstaged", "Unstage")
            }
            Op::Discard => (is_staged_diff, true, "Discarded", "Discard"),
        };

        let patch = if let Some((sl, el)) = visual_range {
            extract_diff_patch_for_range(&diff_text, sl, el, reverse)
        } else {
            extract_diff_hunk_at_line(&diff_text, cur_line)
        };

        let Some(patch) = patch else {
            if visual_range.is_some() {
                self.collapse_active_selection_to_normal();
                self.status_message = "No changed lines selected".into();
            } else {
                self.status_message = "No diff hunk at cursor".into();
            }
            return;
        };

        if visual_range.is_some() {
            self.collapse_active_selection_to_normal();
        }

        match apply_patch(&repo_root, &patch, cached, reverse) {
            Ok(()) => {
                let _ = self.reload_fugitive_buffer(id);
                self.sync_open_buffers_after_git_change(id);
                self.status_message = if visual_range.is_some() {
                    format!("{verb_ok} selected diff lines")
                } else {
                    format!("{verb_ok} hunk")
                };
            }
            Err(e) => {
                self.set_status_error(format!("{verb_err} hunk failed: {e}"));
            }
        }
    }

    pub(crate) fn execute_fugitive_visual_action(&mut self, id: BufferId, action: FugitiveAction) {
        use FugitiveAction as F;
        let (start_char, end_char) = self.active().cursors.primary().range();
        let len = self.active().rope.len_chars();
        let start_line = self.active().rope.char_to_line(start_char.min(len));
        let end_line = self.active().rope.char_to_line(end_char.min(len));

        if matches!(
            self.buffers.get(&id).map(|b| &b.kind),
            Some(BufferKind::GitDiff { .. })
        ) {
            self.fugitive_diff_stage_action(id, action, Some((start_line, end_line)));
            return;
        }

        // Partition selected lines into whole-file entries (where the `File` header line itself
        // is selected) vs. inline-diff hunk selections (where only `DiffHunkHeader`/`DiffLine`
        // lines of a file are selected).
        struct FileHunkSelection {
            entry: vee_git::StatusEntry,
            /// `hunk_index -> (raw_patch, selected_body_line_indices, selected_text_lines)`
            /// Empty `selected_body_line_indices` means only the `@@` header was selected -> full hunk.
            hunks: std::collections::BTreeMap<
                usize,
                (String, std::collections::BTreeSet<usize>, Vec<String>),
            >,
        }

        let mut whole_file_keys = std::collections::HashSet::new();
        let mut whole_files: Vec<vee_git::StatusEntry> = Vec::new();
        let mut all_file_entries: Vec<vee_git::StatusEntry> = Vec::new();
        let mut all_seen = std::collections::HashSet::new();
        let mut hunk_order: Vec<(StatusSection, String)> = Vec::new();
        let mut hunk_map: std::collections::HashMap<(StatusSection, String), FileHunkSelection> =
            std::collections::HashMap::new();

        if let Some((_, info)) = self.git_status_views.get(&id) {
            let buf_rope = self.buffers.get(&id).map(|b| &b.rope);
            for l in start_line..=end_line {
                let Some(li) = info.get(l) else {
                    continue;
                };
                if let Some(e) = li.file_entry() {
                    let key = (e.section, e.path.clone());
                    if all_seen.insert(key) {
                        all_file_entries.push(e.clone());
                    }
                }
                match li {
                    StatusLineInfo::File(e) => {
                        let key = (e.section, e.path.clone());
                        if whole_file_keys.insert(key) {
                            whole_files.push(e.clone());
                        }
                    }
                    StatusLineInfo::DiffHunkHeader {
                        entry,
                        hunk_index,
                        patch,
                        ..
                    } => {
                        let key = (entry.section, entry.path.clone());
                        if !hunk_map.contains_key(&key) {
                            hunk_order.push(key.clone());
                        }
                        let sel = hunk_map.entry(key).or_insert_with(|| FileHunkSelection {
                            entry: entry.clone(),
                            hunks: std::collections::BTreeMap::new(),
                        });
                        sel.hunks.entry(*hunk_index).or_insert_with(|| {
                            (patch.clone(), std::collections::BTreeSet::new(), Vec::new())
                        });
                    }
                    StatusLineInfo::DiffLine {
                        entry,
                        hunk_index,
                        line_index,
                        patch,
                        ..
                    } => {
                        let key = (entry.section, entry.path.clone());
                        if !hunk_map.contains_key(&key) {
                            hunk_order.push(key.clone());
                        }
                        let sel = hunk_map.entry(key).or_insert_with(|| FileHunkSelection {
                            entry: entry.clone(),
                            hunks: std::collections::BTreeMap::new(),
                        });
                        let h = sel.hunks.entry(*hunk_index).or_insert_with(|| {
                            (patch.clone(), std::collections::BTreeSet::new(), Vec::new())
                        });
                        h.1.insert(*line_index);
                        if let Some(rope) = buf_rope
                            && l < rope.len_lines()
                        {
                            let raw_line = rope.line(l).to_string();
                            h.2.push(raw_line.trim_end_matches(&['\r', '\n'][..]).to_string());
                        }
                    }
                    _ => {}
                }
            }
        }

        // Remove any file from `hunk_map` if its `File` header line was also selected
        // (whole-file selection takes precedence for that file).
        hunk_order.retain(|k| !whole_file_keys.contains(k));

        match action {
            F::VisualStage | F::VisualUnstage | F::VisualToggleStage => {
                let mut files_done = 0usize;
                let mut hunks_done = 0usize;
                let mut last_err: Option<String> = None;

                for e in &whole_files {
                    let applicable = match action {
                        F::VisualStage => matches!(
                            e.section,
                            StatusSection::Unstaged | StatusSection::Untracked
                        ),
                        F::VisualUnstage => {
                            e.section == StatusSection::Staged
                                || (e.section == StatusSection::Unstaged && e.code == 'A')
                        }
                        F::VisualToggleStage => matches!(
                            e.section,
                            StatusSection::Staged
                                | StatusSection::Unstaged
                                | StatusSection::Untracked
                        ),
                        _ => false,
                    };
                    if !applicable {
                        continue;
                    }
                    if let Some((view, _)) = self.git_status_views.get_mut(&id) {
                        let res = match action {
                            F::VisualStage => view.stage_entry(e),
                            F::VisualUnstage => view.unstage_entry(e),
                            F::VisualToggleStage => view.toggle_stage(e),
                            _ => Ok(()),
                        };
                        match res {
                            Ok(()) => files_done += 1,
                            Err(err) => last_err = Some(err.to_string()),
                        }
                    }
                }

                for key in &hunk_order {
                    let Some(sel) = hunk_map.get(key) else {
                        continue;
                    };
                    if sel.entry.is_conflict {
                        last_err = Some(
                            "Cannot apply conflict hunk; stage the file with s or use 2X/3X".into(),
                        );
                        continue;
                    }
                    let do_unstage = match action {
                        F::VisualStage => {
                            if sel.entry.section == StatusSection::Staged {
                                continue;
                            }
                            false
                        }
                        F::VisualUnstage => {
                            if sel.entry.section != StatusSection::Staged {
                                continue;
                            }
                            true
                        }
                        F::VisualToggleStage => sel.entry.section == StatusSection::Staged,
                        _ => false,
                    };

                    // Untracked inline diff (empty `patch`): build a new-file patch for selected
                    // lines, or stage the full file when only the `@@` header is selected.
                    if sel.entry.section == StatusSection::Untracked {
                        let all_selected_lines: Vec<&str> = sel
                            .hunks
                            .values()
                            .flat_map(|(_, _, text_lines)| text_lines.iter().map(String::as_str))
                            .collect();
                        let res = if all_selected_lines.is_empty() {
                            if let Some((view, _)) = self.git_status_views.get_mut(&id) {
                                view.stage_entry(&sel.entry)
                            } else {
                                Ok(())
                            }
                        } else if let Some(patch) =
                            build_new_file_patch(&sel.entry.path, &all_selected_lines)
                        {
                            if let Some((view, _)) = self.git_status_views.get_mut(&id) {
                                view.stage_hunk_patch(&sel.entry, &patch)
                            } else {
                                Ok(())
                            }
                        } else {
                            continue;
                        };
                        match res {
                            Ok(()) => hunks_done += 1,
                            Err(err) => last_err = Some(err.to_string()),
                        }
                        continue;
                    }

                    let specs: Vec<(&str, Option<std::collections::BTreeSet<usize>>)> = sel
                        .hunks
                        .values()
                        .map(|(raw, indices, _)| {
                            let filter = if indices.is_empty() {
                                None
                            } else {
                                Some(indices.clone())
                            };
                            (raw.as_str(), filter)
                        })
                        .collect();

                    let Some(combined_patch) = combine_file_hunk_patches(&specs, do_unstage) else {
                        continue;
                    };

                    if let Some((view, _)) = self.git_status_views.get_mut(&id) {
                        let res = if do_unstage {
                            view.unstage_hunk_patch(&sel.entry, &combined_patch)
                        } else {
                            view.stage_hunk_patch(&sel.entry, &combined_patch)
                        };
                        match res {
                            Ok(()) => hunks_done += 1,
                            Err(err) => last_err = Some(err.to_string()),
                        }
                    }
                }

                if let Some(err) = last_err {
                    self.rerender_fugitive_status_buffer(id, Some(start_line));
                    self.collapse_active_selection_to_normal();
                    self.sync_open_buffers_after_git_change(id);
                    let verb = match action {
                        F::VisualUnstage => "Unstage",
                        _ => "Stage",
                    };
                    self.set_status_error(format!("{verb} failed: {err}"));
                } else if files_done == 0 && hunks_done == 0 {
                    self.collapse_active_selection_to_normal();
                    self.status_message = "No changed lines selected".into();
                } else {
                    self.rerender_fugitive_status_buffer(id, Some(start_line));
                    self.collapse_active_selection_to_normal();
                    self.sync_open_buffers_after_git_change(id);
                    let verb = match action {
                        F::VisualStage => "Staged",
                        F::VisualUnstage => "Unstaged",
                        _ => "Updated",
                    };
                    self.status_message = match (files_done, hunks_done) {
                        (f, 0) => format!("{verb} {f} file(s)"),
                        (0, 1) => format!("{verb} selected hunk"),
                        (0, h) => format!("{verb} hunks in {h} file(s)"),
                        (f, h) => format!("{verb} {f} file(s) and hunks in {h} file(s)"),
                    };
                }
            }
            F::VisualInlineDiffToggle | F::VisualInlineDiffExpand | F::VisualInlineDiffCollapse => {
                let mode = match action {
                    F::VisualInlineDiffExpand => Some(true),
                    F::VisualInlineDiffCollapse => Some(false),
                    _ => None,
                };
                if let Some((view, _)) = self.git_status_views.get_mut(&id) {
                    for e in &all_file_entries {
                        match mode {
                            Some(true) => view.expand_inline_diff(e),
                            Some(false) => view.collapse_inline_diff(e),
                            None => view.toggle_inline_diff(e),
                        }
                    }
                }
                self.rerender_fugitive_status_buffer(id, Some(start_line));
                self.collapse_active_selection_to_normal();
            }
            F::VisualDiscard => {
                let raw_count = self.count.take();
                if whole_files.is_empty() && hunk_order.is_empty() {
                    let reset_commit = self.git_status_views.get(&id).and_then(|(_, info)| {
                        (start_line..=end_line)
                            .filter_map(|l| match info.get(l)? {
                                StatusLineInfo::Commit(c) => Some(format!("{}^", c.hash)),
                                _ => None,
                            })
                            .next_back()
                    });
                    self.collapse_active_selection_to_normal();
                    if let Some(target) = reset_commit {
                        self.populate_ex_cmdline(&format!("git reset {target}"));
                    }
                    return;
                }
                let mut files_done = 0usize;
                let mut hunks_done = 0usize;
                let mut last_err: Option<String> = None;
                for e in &whole_files {
                    if let Some((view, _)) = self.git_status_views.get_mut(&id) {
                        match view.discard_entry_with_count(e, raw_count) {
                            Ok(()) => files_done += 1,
                            Err(err) => last_err = Some(err.to_string()),
                        }
                    }
                }
                for key in &hunk_order {
                    let Some(sel) = hunk_map.get(key) else {
                        continue;
                    };
                    if sel.entry.is_conflict {
                        last_err = Some(
                            "Cannot apply conflict hunk; use 2X for --ours or 3X for --theirs"
                                .into(),
                        );
                        continue;
                    }
                    let specs: Vec<(&str, Option<std::collections::BTreeSet<usize>>)> = sel
                        .hunks
                        .values()
                        .map(|(raw, indices, _)| {
                            let filter = if indices.is_empty() {
                                None
                            } else {
                                Some(indices.clone())
                            };
                            (raw.as_str(), filter)
                        })
                        .collect();
                    let Some(combined_patch) = combine_file_hunk_patches(&specs, true) else {
                        continue;
                    };
                    if let Some((view, _)) = self.git_status_views.get_mut(&id) {
                        match view.discard_hunk_patch(&sel.entry, &combined_patch) {
                            Ok(()) => hunks_done += 1,
                            Err(err) => last_err = Some(err.to_string()),
                        }
                    }
                }
                self.rerender_fugitive_status_buffer(id, Some(start_line));
                self.collapse_active_selection_to_normal();
                self.sync_open_buffers_after_git_change(id);
                if let Some(err) = last_err {
                    self.set_status_error(format!("Discard failed: {err}"));
                } else if files_done == 0 && hunks_done == 0 {
                    self.status_message = "No changed lines selected".into();
                } else if hunks_done > 0 && files_done == 0 {
                    self.status_message = "Discarded selected hunk".into();
                } else {
                    self.status_message = format!("Discarded {files_done} file(s)");
                }
            }
            _ => {}
        }
    }

    // =========================================================================
    // Ex commands (`:Git <command>`)
    // =========================================================================

    pub(crate) async fn execute_fugitive_ex_command(&mut self, cmd: &str, arg: &str) -> bool {
        let (base_cmd, bang) = match cmd.strip_suffix('!') {
            Some(c) => (c, true),
            None => (cmd, false),
        };

        match base_cmd {
            "git" => {
                self.execute_git_subcommand(arg, bang).await;
                true
            }
            _ => false,
        }
    }

    async fn execute_git_subcommand(&mut self, arg: &str, bang: bool) {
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
        let rest_joined = rest.join(" ");

        match subcmd {
            "status" if rest.is_empty() => {
                let _ = self.open_git_status();
            }
            "write" => {
                self.save_active_buffer(None).await;
                if let Some(path) = self.active().kind.file_path().map(PathBuf::from) {
                    let target = if rest_joined.is_empty() {
                        path
                    } else {
                        root.join(&rest_joined)
                    };
                    match git_write(&root, &target) {
                        Ok(_) => {
                            self.reload_git_base_and_signs(self.active_buffer);
                            self.status_message = format!("Git write: staged {}", target.display());
                        }
                        Err(e) => self.status_message = format!("Git write error: {e}"),
                    }
                }
            }
            "wq" => {
                self.save_active_buffer(None).await;
                if let Some(path) = self.active().kind.file_path().map(PathBuf::from) {
                    let target = if rest_joined.is_empty() {
                        path
                    } else {
                        root.join(&rest_joined)
                    };
                    match git_write(&root, &target) {
                        Ok(_) => {
                            self.reload_git_base_and_signs(self.active_buffer);
                            self.status_message = format!("Git wq: staged {}", target.display());
                            if !self.window_close()
                                && let Some(prev) = self.previous_buffer
                            {
                                self.switch_buffer(prev);
                            }
                        }
                        Err(e) => self.status_message = format!("Git wq error: {e}"),
                    }
                }
            }
            "read" => {
                let current_file = self.active().kind.file_path().map(PathBuf::from);
                let res = if rest_joined.is_empty() {
                    match current_file.as_deref() {
                        Some(p) => git_read(&root, p),
                        None => Err(anyhow::anyhow!("No file in current buffer")),
                    }
                } else {
                    resolve_fugitive_object(&root, &rest_joined, current_file.as_deref()).map(|o| {
                        match o {
                            ResolvedFugitiveObject::GitObject { content, .. } => content,
                            ResolvedFugitiveObject::WorktreeFile(p) => {
                                std::fs::read_to_string(p).unwrap_or_default()
                            }
                            ResolvedFugitiveObject::Status => String::new(),
                        }
                    })
                };
                match res {
                    Ok(orig) => {
                        let tx = vee_format::diff_to_transaction(&self.active().text(), &orig);
                        self.apply_tx(tx, "Git read", Assoc::Before);
                        self.status_message = "Git read: restored content".into();
                    }
                    Err(e) => self.status_message = format!("Git read error: {e}"),
                }
            }
            "edit" => {
                self.open_fugitive_object_with_split(root, &rest_joined, None)
                    .await;
            }
            "split" => {
                self.open_fugitive_object_with_split(
                    root,
                    &rest_joined,
                    Some((SplitDirection::Horizontal, SplitPlacement::Before)),
                )
                .await;
            }
            "vsplit" => {
                self.open_fugitive_object_with_split(
                    root,
                    &rest_joined,
                    Some((SplitDirection::Vertical, SplitPlacement::Before)),
                )
                .await;
            }
            "diffsplit" | "vdiffsplit" | "hdiffsplit" => {
                let dir = if subcmd == "hdiffsplit" {
                    SplitDirection::Horizontal
                } else {
                    SplitDirection::Vertical
                };
                let spec = if rest_joined.is_empty() {
                    ":0:%"
                } else {
                    rest_joined.as_str()
                };
                self.open_fugitive_object_with_split(
                    root,
                    spec,
                    Some((dir, SplitPlacement::Before)),
                )
                .await;
            }
            "mergetool" => {
                let unmerged =
                    run_git(&root, &["diff", "--name-only", "--diff-filter=U"]).unwrap_or_default();
                let first = unmerged.lines().map(str::trim).find(|l| !l.is_empty());
                if let Some(rel) = first {
                    let target = root.join(rel);
                    if self.open_path(&target).await.is_ok() {
                        // Open 3-way merge view: `:2:%` (ours, left) | worktree | `:3:%` (theirs, right)
                        let worktree_win = self.windows.active_window().id;
                        self.open_fugitive_object_with_split(
                            root.clone(),
                            ":2:%",
                            Some((SplitDirection::Vertical, SplitPlacement::Before)),
                        )
                        .await;
                        self.windows.focus_window(worktree_win);
                        self.sync_active_buffer_from_window();
                        self.open_fugitive_object_with_split(
                            root,
                            ":3:%",
                            Some((SplitDirection::Vertical, SplitPlacement::After)),
                        )
                        .await;
                        self.windows.focus_window(worktree_win);
                        self.sync_active_buffer_from_window();
                        self.status_message = format!("Git mergetool: 3-way view for {rel}");
                    }
                } else {
                    self.status_message = "Git mergetool: no unmerged conflicts".into();
                }
            }
            "move" => {
                if !rest_joined.is_empty()
                    && let Some(path) = self.active().kind.file_path().map(PathBuf::from)
                {
                    let dst = root.join(&rest_joined);
                    match git_move_force(&root, &path, &dst, bang) {
                        Ok(_) => {
                            self.active_mut().kind = BufferKind::File(dst);
                            self.status_message = format!("Git move -> {rest_joined}");
                        }
                        Err(e) => self.status_message = format!("Git move error: {e}"),
                    }
                }
            }
            "rename" => {
                if !rest_joined.is_empty()
                    && let Some(path) = self.active().kind.file_path().map(PathBuf::from)
                {
                    let dst = path.parent().unwrap_or(Path::new(&root)).join(&rest_joined);
                    match git_move_force(&root, &path, &dst, bang) {
                        Ok(_) => {
                            self.active_mut().kind = BufferKind::File(dst.clone());
                            self.status_message = format!("Git rename -> {}", dst.display());
                        }
                        Err(e) => self.status_message = format!("Git rename error: {e}"),
                    }
                }
            }
            "delete" => {
                if let Some(path) = self.active().kind.file_path().map(PathBuf::from) {
                    match git_delete_opts(&root, &path, bang, false) {
                        Ok(_) => {
                            self.status_message = format!("Git delete: removed {}", path.display());
                            if let Some(prev) = self.previous_buffer {
                                self.switch_buffer(prev);
                            }
                        }
                        Err(e) => self.status_message = format!("Git delete error: {e}"),
                    }
                }
            }
            "cd" => {
                let target = if rest_joined.is_empty() {
                    root
                } else {
                    root.join(&rest_joined)
                };
                if target.is_dir() {
                    self.workspace_root = target.clone();
                    self.status_message = format!("cd {}", target.display());
                } else {
                    self.status_message = format!("Not a directory: {}", target.display());
                }
            }
            "browse" => {
                let path = self.active().kind.file_path().map(PathBuf::from);
                let line_1based = Some(
                    self.active()
                        .cursor_line_col(self.active().cursors.primary().head)
                        .0
                        + 1,
                );
                let remote_override = rest_joined.strip_prefix('@');
                match build_browse_url(&root, path.as_deref(), line_1based, remote_override) {
                    Ok(url) => {
                        if bang {
                            self.registers
                                .set_yank(None, RegisterContent::charwise(url.clone()));
                            self.status_message = format!("Copied URL: {url}");
                        } else {
                            #[cfg(target_os = "windows")]
                            {
                                let _ = std::process::Command::new("cmd")
                                    .args(["/C", "start", "", &url])
                                    .spawn();
                            }
                            #[cfg(not(target_os = "windows"))]
                            {
                                let opener = if cfg!(target_os = "macos") {
                                    "open"
                                } else {
                                    "xdg-open"
                                };
                                let _ = std::process::Command::new(opener).arg(&url).spawn();
                            }
                            self.status_message = format!("Git browse: {url}");
                        }
                    }
                    Err(e) => self.status_message = format!("Git browse error: {e}"),
                }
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
                let args: Vec<String> = tokens.iter().map(|s| (*s).to_string()).collect();
                let title = format!("git {trimmed}");
                self.spawn_git_command(root, args, title, Some(true), true);
            }
            "diff" | "difftool" => {
                if rest.is_empty() {
                    let path = self.active().kind.file_path().map(PathBuf::from);
                    match git_diff(&root, path.as_deref()) {
                        Ok(out) => {
                            let title = path
                                .as_deref()
                                .map(|p| {
                                    vee_core::path::strip_prefix_normalized(p, &root)
                                        .or_else(|| {
                                            let canon_root =
                                                vee_core::path::canonicalize_path(&root);
                                            let canon_p = vee_core::path::canonicalize_path(p);
                                            vee_core::path::strip_prefix_normalized(
                                                &canon_p,
                                                &canon_root,
                                            )
                                        })
                                        .map(|rel| vee_core::path::display_path(&rel))
                                        .unwrap_or_else(|| {
                                            p.file_name()
                                                .map(|n| n.to_string_lossy().into_owned())
                                                .unwrap_or_else(|| "repo".into())
                                        })
                                })
                                .unwrap_or_else(|| "repo".into());
                            self.open_git_diff_buffer(root, title, &out);
                        }
                        Err(e) => self.set_status_error(format!("Git diff error: {e}")),
                    }
                } else {
                    let mut diff_args = vec!["diff"];
                    diff_args.extend_from_slice(rest);
                    match run_git(&root, &diff_args) {
                        Ok(out) => self.open_git_diff_buffer(root, rest.join(" "), &out),
                        Err(e) => self.set_status_error(format!("{e}")),
                    }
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
                if rest.is_empty() {
                    self.status_message = "Usage: :Git grep <pattern>".into();
                } else {
                    self.open_git_grep_buffer(root, rest);
                }
            }
            "push" => {
                let args: Vec<String> = tokens.iter().map(|s| (*s).to_string()).collect();
                let label = if rest.is_empty() {
                    "git push".to_string()
                } else {
                    format!("git push {}", rest.join(" "))
                };
                self.spawn_git_push_args(root, args, label);
            }
            _ => {
                let args: Vec<String> = tokens.iter().map(|s| (*s).to_string()).collect();
                let auto_close = if paginate { Some(false) } else { None };
                self.spawn_git_command(root, args, format!("git {trimmed}"), auto_close, true);
            }
        }
    }

    // =========================================================================
    // Internal helpers for status actions & help overlay
    // =========================================================================

    fn spawn_git_push_args(&mut self, root: PathBuf, args: Vec<String>, label: String) {
        self.spawn_git_command(root, args, label, Some(true), false);
    }

    fn fugitive_push(&mut self, _id: BufferId, opts: PushOptions) {
        let Ok(root) = self.resolve_git_root() else {
            self.status_message = "Not inside a git repository".into();
            return;
        };
        let mut args: Vec<String> = vec!["push".into()];
        if opts.force_with_lease {
            args.push("--force-with-lease".into());
        } else if opts.force {
            args.push("--force".into());
        }
        if opts.set_upstream {
            args.push("-u".into());
        }
        if opts.tags {
            args.push("--tags".into());
        }
        if let Some(ref remote) = opts.remote {
            args.push(remote.clone());
            if let Some(ref refspec) = opts.refspec {
                args.push(refspec.clone());
            }
        } else if opts.set_upstream {
            args.push("origin".into());
            args.push("HEAD".into());
        }
        let label = format!("git {}", args.join(" "));
        self.spawn_git_command(root, args, label, Some(true), false);
    }

    pub(crate) fn fugitive_stage_at_line(
        &mut self,
        id: BufferId,
        line_info: Option<StatusLineInfo>,
    ) {
        let Some(li) = line_info else { return };
        match li {
            StatusLineInfo::SectionHeading { section, .. } => {
                if matches!(section, StatusSection::Untracked | StatusSection::Unstaged)
                    && let Some((view, _)) = self.git_status_views.get_mut(&id)
                {
                    match view.stage_section(section) {
                        Ok(()) => {
                            self.rerender_fugitive_status_buffer(id, None);
                            self.sync_open_buffers_after_git_change(id);
                            self.status_message = format!("Staged section {section:?}");
                        }
                        Err(e) => self.set_status_error(format!("Stage section failed: {e}")),
                    }
                }
            }
            StatusLineInfo::DiffHunkHeader { entry, patch, .. }
            | StatusLineInfo::DiffLine { entry, patch, .. } => {
                if entry.section != StatusSection::Staged
                    && let Some((view, _)) = self.git_status_views.get_mut(&id)
                {
                    match view.stage_hunk_patch(&entry, &patch) {
                        Ok(()) => {
                            self.rerender_fugitive_status_buffer(id, None);
                            self.sync_open_buffers_after_git_change(id);
                            self.status_message = format!("Staged hunk in {}", entry.path);
                        }
                        Err(e) => self.set_status_error(format!("Stage hunk failed: {e}")),
                    }
                }
            }
            StatusLineInfo::File(e) => {
                if matches!(
                    e.section,
                    StatusSection::Unstaged | StatusSection::Untracked
                ) && let Some((view, _)) = self.git_status_views.get_mut(&id)
                {
                    match view.stage_entry(&e) {
                        Ok(()) => {
                            self.rerender_fugitive_status_buffer(id, None);
                            self.sync_open_buffers_after_git_change(id);
                            self.status_message = format!("Staged {}", e.path);
                        }
                        Err(err) => self.set_status_error(format!("Stage failed: {err}")),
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
                if section == StatusSection::Staged
                    && let Some((view, _)) = self.git_status_views.get_mut(&id)
                {
                    match view.unstage_section(section) {
                        Ok(()) => {
                            self.rerender_fugitive_status_buffer(id, None);
                            self.sync_open_buffers_after_git_change(id);
                            self.status_message = "Unstaged all staged files".into();
                        }
                        Err(e) => self.set_status_error(format!("Unstage section failed: {e}")),
                    }
                }
            }
            StatusLineInfo::DiffHunkHeader { entry, patch, .. }
            | StatusLineInfo::DiffLine { entry, patch, .. } => {
                if entry.section == StatusSection::Staged
                    && let Some((view, _)) = self.git_status_views.get_mut(&id)
                {
                    match view.unstage_hunk_patch(&entry, &patch) {
                        Ok(()) => {
                            self.rerender_fugitive_status_buffer(id, None);
                            self.sync_open_buffers_after_git_change(id);
                            self.status_message = format!("Unstaged hunk in {}", entry.path);
                        }
                        Err(e) => self.set_status_error(format!("Unstage hunk failed: {e}")),
                    }
                }
            }
            StatusLineInfo::File(e) => {
                let can_unstage = e.section == StatusSection::Staged
                    || (e.section == StatusSection::Unstaged && e.code == 'A');
                if can_unstage && let Some((view, _)) = self.git_status_views.get_mut(&id) {
                    match view.unstage_entry(&e) {
                        Ok(()) => {
                            self.rerender_fugitive_status_buffer(id, None);
                            self.sync_open_buffers_after_git_change(id);
                            self.status_message = format!("Unstaged {}", e.path);
                        }
                        Err(err) => self.set_status_error(format!("Unstage failed: {err}")),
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
                    match view.toggle_stage(&e) {
                        Ok(()) => {
                            self.rerender_fugitive_status_buffer(id, None);
                            self.sync_open_buffers_after_git_change(id);
                        }
                        Err(err) => self.set_status_error(format!("Toggle stage failed: {err}")),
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
                            self.sync_open_buffers_after_git_change(id);
                            self.status_message = format!("Discarded hunk in {}", entry.path);
                        }
                        Err(e) => self.set_status_error(format!("Discard hunk failed: {e}")),
                    }
                }
            }
            StatusLineInfo::File(e) => {
                if let Some((view, _)) = self.git_status_views.get_mut(&id) {
                    match view.discard_entry_with_count(&e, raw_count) {
                        Ok(()) => {
                            self.rerender_fugitive_status_buffer(id, None);
                            self.sync_open_buffers_after_git_change(id);
                            self.status_message = format!("Discarded {}", e.path);
                        }
                        Err(err) => self.set_status_error(format!("Discard failed: {err}")),
                    }
                }
            }
            StatusLineInfo::Commit(c) => {
                self.populate_ex_cmdline(&format!("git reset {}^", c.hash));
            }
            StatusLineInfo::SectionHeading {
                section: StatusSection::Unpushed | StatusSection::Unpulled,
                title,
            } => {
                let target = title
                    .strip_prefix("Unpushed to ")
                    .or_else(|| title.strip_prefix("Unpulled from "))
                    .and_then(|rest| rest.split_whitespace().next())
                    .filter(|r| !r.is_empty() && *r != "*");
                if let Some(target_ref) = target {
                    self.populate_ex_cmdline(&format!("git reset {target_ref}"));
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
                        !matches!(
                            b.kind,
                            BufferKind::GitStatus(_) | BufferKind::UndoTree { .. }
                        )
                    })
        });
        if let Some(wid) = fallback {
            self.windows.active = wid;
            self.sync_active_buffer_from_window();
        }
    }

    async fn open_diff_jump_target(
        &mut self,
        repo_root: &Path,
        target: &DiffJumpTarget,
        focus_below: bool,
    ) {
        let full_path = repo_root.join(&target.path);
        if !full_path.is_file() {
            self.status_message = format!("File no longer exists: {}", target.path);
            return;
        }
        if focus_below {
            self.focus_window_below_fugitive();
        }
        if let Ok(opened) = self.open_path(full_path).await {
            self.move_cursor_to_line(opened, target.line);
        }
    }

    async fn fugitive_open_diff_buffer_location(
        &mut self,
        repo_root: &Path,
        title: &str,
        cursor_line: usize,
    ) {
        let fallback_path = if title.is_empty() || title == "repo" {
            None
        } else if let Some((_, rhs)) = title.rsplit_once(" -- ") {
            let trimmed = rhs.trim();
            (!trimmed.is_empty()).then_some(trimmed)
        } else if !title.starts_with('-') {
            Some(title)
        } else {
            None
        };
        let diff_text = self.active().text();
        if let Some(target) = resolve_diff_jump_target(&diff_text, cursor_line, fallback_path) {
            self.open_diff_jump_target(repo_root, &target, false).await;
        }
    }

    async fn fugitive_open_line_info(&mut self, line_info: Option<StatusLineInfo>) {
        let Some(li) = line_info else { return };
        let Ok(root) = self.resolve_git_root() else {
            return;
        };
        match li {
            StatusLineInfo::File(e) => {
                let full_path = root.join(&e.path);
                if !full_path.is_file() {
                    self.status_message = format!("File no longer exists: {}", e.path);
                    return;
                }
                self.focus_window_below_fugitive();
                let _ = self.open_path(full_path).await;
            }
            StatusLineInfo::DiffHunkHeader {
                entry: e,
                target_line,
                ..
            }
            | StatusLineInfo::DiffLine {
                entry: e,
                target_line,
                ..
            } => {
                let target = DiffJumpTarget {
                    path: e.path,
                    line: target_line,
                };
                self.open_diff_jump_target(&root, &target, true).await;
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
                .find_map(|(i, li)| {
                    matches!(li, StatusLineInfo::DiffHunkHeader { .. }).then_some(i)
                })
        });
        if let Some(h) = next_hunk {
            self.move_cursor_to_line(id, h);
            return;
        }
        // Otherwise expand next file and jump to its first hunk (or the file line)
        let next_file = self.git_status_views.get(&id).and_then(|(_, info)| {
            info.iter()
                .enumerate()
                .skip(cur_line + 1)
                .find_map(|(i, li)| {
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
        self.set_popup_overlay(
            format!("vim-fugitive: {section} maps (press Esc/q to close)"),
            lines,
        );
    }

    pub(crate) fn show_fugitive_help_overlay(&mut self) {
        self.set_popup_overlay(
            "vim-fugitive Help (press Esc/q to close)",
            vec![
                "Staging:   s=stage  u=unstage  -=toggle  U=unstage all  X=discard (2X=ours 3X=theirs)".into(),
                "Diffs:     ==toggle  >=expand  <=collapse  dd/dv/ds=diff  I=intent-to-add".into(),
                "Open/Nav:  <CR>/o=open  (/)=prev/next item  [c/]c=prev/next hunk  [[/]]=sections".into(),
                "Jumps:     gu=untracked  gU=unstaged  gs=staged  gp=unpushed  gP=unpulled  gr=rebasing".into(),
                "Commit:    cc=commit  cvc=verbose  ca=amend  ce=no-edit  cw=reword  cf/cs/cF/cS/cn".into(),
                "Push:      pp=push  pu=set-upstream  pf=force-with-lease  pF=force  pt=tags  p<Space>=:Git push".into(),
                "Ops:       crc/crn=revert  coo=checkout  czz/czp/cza/czv=stash  rr/rs/ra/rf/rd=rebase".into(),
                "Misc:      gi/gI=exclude(.gitignore with count)  .=cmdline  R=refresh  gq/q=close".into(),
                "Commands:  :Git [status|diff|blame|log|grep|edit|read|write|move|rename|delete|browse|cd|...]".into(),
            ],
        );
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
    for prefix in ["git! ", "git "] {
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
            (
                "--force-with-lease",
                "Force push safely if remote matches expected",
            ),
            ("--force", "Force update remote refs"),
            ("--set-upstream", "Set upstream tracking reference"),
            ("--tags", "Push all tags"),
            ("--delete", "Delete remote ref"),
            (
                "--dry-run",
                "Do everything except actually send the updates",
            ),
        ],
        "pull" => &[
            ("--rebase", "Rebase the current branch on top of upstream"),
            (
                "--ff-only",
                "Refuse to merge unless fast-forward is possible",
            ),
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
            (
                "--fixup=",
                "Construct a commit message for rebase --autosquash",
            ),
            ("--no-verify", "Bypass pre-commit and commit-msg hooks"),
        ],
        "rebase" => &[
            ("--interactive", "Make a list of commits to be rebased"),
            (
                "--continue",
                "Restart the rebasing process after resolving conflicts",
            ),
            ("--abort", "Abort the rebase operation and reset HEAD"),
            (
                "--skip",
                "Restart the rebasing process by skipping the current patch",
            ),
            (
                "--autosquash",
                "Automatically squash fixup!/squash! commits",
            ),
            ("--autostash", "Automatically stash/pop before and after"),
        ],
        "diff" | "show" => &[
            ("--staged", "Show changes staged for the next commit"),
            ("--cached", "Show changes staged for the next commit"),
            ("--stat", "Generate a diffstat"),
            ("--name-only", "Show only names of changed files"),
            (
                "--name-status",
                "Show only names and status of changed files",
            ),
        ],
        "log" => &[
            ("--oneline", "Condense each commit to a single line"),
            (
                "--graph",
                "Draw a text-based graphical representation of history",
            ),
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
            (
                "--dry-run",
                "Show what would be done without making changes",
            ),
            ("--stat", "Show diffstat"),
            ("--name-only", "Show file names only"),
            ("--help", "Show git help"),
        ],
    }
}

pub(crate) const EX_COMMANDS: &[(&str, &str)] = &[
    ("w", "Write current buffer"),
    ("write", "Write current buffer"),
    ("wa", "Write all modified buffers"),
    ("wall", "Write all modified buffers"),
    ("wa!", "Force write all modified buffers"),
    ("wall!", "Force write all modified buffers"),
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
    ("wqa", "Write all buffers and quit"),
    ("wqall", "Write all buffers and quit"),
    ("xa", "Write all buffers and quit"),
    ("xall", "Write all buffers and quit"),
    ("x", "Write and quit"),
    ("restart", "Restart editor in-place"),
    ("restart!", "Force restart editor in-place"),
    ("e", "Edit file or reload current buffer"),
    ("edit", "Edit file or reload current buffer"),
    ("e!", "Force reload current buffer"),
    ("edit!", "Force reload current buffer"),
    ("new", "Create new empty buffer"),
    ("enew", "Create new empty buffer"),
    ("vnew", "Vertical split with new empty buffer"),
    ("cd", "Change current working directory"),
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
    ("bd", "Delete buffer"),
    ("bd!", "Force delete buffer"),
    ("bdelete", "Delete buffer"),
    ("bdelete!", "Force delete buffer"),
    ("%bd", "Close all buffers"),
    ("set", "Set editor option"),
    ("setlocal", "Set buffer-local option"),
    ("setf", "Set buffer filetype"),
    ("setfiletype", "Set buffer filetype"),
    ("theme", "Switch colorscheme"),
    ("colorscheme", "Switch colorscheme"),
    ("colo", "Switch colorscheme"),
    ("reload", "Reload config.toml and keymaps"),
    ("config", "Configuration commands (reload)"),
    (
        "oil",
        "Open oil.nvim directory buffer or run oil subcommand",
    ),
    ("undotree", "Open interactive non-linear undotree"),
    ("format", "Format current buffer"),
    ("grapple", "Manage per-branch Grapple quick list"),
    ("finder", "Open fuzzy finder (files, grep, buffers, zoxide)"),
    (
        "treesitter",
        "Manage Tree-sitter parsers + queries (install, uninstall, update)",
    ),
    (
        "spell",
        "Manage CSpell dictionaries (install, uninstall, update)",
    ),
    ("svg", "SVG commands (preview)"),
    (
        "lsp",
        "LSP control commands (info, action, restart, stop, start)",
    ),
    (
        "quickfix",
        "Quickfix list commands (open, close, next, prev, ...)",
    ),
    ("qf", "Quickfix list commands (shorthand)"),
    ("linked", "Open quickfix files in a linked multibuffer"),
    ("nohl", "Clear search results and pop search jumps"),
    ("nohighlight", "Clear search results and pop search jumps"),
    ("nohlsearch", "Clear search results and pop search jumps"),
    ("trim", "Trim trailing whitespace"),
    ("sort", "Sort lines (:sort[!] [i][n][u])"),
    ("git", "Open Fugitive status or run git command"),
];

const SET_OPTIONS: &[(&str, &str)] = &[
    ("ft=", "Set buffer filetype (e.g. ft=rust)"),
    ("filetype=", "Set buffer filetype"),
    ("ft?", "Show current buffer filetype"),
    ("ic", "Case-insensitive search"),
    ("ignorecase", "Case-insensitive search"),
    ("noic", "Case-sensitive search"),
    ("noignorecase", "Case-sensitive search"),
    ("ic!", "Toggle ignorecase"),
    ("ignorecase!", "Toggle ignorecase"),
    ("scs", "Smart-case search (uppercase => case-sensitive)"),
    (
        "smartcase",
        "Smart-case search (uppercase => case-sensitive)",
    ),
    ("noscs", "Disable smartcase"),
    ("nosmartcase", "Disable smartcase"),
    ("scs!", "Toggle smartcase"),
    ("smartcase!", "Toggle smartcase"),
    (
        "hls",
        "Highlight all search matches after confirming search",
    ),
    (
        "hlsearch",
        "Highlight all search matches after confirming search",
    ),
    ("nohls", "Disable persistent search match highlighting"),
    ("nohlsearch", "Disable persistent search match highlighting"),
    ("hls!", "Toggle persistent search match highlighting"),
    ("hlsearch!", "Toggle persistent search match highlighting"),
    ("autotag", "Enable automatic closing tags"),
    ("noautotag", "Disable automatic closing tags"),
    ("autotag!", "Toggle automatic closing tags"),
    ("nu", "Show line numbers"),
    ("number", "Show line numbers"),
    ("nonu", "Hide line numbers"),
    ("nonumber", "Hide line numbers"),
    ("nu!", "Toggle line numbers"),
    ("number!", "Toggle line numbers"),
    ("rnu", "Show relative line numbers"),
    ("relativenumber", "Show relative line numbers"),
    ("nornu", "Hide relative line numbers"),
    ("norelativenumber", "Hide relative line numbers"),
    ("rnu!", "Toggle relative line numbers"),
    ("relativenumber!", "Toggle relative line numbers"),
    ("lnu", "Show whole-buffer line numbers in linked buffers"),
    (
        "linkednumber",
        "Show whole-buffer line numbers in linked buffers",
    ),
    ("nolnu", "Use file-local line numbers in linked buffers"),
    (
        "nolinkednumber",
        "Use file-local line numbers in linked buffers",
    ),
    ("lnu!", "Toggle whole-buffer line numbers in linked buffers"),
    (
        "linkednumber!",
        "Toggle whole-buffer line numbers in linked buffers",
    ),
    (
        "lrnu",
        "Show whole-buffer relative line numbers in linked buffers",
    ),
    (
        "linkedrelativenumber",
        "Show whole-buffer relative line numbers in linked buffers",
    ),
    ("nolrnu", "Hide linked relative line numbers"),
    (
        "nolinkedrelativenumber",
        "Hide linked relative line numbers",
    ),
    (
        "lrnu!",
        "Toggle whole-buffer relative line numbers in linked buffers",
    ),
    (
        "linkedrelativenumber!",
        "Toggle whole-buffer relative line numbers in linked buffers",
    ),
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
    (
        "clipboard=unnamedplus",
        "Sync default register with system clipboard",
    ),
    (
        "clipboard=unnamed",
        "Sync default register with primary clipboard",
    ),
    ("clipboard=none", "Disable automatic clipboard sync"),
];

const GRAPPLE_SUBCOMMANDS: &[(&str, &str)] = &[
    ("toggle", "Toggle tag on current file"),
    ("tag", "Tag current file"),
    ("untag", "Untag current file"),
    ("tags", "Open/close Grapple tag menu"),
    ("cycle", "Cycle to next/prev tagged file"),
    ("select", "Jump to tagged file by index or name"),
    ("reset", "Clear all tags in current scope"),
    ("clear", "Clear all tags in current scope"),
];

const LSP_SUBCOMMANDS: &[(&str, &str)] = &[
    ("info", "Show active LSP servers"),
    (
        "action",
        "Run LSP code actions (optional kind filter, e.g. source)",
    ),
    ("restart", "Restart LSP server(s) for current buffer"),
    ("stop", "Stop LSP server(s) for current buffer"),
    ("start", "Start LSP server(s) for current buffer"),
];

const FINDER_SUBCOMMANDS: &[(&str, &str)] = &[
    ("files", "Open file finder"),
    ("grep", "Open live grep finder"),
    ("buffers", "Open buffer switcher"),
    ("zoxide", "Open zoxide directory switcher"),
];

const TREESITTER_SUBCOMMANDS: &[(&str, &str)] = &[
    ("install", "Install a Tree-sitter parser + queries"),
    ("uninstall", "Uninstall a Tree-sitter parser + queries"),
    ("update", "Refresh Tree-sitter parser catalog"),
];

const SPELL_SUBCOMMANDS: &[(&str, &str)] = &[
    ("install", "Install a CSpell dictionary"),
    ("uninstall", "Uninstall a CSpell dictionary"),
    ("update", "Refresh CSpell dictionary catalog"),
];

const SVG_SUBCOMMANDS: &[(&str, &str)] = &[("preview", "Render SVG in temporary image buffer")];

const QUICKFIX_SUBCOMMANDS: &[(&str, &str)] = &[
    ("open", "Open quickfix split"),
    ("close", "Close quickfix split"),
    ("toggle", "Toggle quickfix split"),
    ("next", "Jump to next quickfix entry"),
    ("prev", "Jump to previous quickfix entry"),
    ("clear", "Clear quickfix list"),
    ("export", "Export quickfix list to file"),
    ("import", "Import quickfix list from file"),
    (
        "add",
        "Add current file/location (or path) to quickfix list",
    ),
    (
        "remove",
        "Remove focused entry or linked section from quickfix list",
    ),
    ("link", "Open quickfix files in a linked multibuffer"),
];

const CONFIG_SUBCOMMANDS: &[(&str, &str)] = &[("reload", "Reload config.toml and keymaps")];

const OIL_SUBCOMMANDS: &[(&str, &str)] = &[
    ("unpack", "Unpack archive under cursor in Oil"),
    (
        "archive",
        "Archive entry under cursor in Oil [7z|zip|tar.gz]",
    ),
];

fn single_path_arg_prefix(base: &str) -> Option<&str> {
    let trimmed = base.trim_start();
    let lead_len = base.len() - trimmed.len();
    let ws_rel = trimmed.find(char::is_whitespace)?;
    let cmd = &trimmed[..ws_rel];
    if !matches!(cmd, "cd" | "chdir") {
        return None;
    }
    let after_cmd = &trimmed[ws_rel..];
    let ws_len = after_cmd
        .char_indices()
        .find(|(_, c)| !c.is_whitespace())
        .map(|(i, _)| i)
        .unwrap_or(after_cmd.len());
    Some(&base[..lead_len + ws_rel + ws_len])
}

fn push_cmp_path_suggestions(
    cmp_cfg: &crate::config::CmpConfig,
    workspace_root: &Path,
    partial: &str,
    dirs_only: bool,
    base_rank: u16,
    out: &mut Vec<(u16, CmdSuggestion)>,
) {
    let items = crate::features::cmp::collect_path_completions(
        cmp_cfg,
        workspace_root,
        partial,
        crate::features::cmp::PathCompletionOptions {
            dirs_only,
            include_dir_prefix: true,
        },
    );
    for (idx, item) in items.into_iter().enumerate() {
        let kind = match item.kind {
            vee_ui::CompletionKind::PathDir | vee_ui::CompletionKind::Folder => "dir",
            _ => "file",
        };
        let detail = if item.detail.is_empty() {
            None
        } else {
            Some(item.detail)
        };
        out.push((
            base_rank.saturating_add(idx as u16),
            CmdSuggestion {
                label: item.label,
                kind: kind.into(),
                detail,
            },
        ));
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
