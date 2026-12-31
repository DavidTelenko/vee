use crate::editor::*;

impl Editor {
    /// Opens an `oil.nvim`-style directory buffer.
    pub fn open_oil(&mut self, dir: impl AsRef<Path>, show_hidden: bool) -> Result<BufferId> {
        self.open_oil_selecting(dir, show_hidden, None)
    }

    /// Opens an `oil.nvim`-style directory buffer and optionally places the cursor on `select_entry`.
    /// Reuses an existing oil buffer for the same directory so unsaved edits (e.g. `dd` before
    /// navigating to another directory to paste) are preserved across directory switches.
    pub fn open_oil_selecting(
        &mut self,
        dir: impl AsRef<Path>,
        show_hidden: bool,
        select_entry: Option<&str>,
    ) -> Result<BufferId> {
        let canon_dir = dir
            .as_ref()
            .canonicalize()
            .unwrap_or_else(|_| dir.as_ref().to_path_buf());

        let existing_id = self
            .oil_views
            .iter()
            .find(|(bid, v)| {
                v.dir == canon_dir
                    && !self.archive_views.contains_key(bid)
                    && self.buffers.contains_key(bid)
            })
            .map(|(bid, _)| *bid);

        let id = if let Some(existing_id) = existing_id {
            let is_dirty = self.buffers.get(&existing_id).is_some_and(|b| b.dirty);
            let same_hidden = self
                .oil_views
                .get(&existing_id)
                .is_some_and(|v| v.show_hidden == show_hidden);
            if !is_dirty || !same_hidden {
                let view = self.oil_cache.open_view(&canon_dir, show_hidden)?;
                let text = view.render_buffer_text();
                self.oil_views.insert(existing_id, view);
                if let Some(b) = self.buffers.get_mut(&existing_id) {
                    b.set_virtual_content(&text);
                }
                self.record_buffer_mtime(existing_id, &canon_dir);
            }
            existing_id
        } else {
            let view = self.oil_cache.open_view(&canon_dir, show_hidden)?;
            let text = view.render_buffer_text();
            let dir_path = view.dir.clone();
            let id = self.create_buffer(BufferKind::Oil(dir_path.clone()), &text);
            self.oil_views.insert(id, view);
            self.record_buffer_mtime(id, &dir_path);
            id
        };

        self.switch_buffer_inner(id, false);
        if let Some(name) = select_entry {
            let target_line = self.oil_views.get(&id).and_then(|view| {
                let offset = usize::from(view.dir.parent().is_some());
                view.entries
                    .iter()
                    .position(|e| e.name == name)
                    .map(|idx| idx + offset)
            });
            if let Some(line_idx) = target_line {
                let buf = self.active_mut();
                if line_idx < buf.rope.len_lines() {
                    let pos = buf.rope.line_to_char(line_idx)
                        + Self::oil_line_prefix_len(&buf.rope, line_idx);
                    buf.cursors = CursorSet::single(Cursor::point(pos));
                }
            }
        }
        self.clamp_oil_cursors();
        self.status_message = format!(
            "oil: {} (l/<CR>=open, h/-=parent, _=cwd, ~=root, g.=hidden, :w=apply)",
            self.active().kind.display_name()
        );
        Ok(id)
    }

