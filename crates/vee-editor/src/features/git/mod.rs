pub mod fugitive;
pub mod runner;

use crate::editor::*;

impl Editor {
    /// Toggles the Git Fugitive top split (`<leader>gg`).
    pub fn toggle_git_status(&mut self) {
        if let Some(existing_win) = self.windows.find_window(|w| {
            self.buffers
                .get(&w.buffer)
                .is_some_and(|b| matches!(b.kind, BufferKind::GitStatus(_)))
        }) {
            if self.windows.close_window(existing_win) {
                self.sync_active_buffer_from_window();
                return;
            }
            if let Some(prev) = self.previous_buffer {
                self.switch_buffer(prev);
                return;
            }
        }
        if let Err(e) = self.open_git_status() {
            self.status_message = format!("Git error: {e}");
        }
    }

    /// Loads git index base from `git show` once (on open/save/stage) and updates signs.
    pub fn reload_git_base_and_signs(&mut self, id: BufferId) {
        let Some(root) = self.git_root.clone() else {
            return;
        };
        if self.git_index_stamp.is_none() {
            self.git_index_stamp = Some(read_git_index_stamp(&root));
        }
        let Some(path) = self
            .buffers
            .get(&id)
            .and_then(|b| b.kind.file_path().map(PathBuf::from))
        else {
            return;
        };
        let resolved = vee_git::resolve_symlink_path(&path);
        if vee_git::repo_rel_path(&root, &resolved).is_none() {
            self.git_base_cache.remove(&id);
            self.git_hunks.remove(&id);
            if let Some(buf) = self.buffers.get_mut(&id) {
                buf.git_signs.clear();
            }
            return;
        }
        let base = vee_git::load_git_index_base(&root, &resolved);
        if base.is_none() && vee_git::is_git_ignored(&root, &resolved) {
            self.git_base_cache.remove(&id);
            self.git_hunks.remove(&id);
            if let Some(buf) = self.buffers.get_mut(&id) {
                buf.git_signs.clear();
            }
            return;
        }
        self.git_base_cache.insert(id, base);
        self.refresh_git_signs(id);
    }

    /// Computes git signs purely in memory against cached git index base (zero subprocesses!).
    pub fn refresh_git_signs(&mut self, id: BufferId) {
        let Some(base_opt) = self.git_base_cache.get(&id) else {
            return;
        };
        let Some(buf) = self.buffers.get_mut(&id) else {
            return;
        };
        let (signs, hunks) = match base_opt {
            Some(base_text) => vee_git::compute_diff_signs(base_text, &buf.text()),
            None => {
                let mut signs = HashMap::new();
                for i in 0..buf.line_count() {
                    signs.insert(i, vee_core::GitSignKind::Added);
                }
                (signs, Vec::new())
            }
        };
        buf.git_signs = signs;
        self.git_hunks.insert(id, hunks);
    }

    /// Overrides the executable path used for `GIT_EDITOR` shim invocations (useful in tests).
    pub fn set_git_editor_exe(&mut self, exe: PathBuf) {
        self.git_editor_exe_override = Some(exe);
    }

    /// Lazily starts the `GIT_EDITOR` localhost IPC server and returns the `GIT_EDITOR` command string.
    pub(crate) fn ensure_git_editor_command(&mut self) -> Option<String> {
        if self.git_shim_server.is_none() {
            match EditorShimServer::start(self.git_shim_tx.clone()) {
                Ok(srv) => self.git_shim_server = Some(srv),
                Err(e) => {
                    self.status_message = format!("Failed to start GIT_EDITOR shim: {e}");
                    return None;
                }
            }
        }
        let addr = self.git_shim_server.as_ref()?.addr();
        let exe = self
            .git_editor_exe_override
            .clone()
            .or_else(|| std::env::current_exe().ok())?;
        Some(format_git_editor_command(&exe, addr))
    }