    /// Force-refreshes an oil buffer from disk (discarding unsaved buffer edits).
    /// When the buffer is already clean and the rendered listing is unchanged, avoids
    /// mutating the buffer rope, cursors, or highlight cache.
    pub(crate) fn refresh_oil_buffer(&mut self, id: BufferId) -> Result<bool, String> {
        let Some((dir, show_hidden, selected_name)) = self.oil_views.get(&id).map(|v| {
            let selected = self.buffers.get(&id).and_then(|b| {
                let head = b.cursors.primary().head.min(b.rope.len_chars());
                let cur_line = b.rope.char_to_line(head);
                let offset = usize::from(v.dir.parent().is_some());
                cur_line
                    .checked_sub(offset)
                    .and_then(|idx| v.entries.get(idx))
                    .map(|e| e.name.clone())
            });
            (v.dir.clone(), v.show_hidden, selected)
        }) else {
            return Err("not an oil buffer".into());
        };
        let refreshed = self
            .oil_cache
            .open_view(&dir, show_hidden)
            .map_err(|e| e.to_string())?;
        let text = refreshed.render_buffer_text();
        self.record_buffer_mtime(id, &dir);

        let unchanged_clean = self
            .buffers
            .get(&id)
            .is_some_and(|b| !b.dirty && b.text() == text);
        if unchanged_clean {
            self.oil_views.insert(id, refreshed);
            return Ok(false);
        }

        let target_line = selected_name.as_deref().and_then(|name| {
            let offset = usize::from(refreshed.dir.parent().is_some());
            refreshed
                .entries
                .iter()
                .position(|e| e.name == name)
                .map(|idx| idx + offset)
        });
        self.oil_views.insert(id, refreshed);
        if let Some(b) = self.buffers.get_mut(&id) {
            b.set_virtual_content(&text);
            if let Some(line_idx) = target_line
                && line_idx < b.rope.len_lines()
            {
                let pos =
                    b.rope.line_to_char(line_idx) + Self::oil_line_prefix_len(&b.rope, line_idx);
                b.cursors = CursorSet::single(Cursor::point(pos));
            }
        }
        self.highlight_cache.remove(&id);
        if id == self.active_buffer {
            self.clamp_oil_cursors();
        }
        Ok(true)
    }

    /// Refreshes a single non-archive Oil buffer if it has no unsaved edits.
    pub(crate) fn refresh_clean_oil_buffer(&mut self, id: BufferId) {
        if self.oil_views.contains_key(&id)
            && !self.archive_views.contains_key(&id)
            && self.buffers.get(&id).is_some_and(|b| !b.dirty)
        {
            let _ = self.refresh_oil_buffer(id);
        }
    }

    /// Refreshes open clean Oil buffers whose backing directory changed on disk.
    /// On periodic ticks (`force_check == false`), uses one `stat` per open oil buffer;
    /// on explicit checks (`FocusGained` / `:checktime`), also re-checks the active clean
    /// oil buffer to catch changes within the same filesystem mtime tick.
    pub(crate) fn check_external_oil_modifications(&mut self, force_check: bool) -> bool {
        let candidates: Vec<(BufferId, PathBuf)> = self
            .oil_views
            .iter()
            .filter_map(|(&id, view)| {
                if self.archive_views.contains_key(&id) {
                    return None;
                }
                let buf = self.buffers.get(&id)?;
                (!buf.dirty).then(|| (id, view.dir.clone()))
            })
            .collect();

        let mut changed = false;
        for (id, dir) in candidates {
            let disk_mtime = std::fs::metadata(&dir).and_then(|m| m.modified()).ok();
            let prev_mtime = self.buffer_mtimes.get(&id).copied();
            let mtime_changed = matches!((prev_mtime, disk_mtime), (Some(p), Some(d)) if p != d);
            if mtime_changed || (force_check && id == self.active_buffer) {
                if self.refresh_oil_buffer(id).unwrap_or(false) {
                    changed = true;
                }
            } else if prev_mtime.is_none()
                && let Some(disk) = disk_mtime
            {
                self.buffer_mtimes.insert(id, disk);
            }
        }
        changed
    }

    /// Refreshes any open clean Oil buffer showing the parent directory of `path`.
    pub(crate) fn refresh_clean_oil_buffers_for_parent(&mut self, path: &Path) {
        let Some(parent) = path.parent() else {
            return;
        };
        let parent = if parent.as_os_str().is_empty() {
            self.workspace_root.as_path()
        } else {
            parent
        };
        let canon_parent = parent
            .canonicalize()
            .unwrap_or_else(|_| parent.to_path_buf());
        let oil_ids: Vec<BufferId> = self
            .oil_views
            .iter()
            .filter_map(|(&id, view)| {
                if self.archive_views.contains_key(&id) || view.dir != canon_parent {
                    return None;
                }
                let buf = self.buffers.get(&id)?;
                (!buf.dirty).then_some(id)
            })
            .collect();
        for id in oil_ids {
            let _ = self.refresh_oil_buffer(id);
        }
    }