    /// Spawns an async streaming git command with live output in a bottom split.
    /// Keeps focus in the current window while output streams.
    pub(crate) fn spawn_git_command(
        &mut self,
        repo_root: PathBuf,
        args: Vec<String>,
        title: String,
        auto_close_override: Option<bool>,
        use_editor_shim: bool,
    ) -> u64 {
        let auto_close_on_success =
            auto_close_override.unwrap_or_else(|| is_auto_close_subcommand(&args));
        let editor_cmd = if use_editor_shim {
            self.ensure_git_editor_command()
        } else {
            None
        };

        let out_buf = self.open_git_output_split(repo_root.clone(), title.clone());
        let job_id = self.git_next_job_id;
        self.git_next_job_id += 1;

        self.git_active_jobs.insert(
            job_id,
            GitJobState {
                repo_root: repo_root.clone(),
                started_at: std::time::Instant::now(),
                label: title.clone(),
                output_buf: out_buf,
                use_editor_shim,
            },
        );
        self.status_message = format!("{title}...");

        let spec = GitJobSpec {
            repo_root,
            args,
            title,
            auto_close_on_success,
            editor_cmd,
        };
        spawn_git_job(job_id, spec, self.git_job_tx.clone());
        job_id
    }

    /// Opens (or reuses) a bottom horizontal split for streaming git command output
    /// while preserving focus in the currently active window.
    pub(crate) fn open_git_output_split(&mut self, repo_root: PathBuf, title: String) -> BufferId {
        let prev_win = self.windows.active_window().id;
        // Reuse an existing GitOutput window if one is already open
        if let Some(existing_win) = self.windows.find_window(|w| {
            self.buffers
                .get(&w.buffer)
                .is_some_and(|b| matches!(b.kind, BufferKind::GitOutput { .. }))
        }) {
            let existing_buf = self.windows.windows.get(&existing_win).map(|w| w.buffer);
            if let Some(bid) = existing_buf
                && let Some(b) = self.buffers.get_mut(&bid)
            {
                b.kind = BufferKind::GitOutput { title, repo_root };
                b.set_virtual_content("");
                return bid;
            }
        }

        let out_id = self.create_buffer(BufferKind::GitOutput { title, repo_root }, "");
        if let Some(b) = self.buffers.get_mut(&out_id) {
            b.readonly = true;
        }
        self.windows.split_root(
            SplitDirection::Horizontal,
            SplitPlacement::After,
            out_id,
            0.28,
        );
        self.windows.focus_window(prev_win);
        self.sync_active_buffer_from_window();
        out_id
    }

    /// Closes any window showing `out_buf` without disturbing the currently focused window.
    pub(crate) fn close_git_output_window(&mut self, out_buf: BufferId) {
        let prev_win = self.windows.active_window().id;
        while let Some(win_id) = self.windows.find_window(|w| w.buffer == out_buf) {
            if !self.windows.close_window(win_id) {
                break;
            }
        }
        if prev_win != self.windows.active_window().id {
            self.windows.focus_window(prev_win);
        }
        self.sync_active_buffer_from_window();
    }

    /// Notifies a pending `GIT_EDITOR` shim session (if any) for `buf_id` with `exit_code`.
    pub(crate) fn notify_git_editor_session(&mut self, buf_id: BufferId, exit_code: i32) -> bool {
        if let Some(tx) = self.git_editor_sessions.remove(&buf_id) {
            if exit_code == 0
                && self.buffers.get(&buf_id).is_some_and(|b| {
                    matches!(
                        &b.kind,
                        BufferKind::File(p)
                            if p.file_name().and_then(|n| n.to_str()) == Some("COMMIT_EDITMSG")
                    )
                })
                && !self.git_closed_commit_buffers.contains(&buf_id)
            {
                self.git_closed_commit_buffers.push(buf_id);
            }
            let _ = tx.send(exit_code);
            true
        } else {
            false
        }
    }