    /// Updates open file and oil buffers whose paths were affected by `FsOp::Rename`
    /// (mirrors `oil.nvim/lua/oil/util.lua:update_moved_buffers`).
    pub(crate) fn update_moved_buffers(&mut self, ops: &[FsOp]) {
        for op in ops {
            let FsOp::Rename { from, to } = op else {
                continue;
            };
            let from_canon = from.canonicalize().unwrap_or_else(|_| from.clone());
            let from_norm = normalize_lexical_path(from);
            let from_canon_norm = normalize_lexical_path(&from_canon);
            let to_canon = to.canonicalize().unwrap_or_else(|_| to.clone());
            for (bid, buf) in self.buffers.iter_mut() {
                match &mut buf.kind {
                    BufferKind::File(path) | BufferKind::Image(path) => {
                        let old_parent = path.parent().map(PathBuf::from);
                        let path_norm = normalize_lexical_path(path);
                        let updated = if *path == *from
                            || *path == from_canon
                            || path_norm == from_norm
                            || path_norm == from_canon_norm
                        {
                            *path = to_canon.clone();
                            true
                        } else if let Ok(rel) = path.strip_prefix(from) {
                            *path = to_canon.join(rel);
                            true
                        } else if let Ok(rel) = path.strip_prefix(&from_canon) {
                            *path = to_canon.join(rel);
                            true
                        } else if let Ok(rel) = path_norm.strip_prefix(&from_norm) {
                            *path = to_canon.join(rel);
                            true
                        } else if let Ok(rel) = path_norm.strip_prefix(&from_canon_norm) {
                            *path = to_canon.join(rel);
                            true
                        } else {
                            false
                        };
                        if updated && path.parent().map(PathBuf::from) != old_parent {
                            self.moved_file_buffers.insert(*bid);
                        }
                    }
                    BufferKind::Oil(dir) if !self.archive_views.contains_key(bid) => {
                        let dir_norm = normalize_lexical_path(dir);
                        let new_dir = if *dir == *from
                            || *dir == from_canon
                            || dir_norm == from_norm
                            || dir_norm == from_canon_norm
                        {
                            Some(to_canon.clone())
                        } else if let Ok(rel) = dir.strip_prefix(from) {
                            Some(to_canon.join(rel))
                        } else if let Ok(rel) = dir.strip_prefix(&from_canon) {
                            Some(to_canon.join(rel))
                        } else if let Ok(rel) = dir_norm.strip_prefix(&from_norm) {
                            Some(to_canon.join(rel))
                        } else if let Ok(rel) = dir_norm.strip_prefix(&from_canon_norm) {
                            Some(to_canon.join(rel))
                        } else {
                            None
                        };
                        if let Some(nd) = new_dir {
                            *dir = nd.clone();
                            if let Some(v) = self.oil_views.get_mut(bid) {
                                v.dir = nd;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    /// Returns `true` if `candidate` matches `target` or (when `include_descendants` is true)
    /// lies underneath `target`, checking both raw and lexically normalized forms.
    pub(crate) fn path_matches_deleted(
        candidate: &Path,
        deleted_forms: &[PathBuf],
        include_descendants: bool,
    ) -> bool {
        let cand_norm = normalize_lexical_path(candidate);
        deleted_forms.iter().any(|del| {
            candidate == del
                || cand_norm == *del
                || (include_descendants
                    && (candidate.strip_prefix(del).is_ok() || cand_norm.strip_prefix(del).is_ok()))
        })
    }

    /// Closes and purges open file, directory Oil, and archive Oil buffers for entries
    /// deleted by `FsOp::Delete` so `Alt+o`/`Ctrl+o` can never revisit dead buffers.
    pub(crate) fn remove_deleted_buffers(&mut self, ops: &[FsOp]) {
        let mut to_remove: Vec<BufferId> = Vec::new();
        for op in ops {
            let FsOp::Delete { path, is_dir } = op else {
                continue;
            };
            let mut deleted_forms = vec![path.clone(), normalize_lexical_path(path)];
            if let (Some(parent), Some(name)) = (path.parent(), path.file_name())
                && let Ok(canon_parent) = parent.canonicalize()
            {
                let via_canon = canon_parent.join(name);
                deleted_forms.push(normalize_lexical_path(&via_canon));
                deleted_forms.push(via_canon);
            }
            for (&bid, buf) in &self.buffers {
                if to_remove.contains(&bid) {
                    continue;
                }
                let matched = match &buf.kind {
                    BufferKind::File(p) | BufferKind::Image(p) => {
                        Self::path_matches_deleted(p, &deleted_forms, *is_dir)
                    }
                    BufferKind::Oil(dir) => {
                        if let Some(av) = self.archive_views.get(&bid) {
                            Self::path_matches_deleted(&av.archive_path, &deleted_forms, *is_dir)
                        } else {
                            Self::path_matches_deleted(dir, &deleted_forms, *is_dir)
                        }
                    }
                    _ => false,
                };
                if matched {
                    to_remove.push(bid);
                }
            }
        }
        for bid in to_remove {
            if self.buffers.contains_key(&bid) {
                self.close_and_purge_buffer(bid);
            }
        }
    }

    /// Refreshes all open oil buffers from disk and marks them clean (mirrors `rerender_all_oil_buffers`).
    pub(crate) fn refresh_all_oil_buffers(&mut self) {
        let oil_ids: Vec<BufferId> = self
            .oil_views
            .keys()
            .copied()
            .filter(|bid| !self.archive_views.contains_key(bid) && self.buffers.contains_key(bid))
            .collect();
        for bid in oil_ids {
            let _ = self.refresh_oil_buffer(bid);
        }
        self.clamp_oil_cursors();
    }

    pub(crate) fn show_oil_help(&mut self) {
        self.set_popup_overlay(
            "oil.nvim Help",
            vec![
                "<CR> / l  Open file or directory (including ../)".into(),
                "h / -     Open parent directory".into(),
                "_         Open workspace cwd".into(),
                "~         Set current directory as root".into(),
                "g.        Toggle hidden files".into(),
                "gx        Open file or directory with OS default app".into(),
                "<C-l>     Refresh directory".into(),
                "<C-c>     Close oil".into(),
                "<leader>7u Unpack archive under cursor (:oil unpack)".into(),
                "<leader>7a Archive file/dir under cursor (:oil archive [7z|zip|tar.gz])".into(),
                ":w        Preview & apply FS changes (create/rename/copy/move/delete)".into(),
            ],
        );
    }

    pub(crate) async fn oil_select_at_cursor(&mut self, split: Option<SplitDirection>) {
        let id = self.active_buffer;
        let line = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head)
            .0;

        // If currently browsing inside an archive view, navigate within or open a member file.
        if let Some(aview) = self.archive_views.get(&id).cloned() {
            let Some(target) = aview.entry_at_line(line) else {
                return;
            };
            match target {
                vee_oil::ArchiveLineTarget::Parent => {
                    self.open_oil_parent_of_active();
                }
                vee_oil::ArchiveLineTarget::Dir(sub_dir) => {
                    if let Some(dir) = split {
                        self.window_split(dir, SplitPlacement::After, None);
                    }
                    let next = aview.navigate(&sub_dir);
                    self.open_archive_view(next);
                }
                vee_oil::ArchiveLineTarget::File(inner_path) => {
                    match vee_oil::read_archive_file(&aview.archive_path, &inner_path) {
                        Ok(content) => {
                            if let Some(dir) = split {
                                self.window_split(dir, SplitPlacement::After, None);
                            }
                            let archive_name = aview
                                .archive_path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| "archive".into());
                            let title = format!("{archive_name}::{inner_path}");
                            let bid = self.create_buffer(BufferKind::Scratch(title), &content);
                            if let Some(lang) =
                                vee_core::detect_language_from_path(Path::new(&inner_path))
                            {
                                if let Some(buf) = self.buffers.get_mut(&bid) {
                                    buf.language = Some(lang.to_string());
                                }
                                self.init_syntax_for_buffer(bid);
                            }
                            self.switch_buffer(bid);
                            self.status_message = format!("archive: {inner_path}");
                        }
                        Err(e) => {
                            self.set_status_error(format!("archive read failed: {e}"));
                        }
                    }
                }
            }
            return;
        }

        let text = self.active().text();
        let Some((path, kind)) = self
            .oil_views
            .get(&id)
            .and_then(|v| v.path_at_line(&text, line))
        else {
            return;
        };
        if !path.exists() {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            self.status_message = format!("oil: '{name}' does not exist yet (save with :w first)");
            return;
        }
        // Opening an archive file in Oil enters virtual archive perusal mode.
        if kind != EntryKind::Dir && vee_oil::is_archive(&path) {
            match vee_oil::ArchiveView::open(&path, "") {
                Ok(aview) => {
                    if let Some(dir) = split {
                        self.window_split(dir, SplitPlacement::After, None);
                    }
                    self.open_archive_view(aview);
                }
                Err(e) => {
                    self.set_status_error(format!("oil: failed to open archive: {e}"));
                }
            }
            return;
        }
        let show = self
            .oil_views
            .get(&id)
            .map(|v| v.show_hidden)
            .unwrap_or(true);
        let select_entry = if split.is_none() {
            match &self.active().kind {
                BufferKind::Oil(cur_dir) if cur_dir.parent().is_some_and(|p| p == path) => cur_dir
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned()),
                _ => None,
            }
        } else {
            None
        };
        if let Some(dir) = split {
            self.window_split(dir, SplitPlacement::After, None);
        }
        if kind == EntryKind::Dir {
            let _ = self.open_oil_selecting(&path, show, select_entry.as_deref());
        } else {
            let _ = self.open_path(&path).await;
        }
    }

    pub(crate) fn open_archive_view(&mut self, view: vee_oil::ArchiveView) {
        let text = view.render_buffer_text();
        let virtual_path = if view.inner_dir.is_empty() {
            view.archive_path.clone()
        } else {
            view.archive_path.join(&view.inner_dir)
        };
        let label = virtual_path.display().to_string();
        let id = self.create_buffer(BufferKind::Oil(virtual_path), &text);
        self.archive_views.insert(id, view);
        self.switch_buffer(id);
        self.clamp_oil_cursors();
        self.status_message = format!("archive: {label} (l/<CR>=open, h/-=up)");
    }

    pub(crate) fn oil_unpack_at_cursor(&mut self) {
        let id = self.active_buffer;
        if self.archive_views.contains_key(&id) {
            let Some(aview) = self.archive_views.get(&id).cloned() else {
                return;
            };
            let dest_dir = aview
                .archive_path
                .parent()
                .unwrap_or(&self.workspace_root)
                .to_path_buf();
            match vee_oil::unpack_archive(&aview.archive_path, &dest_dir) {
                Ok(out_dir) => {
                    let name = out_dir
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let _ = self.open_oil_selecting(&dest_dir, true, Some(&name));
                    self.status_message = format!("oil: unpacked to {}", out_dir.display());
                }
                Err(e) => self.set_status_error(format!("oil: unpack failed: {e}")),
            }
            return;
        }
        let line = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head)
            .0;
        let text = self.active().text();
        let Some((path, kind)) = self
            .oil_views
            .get(&id)
            .and_then(|v| v.path_at_line(&text, line))
        else {
            self.status_message = "oil: no entry under cursor".into();
            return;
        };
        if kind == EntryKind::Dir || !vee_oil::is_archive(&path) {
            self.status_message = "oil: entry under cursor is not a supported archive".into();
            return;
        }
        let Some(cur_dir) = self.oil_views.get(&id).map(|v| v.dir.clone()) else {
            return;
        };
        let show = self
            .oil_views
            .get(&id)
            .map(|v| v.show_hidden)
            .unwrap_or(true);
        match vee_oil::unpack_archive(&path, &cur_dir) {
            Ok(out_dir) => {
                let name = out_dir
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let _ = self.open_oil_selecting(&cur_dir, show, Some(&name));
                self.status_message = format!("oil: unpacked to {}", out_dir.display());
            }
            Err(e) => self.set_status_error(format!("oil: unpack failed: {e}")),
        }
    }

    pub(crate) fn oil_archive_at_cursor(&mut self, format_arg: Option<&str>) {
        let id = self.active_buffer;
        if self.archive_views.contains_key(&id) {
            self.status_message = "oil: already inside an archive".into();
            return;
        }
        let line = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head)
            .0;
        let text = self.active().text();
        let Some((path, _)) = self
            .oil_views
            .get(&id)
            .and_then(|v| v.path_at_line(&text, line))
        else {
            self.status_message = "oil: no entry under cursor".into();
            return;
        };
        if !path.exists() {
            self.status_message = "oil: entry does not exist on disk yet".into();
            return;
        }
        let Some(cur_dir) = self.oil_views.get(&id).map(|v| v.dir.clone()) else {
            return;
        };
        if path == cur_dir || cur_dir.parent().is_some_and(|p| p == path) {
            self.status_message = "oil: cannot archive parent directory entry '..'".into();
            return;
        }
        let format = if let Some(fmt_str) = format_arg.filter(|s| !s.trim().is_empty()) {
            match vee_oil::ArchiveKind::parse_format(fmt_str) {
                Some(k) => k,
                None => {
                    self.status_message = format!(
                        "oil: unsupported archive format '{fmt_str}' (use 7z, zip, tar.gz, tar.xz, tar)"
                    );
                    return;
                }
            }
        } else {
            vee_oil::ArchiveKind::SevenZ
        };
        let show = self
            .oil_views
            .get(&id)
            .map(|v| v.show_hidden)
            .unwrap_or(true);
        match vee_oil::create_archive(&path, format) {
            Ok(out_archive) => {
                let name = out_archive
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let _ = self.open_oil_selecting(&cur_dir, show, Some(&name));
                self.status_message = format!("oil: archived to {name}");
            }
            Err(e) => self.status_message = format!("oil: archive failed: {e}"),
        }
    }

    pub(crate) fn open_oil_parent_of_active(&mut self) {
        if let Some(aview) = self.archive_views.get(&self.active_buffer).cloned() {
            if let Some(parent_inner) = aview.parent_inner_dir() {
                let next = aview.navigate(&parent_inner);
                self.open_archive_view(next);
            } else {
                let (parent_dir, archive_name) = if aview.archive_path.exists() {
                    let parent = aview
                        .archive_path
                        .parent()
                        .filter(|p| p.is_dir())
                        .unwrap_or(&self.workspace_root)
                        .to_path_buf();
                    let name = aview
                        .archive_path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned());
                    (parent, name)
                } else {
                    (self.workspace_root.clone(), None)
                };
                if self
                    .open_oil_selecting(&parent_dir, true, archive_name.as_deref())
                    .is_err()
                {
                    let root = self.workspace_root.clone();
                    let _ = self.open_oil_selecting(root, true, None);
                }
            }
            return;
        }
        let (target_dir, select_entry) = match &self.active().kind {
            BufferKind::File(p) | BufferKind::Image(p) => {
                let abs = if p.is_absolute() {
                    p.clone()
                } else {
                    normalize_lexical_path(&self.workspace_root.join(p))
                };
                if !abs.exists() {
                    // File was deleted: open workspace cwd (pwd).
                    (Some(self.workspace_root.clone()), None)
                } else {
                    (
                        abs.parent()
                            .filter(|parent| !parent.as_os_str().is_empty() && parent.is_dir())
                            .map(PathBuf::from),
                        abs.file_name().map(|n| n.to_string_lossy().into_owned()),
                    )
                }
            }
            BufferKind::Oil(d) => {
                if !d.exists() {
                    (Some(self.workspace_root.clone()), None)
                } else {
                    let Some(parent) = d.parent().filter(|p| !p.as_os_str().is_empty()) else {
                        return;
                    };
                    if parent.is_dir() {
                        (
                            Some(parent.to_path_buf()),
                            d.file_name().map(|n| n.to_string_lossy().into_owned()),
                        )
                    } else {
                        (Some(self.workspace_root.clone()), None)
                    }
                }
            }
            _ => (Some(self.workspace_root.clone()), None),
        };
        let target_dir = target_dir.unwrap_or_else(|| self.workspace_root.clone());
        let show = self
            .oil_views
            .get(&self.active_buffer)
            .map(|v| v.show_hidden)
            .unwrap_or(true);
        if self
            .open_oil_selecting(&target_dir, show, select_entry.as_deref())
            .is_err()
        {
            let root = self.workspace_root.clone();
            let _ = self.open_oil_selecting(root, show, None);
        }
    }

    /// Returns the character length of an oil entry ID prefix (`/001 `) on `line_idx`, or `0`.
    pub(crate) fn oil_line_prefix_len(rope: &ropey::Rope, line_idx: usize) -> usize {
        if line_idx >= rope.len_lines() {
            return 0;
        }
        let slice = rope.line(line_idx);
        let cow: std::borrow::Cow<'_, str> = match slice.as_str() {
            Some(s) => std::borrow::Cow::Borrowed(s),
            None => std::borrow::Cow::Owned(slice.to_string()),
        };
        let line = cow.trim_end_matches(['\n', '\r']);
        if let Some(rest) = line.strip_prefix('/')
            && let Some((id_str, _)) = rest.split_once(' ')
            && !id_str.is_empty()
            && id_str.bytes().all(|b| b.is_ascii_digit())
        {
            return 1 + id_str.len() + 1;
        }
        0
    }