    /// Closes a `GIT_EDITOR` buffer cleanly without quitting the editor and notifies the shim.
    pub(crate) fn close_git_editor_buffer(&mut self, buf_id: BufferId, exit_code: i32) {
        if self.windows.window_count() > 1 {
            let _ = self.windows.close_active();
            self.sync_active_buffer_from_window();
        } else if let Some(prev) = self.previous_buffer
            && prev != buf_id
            && self.buffers.contains_key(&prev)
        {
            self.switch_buffer(prev);
        } else {
            let fallback = self
                .buffer_order
                .iter()
                .copied()
                .find(|&id| id != buf_id && self.buffers.contains_key(&id));
            if let Some(other) = fallback {
                self.switch_buffer(other);
            }
        }
        self.notify_git_editor_session(buf_id, exit_code);
    }

    pub(crate) fn handle_git_shim_request(&mut self, req: EditorShimRequest) {
        let abs = vee_core::path::canonicalize_path(&req.path);
        let text = std::fs::read_to_string(&abs).unwrap_or_default();
        // Open as a regular BufferKind::File (reusing if already open, reloading from disk)
        let id = if let Some((&existing_id, _)) = self
            .buffers
            .iter()
            .find(|(_, b)| matches!(&b.kind, BufferKind::File(p) if p == &abs))
        {
            if let Some(b) = self.buffers.get_mut(&existing_id) {
                b.set_virtual_content(&text);
                b.mark_saved();
            }
            existing_id
        } else {
            self.create_buffer(BufferKind::File(abs.clone()), &text)
        };
        if let Ok(meta) = std::fs::metadata(&abs)
            && let Ok(mtime) = meta.modified()
        {
            self.buffer_mtimes.insert(id, mtime);
        }
        self.refresh_git_buffer_highlights(id);
        // Always open interactive GIT_EDITOR files in their own split so `:x`/`:q`/`:cq`
        // closes only the prompt split and returns cleanly to the user's previous window.
        self.window_split(SplitDirection::Horizontal, SplitPlacement::Before, Some(id));
        self.git_editor_sessions.insert(id, req.reply_tx);
    }

    pub(crate) fn handle_git_job_event(&mut self, ev: GitJobEvent) {
        match ev {
            GitJobEvent::Output { job_id, chunk } => {
                if let Some(state) = self.git_active_jobs.get(&job_id) {
                    let out_id = state.output_buf;
                    if let Some(buf) = self.buffers.get_mut(&out_id) {
                        let mut cur = buf.text();
                        cur.push_str(&chunk);
                        buf.set_virtual_content(&cur);
                        let last_line = buf.rope.len_lines().saturating_sub(1);
                        buf.scroll_line = last_line.saturating_sub(8);
                        buf.scroll_sub_row = 0;
                    }
                }
            }
            GitJobEvent::Finished {
                job_id,
                repo_root,
                title,
                exit_code,
                auto_close_on_success,
            } => {
                let job_state = self.git_active_jobs.remove(&job_id);
                let out_buf = job_state.as_ref().map(|s| s.output_buf);
                let used_editor_shim = job_state.as_ref().is_some_and(|s| s.use_editor_shim);
                if used_editor_shim {
                    let pending_commit_bufs: Vec<BufferId> =
                        std::mem::take(&mut self.git_closed_commit_buffers);
                    if exit_code == 0 {
                        for bid in pending_commit_bufs {
                            if !self.windows.is_buffer_visible(bid)
                                && !self.git_editor_sessions.contains_key(&bid)
                            {
                                self.purge_buffer_metadata(bid);
                            }
                        }
                    }
                }
                let last_line = out_buf
                    .and_then(|bid| self.buffers.get(&bid))
                    .and_then(|b| {
                        b.text()
                            .lines()
                            .rev()
                            .map(str::trim)
                            .find(|l| !l.is_empty())
                            .map(String::from)
                    });

                if exit_code == 0 && auto_close_on_success {
                    if let Some(bid) = out_buf {
                        self.close_git_output_window(bid);
                    }
                    self.status_message = match last_line {
                        Some(summary) => format!("{title}: {summary}"),
                        None => format!("{title}: done"),
                    };
                } else if exit_code != 0 {
                    self.status_message = match last_line {
                        Some(err) => format!("{title} failed (exit {exit_code}): {err}"),
                        None => format!("{title} failed (exit {exit_code})"),
                    };
                } else {
                    self.status_message = format!("{title}: done");
                }

                self.git_branch = vee_git::current_branch(&repo_root);
                self.invalidate_git_completion_caches();
                let status_ids: Vec<BufferId> = self
                    .buffers
                    .iter()
                    .filter_map(|(&id, b)| {
                        matches!(&b.kind, BufferKind::GitStatus(r) if r == &repo_root).then_some(id)
                    })
                    .collect();
                for sid in status_ids {
                    self.refresh_fugitive_status_buffer(sid);
                }
                let file_ids: Vec<BufferId> = self
                    .buffers
                    .iter()
                    .filter_map(|(&id, b)| matches!(b.kind, BufferKind::File(_)).then_some(id))
                    .collect();
                for fid in file_ids {
                    self.refresh_git_signs(fid);
                }
            }
        }
    }