    /// Moves cursor vertically in an oil buffer while preserving visible column across lines
    /// that may have different concealed `/NNN ` prefix lengths (`../`, `/001 file`, `new_file`).
    pub(crate) fn oil_move_to_line(
        rope: &ropey::Rope,
        head: usize,
        target_line: usize,
        sticky_col: &mut Option<usize>,
        insert_mode: bool,
    ) -> usize {
        let len = rope.len_chars();
        let cur_line = rope.char_to_line(head.min(len));
        let cur_prefix = Self::oil_line_prefix_len(rope, cur_line);
        let cur_vis_col = head
            .saturating_sub(rope.line_to_char(cur_line))
            .saturating_sub(cur_prefix);
        let desired = *sticky_col.get_or_insert(cur_vis_col);
        let total = motion::effective_line_count(rope).max(1);
        let target = target_line.min(total - 1);
        let target_prefix = Self::oil_line_prefix_len(rope, target);
        let target_min = rope.line_to_char(target) + target_prefix;
        let target_max = motion::line_last_char(rope, target, insert_mode).max(target_min);
        (target_min + desired).min(target_max)
    }

    pub(crate) fn oil_move_down(
        rope: &ropey::Rope,
        head: usize,
        count: usize,
        sticky_col: &mut Option<usize>,
        insert_mode: bool,
    ) -> usize {
        let cur_line = rope.char_to_line(head.min(rope.len_chars()));
        Self::oil_move_to_line(
            rope,
            head,
            cur_line.saturating_add(count),
            sticky_col,
            insert_mode,
        )
    }