    /// Returns the animated indicator text while any background git job is running.
    pub fn git_push_indicator(&self) -> Option<String> {
        let state = self.git_active_jobs.values().next()?;
        const SPINNER: &[char] = &['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
        let frame = ((state.started_at.elapsed().as_millis() / 80) as usize) % SPINNER.len();
        Some(format!("↑ {} {}", SPINNER[frame], state.label))
    }

    pub fn has_active_git_jobs(&self) -> bool {
        !self.git_active_jobs.is_empty()
    }

    pub fn is_git_push_in_flight(&self) -> bool {
        self.has_active_git_jobs()
    }

    /// Awaits the next `GIT_EDITOR` shim request and opens its buffer (primarily for tests).
    pub async fn wait_for_git_editor_request(&mut self) -> bool {
        if let Some(req) = self.git_shim_rx.recv().await {
            self.handle_git_shim_request(req);
            true
        } else {
            false
        }
    }

    /// Awaits completion of all in-flight background git jobs (primarily for deterministic tests).
    pub async fn wait_for_git_jobs(&mut self) {
        while !self.git_active_jobs.is_empty() {
            if let Some(ev) = self.git_job_rx.recv().await {
                self.handle_git_job_event(ev);
            } else {
                break;
            }
        }
    }

    /// Alias kept for existing tests waiting on background push jobs.
    pub async fn wait_for_git_push(&mut self) {
        self.wait_for_git_jobs().await;
    }

    pub(crate) fn jump_git_hunk(&mut self, forward: bool) -> bool {
        let cur_line = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head)
            .0;
        let target = self.git_hunks.get(&self.active_buffer).and_then(|hunks| {
            if forward {
                vee_git::next_hunk_line(hunks, cur_line)
            } else {
                vee_git::prev_hunk_line(hunks, cur_line)
            }
        });
        if let Some(line) = target {
            self.record_current_jump();
            let pos = motion::line_start_char(&self.active().rope, line);
            self.active_mut().cursors = CursorSet::single(Cursor::point(pos));
            true
        } else {
            false
        }
    }