    pub(crate) fn oil_move_up(
        rope: &ropey::Rope,
        head: usize,
        count: usize,
        sticky_col: &mut Option<usize>,
        insert_mode: bool,
    ) -> usize {
        let cur_line = rope.char_to_line(head.min(rope.len_chars()));
        Self::oil_move_to_line(
            rope,
            head,
            cur_line.saturating_sub(count),
            sticky_col,
            insert_mode,
        )
    }

    /// In oil buffers, starting a backward word motion from the first visible character of a line
    /// rewinds to `line_start` so the motion crosses cleanly to the previous line instead of
    /// getting trapped inside the concealed `/NNN ` prefix.
    pub(crate) fn oil_backward_word_start(rope: &ropey::Rope, is_oil: bool, head: usize) -> usize {
        if !is_oil {
            return head;
        }
        let line = rope.char_to_line(head.min(rope.len_chars()));
        let line_start = rope.line_to_char(line);
        let prefix = Self::oil_line_prefix_len(rope, line);
        if prefix > 0 && head <= line_start + prefix {
            line_start
        } else {
            head
        }
    }

    /// In oil buffers, if a forward word-end motion (`e`/`E`) lands inside the concealed `/NNN `
    /// prefix on a new line, advance to the end of the first visible word on that line.
    pub(crate) fn oil_adjust_word_end_forward(
        rope: &ropey::Rope,
        is_oil: bool,
        pos: usize,
        big_word: bool,
        spider: Option<motion::SpiderOptions>,
    ) -> usize {
        if !is_oil {
            return pos;
        }
        let line = rope.char_to_line(pos.min(rope.len_chars()));
        let line_start = rope.line_to_char(line);
        let prefix = Self::oil_line_prefix_len(rope, line);
        if prefix > 0 && pos < line_start + prefix {
            let before_name = line_start + prefix - 1;
            if let Some(opts) = spider {
                motion::spider_move_e(rope, before_name, 1, opts)
            } else {
                motion::move_word_end(rope, before_name, 1, big_word)
            }
        } else {
            pos
        }
    }

    /// Runs `find_char_on_line_ex` while ignoring matches inside the concealed `/NNN ` prefix.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn oil_find_char_on_line(
        rope: &ropey::Rope,
        is_oil: bool,
        head: usize,
        ch: char,
        forward: bool,
        till: bool,
        count: usize,
        repeat: bool,
    ) -> Option<usize> {
        let pos = motion::find_char_on_line_ex(rope, head, ch, forward, till, count, repeat)?;
        if is_oil {
            let line = rope.char_to_line(pos.min(rope.len_chars()));
            let min_pos = rope.line_to_char(line) + Self::oil_line_prefix_len(rope, line);
            if pos < min_pos {
                return None;
            }
        }
        Some(pos)
    }

    /// Returns `true` if `kind` uses concealed `/<digits> ` line ID prefixes (`Oil` and `Quickfix`).
    pub(crate) fn has_concealed_id_prefix(kind: &BufferKind) -> bool {
        matches!(kind, BufferKind::Oil(_) | BufferKind::Quickfix)
    }

    /// Keeps cursors out of the concealed `/001 ` ID prefix in oil and quickfix buffers,
    /// while preserving `sticky_col` so vertical navigation matches normal buffers.
    pub(crate) fn clamp_oil_cursors(&mut self) {
        if !Self::has_concealed_id_prefix(&self.active().kind) {
            return;
        }
        let is_visual = matches!(
            self.mode,
            Mode::Visual | Mode::VisualLine | Mode::VisualBlock
        );
        let buf = self.active_mut();
        let rope = &buf.rope;
        let len = rope.len_chars();
        let mut updated = Vec::with_capacity(buf.cursors.len());
        for c in buf.cursors.cursors() {
            let clamped_head = c.head.min(len);
            let line = rope.char_to_line(clamped_head);
            let min_pos = rope.line_to_char(line) + Self::oil_line_prefix_len(rope, line);
            let new_head = clamped_head.max(min_pos).min(len);
            let mut next = if is_visual {
                let clamped_anchor = c.anchor.min(len);
                let a_line = rope.char_to_line(clamped_anchor);
                let a_min = rope.line_to_char(a_line) + Self::oil_line_prefix_len(rope, a_line);
                let new_anchor = clamped_anchor.max(a_min).min(len);
                Cursor::selection(new_anchor, new_head)
            } else {
                Cursor::point(new_head)
            };
            next.sticky_col = c.sticky_col;
            updated.push(next);
        }
        let primary_idx = buf.cursors.primary_index();
        let mut set = CursorSet::from_cursors(updated, primary_idx);
        set.clamp_all(len);
        buf.cursors = set;
    }
}