    pub(crate) fn current_hunk(&self) -> Option<GitHunk> {
        let cur_line = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head)
            .0;
        let hunks = self.git_hunks.get(&self.active_buffer)?;
        hunks
            .iter()
            .find(|h| {
                let end = h.new_start + h.new_len.max(1);
                cur_line >= h.new_start && cur_line <= end
            })
            .cloned()
    }

    pub(crate) fn git_stage_current_hunk(&mut self) {
        let id = self.active_buffer;
        let is_visual = matches!(
            self.mode,
            Mode::Visual | Mode::VisualLine | Mode::VisualBlock
        );
        match self.active().kind {
            BufferKind::GitDiff { .. } | BufferKind::GitStatus(_) => {
                if is_visual {
                    self.execute_fugitive_visual_action(
                        id,
                        crate::config::keymap::FugitiveAction::VisualStage,
                    );
                } else if matches!(self.active().kind, BufferKind::GitDiff { .. }) {
                    self.fugitive_diff_stage_action(
                        id,
                        crate::config::keymap::FugitiveAction::Stage,
                        None,
                    );
                } else {
                    let line = self
                        .active()
                        .cursor_line_col(self.active().cursors.primary().head)
                        .0;
                    let li = self
                        .git_status_views
                        .get(&id)
                        .and_then(|(_, info)| info.get(line).cloned());
                    self.fugitive_stage_at_line(id, li);
                }
                return;
            }
            _ => {}
        }
        let Some(hunk) = self.current_hunk() else {
            self.status_message = "No git hunk at cursor".into();
            return;
        };
        if let (Some(root), Some(path)) = (
            self.git_root.clone(),
            self.active().kind.file_path().map(PathBuf::from),
        ) {
            match vee_git::stage_hunk(&root, &path, &hunk) {
                Ok(()) => {
                    self.reload_git_base_and_signs(self.active_buffer);
                    self.status_message = "Staged hunk".into();
                }
                Err(e) => self.set_status_error(format!("Stage hunk failed: {e}")),
            }
        }
    }

    pub(crate) fn git_reset_current_hunk(&mut self) {
        let Some(hunk) = self.current_hunk() else {
            return;
        };
        let buf = self.active();
        let start = motion::line_start_char(&buf.rope, hunk.new_start);
        let end = if hunk.new_start + hunk.new_len < buf.rope.len_lines() {
            buf.rope.line_to_char(hunk.new_start + hunk.new_len)
        } else {
            buf.rope.len_chars()
        };
        let replacement: String = hunk.old_lines.concat();
        self.apply_tx(
            Transaction::from_changes(vec![Change::new(start, end, replacement)]),
            "reset hunk",
            Assoc::Before,
        );
        self.status_message = "Reset hunk".into();
    }

    pub(crate) fn git_preview_current_hunk(&mut self) {
        if let Some(popup) = &self.cursor_popup
            && popup.kind == CursorPopupKind::GitHunkPreview
        {
            if !popup.focused {
                self.focus_cursor_popup();
            }
            return;
        }
        if let Some(hunk) = self.current_hunk() {
            let text = hunk.unified_preview().join("\n");
            let lang = self.active().language.clone();
            let diff_hl = self.highlight_git_diff_syntax(&text, lang.as_deref());
            let spans = diff_hl.spans;
            let diff_lines = diff_hl.diff_lines;
            let diff_emphasis = diff_hl.diff_emphasis;
            self.open_cursor_popup(
                CursorPopupKind::GitHunkPreview,
                "Git Hunk Preview".into(),
                text,
                spans,
            );
            if let Some(popup) = &self.cursor_popup
                && let Some(pbuf) = self.buffers.get_mut(&popup.buffer_id)
            {
                pbuf.diff_lines = diff_lines;
                pbuf.diff_emphasis = diff_emphasis;
            }
        }
    }

    pub(crate) fn git_blame_current_line(&mut self) {
        let line_1 = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head)
            .0
            + 1;
        if let (Some(root), Some(path)) = (
            self.git_root.clone(),
            self.active().kind.file_path().map(PathBuf::from),
        ) && let Ok(out) = vee_git::blame_line(&root, &path, line_1)
        {
            let text = out.lines().take(12).collect::<Vec<_>>().join("\n");
            self.open_cursor_popup(
                CursorPopupKind::GitBlameLine,
                format!("Git Blame (line {line_1})"),
                text,
                Vec::new(),
            );
        }
    }
}
