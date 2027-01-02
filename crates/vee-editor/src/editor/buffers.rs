use super::*;

impl Editor {
    pub fn create_buffer(&mut self, kind: BufferKind, text: &str) -> BufferId {
        let id = BufferId(self.next_buf_id);
        self.next_buf_id += 1;
        let buf = Buffer::new(id, kind, text);
        self.buffers.insert(id, buf);
        self.buffer_order.push(id);
        id
    }

    /// Removes `id` from `self.buffers` and purges all per-buffer metadata and caches.
    /// Callers must ensure no window still displays `id` before invoking this.
    pub(crate) fn purge_buffer_metadata(&mut self, id: BufferId) {
        let removed = self.buffers.remove(&id);
        self.last_visual_selection.remove(&id);
        self.buffer_order.retain(|&b| b != id);
        if self.previous_buffer == Some(id) {
            self.previous_buffer = None;
        }
        let mut new_jump_idx = self.jump_index;
        let mut write = 0usize;
        for read in 0..self.jumplist.len() {
            let entry = self.jumplist[read];
            let is_search = self.jumplist_is_search.get(read).copied().unwrap_or(false);
            let is_dup = write > 0 && self.jumplist[write - 1] == entry;
            let drop_entry = entry.0 == id || is_dup;
            if drop_entry {
                if is_dup && !is_search && write - 1 < self.jumplist_is_search.len() {
                    self.jumplist_is_search[write - 1] = false;
                }
                if read < self.jump_index {
                    new_jump_idx = new_jump_idx.saturating_sub(1);
                }
            } else {
                self.jumplist[write] = entry;
                if write < self.jumplist_is_search.len() {
                    self.jumplist_is_search[write] = is_search;
                } else {
                    self.jumplist_is_search.push(is_search);
                }
                write += 1;
            }
        }
        self.jumplist.truncate(write);
        self.jumplist_is_search.truncate(write);
        self.jump_index = new_jump_idx.min(self.jumplist.len());

        let mut new_hist_idx = self.buffer_history_idx;
        let mut hwrite = 0usize;
        for read in 0..self.buffer_history.len() {
            let bid = self.buffer_history[read];
            let drop_entry = bid == id || (hwrite > 0 && self.buffer_history[hwrite - 1] == bid);
            if drop_entry {
                if read < new_hist_idx {
                    new_hist_idx = new_hist_idx.saturating_sub(1);
                }
            } else {
                self.buffer_history[hwrite] = bid;
                hwrite += 1;
            }
        }
        self.buffer_history.truncate(hwrite);
        self.buffer_history_idx = if self.buffer_history.is_empty() {
            0
        } else {
            new_hist_idx.min(self.buffer_history.len() - 1)
        };

        self.buffer_mtimes.remove(&id);
        self.moved_file_buffers.remove(&id);
        self.last_edit_at.remove(&id);
        self.buffer_w12_mtimes.remove(&id);
        if self
            .saved_multicursors
            .as_ref()
            .is_some_and(|(b, _)| *b == id)
        {
            self.saved_multicursors = None;
        }
        if self
            .yank_highlight
            .as_ref()
            .is_some_and(|(b, _, _)| *b == id)
        {
            self.yank_highlight = None;
        }
        if self.search_origin.as_ref().is_some_and(|o| o.buffer == id) {
            self.search_origin = None;
        }
        if self
            .active_search_cache
            .as_ref()
            .is_some_and(|c| c.buffer_id == id)
        {
            self.active_search_cache = None;
        }
        self.oil_views.remove(&id);
        self.archive_views.remove(&id);
        self.image_zooms.remove(&id);
        self.image_infos.remove(&id);
        if let Some(svg_src) = self.svg_preview_sources.remove(&id) {
            let _ = std::fs::remove_file(&svg_src.temp_png_path);
            if let Some(parent) = svg_src.temp_png_path.parent() {
                let _ = std::fs::remove_dir(parent);
            }
        }
        if let Some(BufferKind::Image(path)) = removed.as_ref().map(|b| &b.kind) {
            let still_open = self
                .buffers
                .values()
                .any(|b| matches!(&b.kind, BufferKind::Image(p) if p == path));
            if !still_open {
                self.image_invalidations.push(path.clone());
            }
        }
        if self.pending_oil_ops.as_ref().is_some_and(|(b, _)| *b == id) {
            self.pending_oil_ops = None;
        }
        if self.quickfix_buffer == Some(id) {
            self.quickfix_buffer = None;
        }
        self.linked_views.remove(&id);
        if self.linked_buffer == Some(id) {
            self.linked_buffer = None;
        }
        for state in self.linked_views.values_mut() {
            for sec in &mut state.sections {
                if sec.buffer_id == Some(id) {
                    sec.buffer_id = None;
                }
            }
        }
        self.git_status_views.remove(&id);
        self.git_hunks.remove(&id);
        self.git_base_cache.remove(&id);
        self.git_editor_sessions.remove(&id);
        self.git_closed_commit_buffers.retain(|&b| b != id);
        self.undotree_maps.remove(&id);
        self.syntax_states.remove(&id);
        self.highlight_cache.remove(&id);
        self.format_in_flight.remove(&id);
        if self.cmp_lsp_pending.as_ref().is_some_and(|p| p.0 == id) {
            self.cmp_lsp_pending = None;
        }
        self.hover_cache.retain(|entry| entry.buffer_id != id);
        self.lsp_diagnostics.retain(|(bid, _), _| *bid != id);
        self.lsp_document_colors.retain(|(bid, _), _| *bid != id);
        self.invalidate_lsp_buffer_cache_for(id);

        if let Some(buf) = removed
            && let BufferKind::File(path) = buf.kind
        {
            let matching_keys: Vec<(LspClientKey, PathBuf)> = self
                .lsp_opened_docs
                .iter()
                .filter(|(_, p)| p == &path)
                .cloned()
                .collect();
            for (client_key, p) in matching_keys {
                self.lsp_opened_docs
                    .remove(&(client_key.clone(), p.clone()));
                if let Some(client) = self.lsp_clients.get(&client_key) {
                    let _ = client.did_close(&p);
                }
            }
        }
    }

    pub fn switch_buffer(&mut self, id: BufferId) {
        self.switch_buffer_inner(id, true);
    }

    pub(crate) fn switch_buffer_inner(&mut self, id: BufferId, refresh_oil: bool) {
        if self.buffers.contains_key(&id) {
            let switched = self.active_buffer != id;
            let prev_id = self.active_buffer;
            if switched && self.config.auto_save.mode == crate::config::AutoSaveMode::OnBufferSwitch
            {
                self.auto_save_buffer(prev_id);
            }
            if switched {
                self.record_buffer_switch(id);
            }
            self.windows.active_window_mut().buffer = id;
            if switched {
                self.check_git_index_changed();
                if refresh_oil {
                    self.refresh_clean_oil_buffer(id);
                }
            }
        }
    }

    pub(crate) fn record_buffer_switch(&mut self, id: BufferId) {
        if let Some(cur) = self.buffers.get(&self.active_buffer) {
            let pos = cur.cursors.primary().head;
            self.record_jump(self.active_buffer, pos);
            if self.buffer_history.is_empty() {
                self.buffer_history.push(self.active_buffer);
                self.buffer_history_idx = 0;
            }
        }
        if self.buffer_history_idx + 1 < self.buffer_history.len() {
            self.buffer_history.truncate(self.buffer_history_idx + 1);
        }
        if self.buffer_history.last() != Some(&id) {
            self.buffer_history.push(id);
            self.buffer_history_idx = self.buffer_history.len() - 1;
        }
        self.previous_buffer = Some(self.active_buffer);
        self.active_buffer = id;
    }

    pub(crate) fn sync_active_buffer_from_window(&mut self) {
        let win_buf = self.windows.active_window().buffer;
        if self.buffers.contains_key(&win_buf) && self.active_buffer != win_buf {
            self.previous_buffer = Some(self.active_buffer);
            self.active_buffer = win_buf;
            self.check_git_index_changed();
            self.refresh_clean_oil_buffer(win_buf);
        }
    }

    pub(crate) fn window_content_area(&self) -> Rect {
        let (w, h) = self.last_surface_size;
        let bottom_chrome = if self.config.hide_cmdline { 1 } else { 2 };
        Rect::new(0, 0, w.max(1), h.saturating_sub(bottom_chrome).max(1))
    }

    pub fn window_split(
        &mut self,
        dir: SplitDirection,
        placement: SplitPlacement,
        buffer: Option<BufferId>,
    ) {
        let target_buf = buffer.unwrap_or(self.active_buffer);
        self.windows.split(dir, placement, target_buf, 0.5);
        if self.active_buffer != target_buf {
            self.record_buffer_switch(target_buf);
        }
    }

    pub fn window_focus(&mut self, dir: FocusDir) -> bool {
        let area = self.window_content_area();
        if self.windows.focus_direction(dir, area) {
            self.sync_active_buffer_from_window();
            true
        } else {
            false
        }
    }

    pub fn window_focus_next(&mut self) {
        if self.windows.focus_next() {
            self.sync_active_buffer_from_window();
        }
    }

    pub fn window_focus_prev(&mut self) {
        if self.windows.focus_prev() {
            self.sync_active_buffer_from_window();
        }
    }

    pub fn window_close(&mut self) -> bool {
        let closing_buf = self.active_buffer;
        if self.windows.close_active() {
            self.sync_active_buffer_from_window();
            if !self.windows.is_buffer_visible(closing_buf) {
                self.notify_git_editor_session(closing_buf, 0);
            }
            true
        } else {
            false
        }
    }

    pub fn window_only(&mut self) {
        self.windows.only();
        self.sync_active_buffer_from_window();
        self.status_message = "Focused current window".into();
    }

    pub fn window_equalize(&mut self) {
        self.windows.equalize();
    }

    pub fn window_resize(&mut self, dir: SplitDirection, delta: f32) {
        self.windows.resize(dir, delta);
    }

    pub fn window_swap(&mut self) {
        if self.windows.swap_next() {
            self.sync_active_buffer_from_window();
        }
    }

    /// Activates an existing buffer in the active window without modifying `buffer_history` or `jumplist`.
    pub(crate) fn activate_buffer_without_history(&mut self, id: BufferId, refresh_oil: bool) {
        if !self.buffers.contains_key(&id) {
            return;
        }
        let switched = self.active_buffer != id;
        let prev_id = self.active_buffer;
        if switched && self.config.auto_save.mode == crate::config::AutoSaveMode::OnBufferSwitch {
            self.auto_save_buffer(prev_id);
        }
        if switched {
            self.previous_buffer = Some(prev_id);
            self.active_buffer = id;
        }
        self.windows.active_window_mut().buffer = id;
        if switched {
            self.check_git_index_changed();
            if refresh_oil {
                self.refresh_clean_oil_buffer(id);
            }
        }
    }

    /// Navigate to the previous buffer in the buffer stack (`Ctrl+o`) without losing forward history.
    pub fn buffer_prev(&mut self) {
        if self.buffer_history.is_empty() {
            if let Some(prev) = self.previous_buffer
                && self.buffers.contains_key(&prev)
                && prev != self.active_buffer
            {
                self.activate_buffer_without_history(prev, true);
            }
            return;
        }
        let mut idx = self.buffer_history_idx;
        while idx > 0 {
            idx -= 1;
            let bid = self.buffer_history[idx];
            if self.buffers.contains_key(&bid) && bid != self.active_buffer {
                self.buffer_history_idx = idx;
                self.activate_buffer_without_history(bid, true);
                return;
            }
        }
    }

    /// Navigate to the next buffer in the buffer stack (`Ctrl+i`).
    pub fn buffer_next(&mut self) {
        let mut idx = self.buffer_history_idx;
        while idx + 1 < self.buffer_history.len() {
            idx += 1;
            let bid = self.buffer_history[idx];
            if self.buffers.contains_key(&bid) && bid != self.active_buffer {
                self.buffer_history_idx = idx;
                self.activate_buffer_without_history(bid, true);
                return;
            }
        }
    }

    fn record_jump_inner(&mut self, buf_id: BufferId, pos: usize, is_search: bool) {
        const MAX_JUMPLIST_ENTRIES: usize = 200;
        if self.jumplist_is_search.len() != self.jumplist.len() {
            self.jumplist_is_search.resize(self.jumplist.len(), false);
        }
        if self.jump_index < self.jumplist.len() {
            self.jumplist.truncate(self.jump_index);
            self.jumplist_is_search.truncate(self.jump_index);
        }
        if self.jumplist.last() != Some(&(buf_id, pos)) {
            self.jumplist.push((buf_id, pos));
            self.jumplist_is_search.push(is_search);
            if self.jumplist.len() > MAX_JUMPLIST_ENTRIES {
                let excess = self.jumplist.len() - MAX_JUMPLIST_ENTRIES;
                self.jumplist.drain(0..excess);
                self.jumplist_is_search.drain(0..excess);
            }
        }
        self.jump_index = self.jumplist.len();
    }

    /// Records a jump point in the cross-buffer jump stack (`Alt+o` / `Alt+i`).
    pub(crate) fn record_jump(&mut self, buf_id: BufferId, pos: usize) {
        self.record_jump_inner(buf_id, pos, false);
    }

    /// Records the active buffer's primary cursor position in the cross-buffer jump stack.
    pub(crate) fn record_current_jump(&mut self) {
        let bid = self.active_buffer;
        let pos = self.active().cursors.primary().head;
        self.record_jump(bid, pos);
    }

    /// Records the active buffer's primary cursor position as a search-pushed jump entry
    /// so `:nohl` / `:nohighlight` can strip search jumps without disturbing prior jumps.
    pub(crate) fn record_current_search_jump(&mut self) {
        let bid = self.active_buffer;
        let pos = self.active().cursors.primary().head;
        self.record_jump_inner(bid, pos, true);
    }

    /// Removes all search-pushed entries from `jumplist` while preserving non-search jumps,
    /// `jump_index`, and the current cursor position.
    pub(crate) fn pop_search_jumps(&mut self) {
        let mut new_jump_idx = self.jump_index;
        let mut write = 0usize;
        for read in 0..self.jumplist.len() {
            let entry = self.jumplist[read];
            let is_search = self.jumplist_is_search.get(read).copied().unwrap_or(false);
            let drop_entry = is_search || (write > 0 && self.jumplist[write - 1] == entry);
            if drop_entry {
                if read < self.jump_index {
                    new_jump_idx = new_jump_idx.saturating_sub(1);
                }
            } else {
                self.jumplist[write] = entry;
                if write < self.jumplist_is_search.len() {
                    self.jumplist_is_search[write] = false;
                } else {
                    self.jumplist_is_search.push(false);
                }
                write += 1;
            }
        }
        self.jumplist.truncate(write);
        self.jumplist_is_search.truncate(write);
        self.jump_index = new_jump_idx.min(self.jumplist.len());
    }

    /// Jump backward through the cross-buffer jump stack (`Alt+o`).
    pub fn jump_back(&mut self) {
        // If the active file was deleted on disk, exit to `workspace_root` (pwd).
        // If it was moved to a new parent directory, open that new parent directory.
        let active_id = self.active_buffer;
        let active_file_abs = match &self.active().kind {
            BufferKind::File(p) | BufferKind::Image(p) => Some(if p.is_absolute() {
                vee_core::path::normalize_path(p)
            } else {
                vee_core::path::join_path(&self.workspace_root, p)
            }),
            _ => None,
        };
        if let Some(ref abs) = active_file_abs
            && !abs.exists()
            && self.buffer_mtimes.contains_key(&active_id)
        {
            self.moved_file_buffers.remove(&active_id);
            self.open_oil_parent_of_active();
            return;
        }
        if self.moved_file_buffers.remove(&active_id) {
            self.open_oil_parent_of_active();
            return;
        }

        if self.jumplist.is_empty() {
            if let Some(ref abs) = active_file_abs
                && !abs.exists()
            {
                self.open_oil_parent_of_active();
            }
            return;
        }
        let cur = (self.active_buffer, self.active().cursors.primary().head);
        if self.jumplist_is_search.len() != self.jumplist.len() {
            self.jumplist_is_search.resize(self.jumplist.len(), false);
        }
        if self.jump_index >= self.jumplist.len() {
            if self.jumplist.last() != Some(&cur) {
                self.jumplist.push(cur);
                self.jumplist_is_search.push(false);
            }
            self.jump_index = self.jumplist.len() - 1;
        } else if self.jump_index + 1 == self.jumplist.len()
            && self.jumplist[self.jump_index] != cur
        {
            self.jumplist[self.jump_index] = cur;
            self.jumplist_is_search[self.jump_index] = false;
        }

        let mut idx = self.jump_index;
        while idx > 0 {
            idx -= 1;
            let (target_buf, target_pos) = self.jumplist[idx];
            if let Some(buf) = self.buffers.get(&target_buf)
                && (target_buf, target_pos) != cur
            {
                // Skip stale Oil buffers whose directory was removed on disk.
                if let BufferKind::Oil(dir) = &buf.kind
                    && !self.archive_views.contains_key(&target_buf)
                    && !dir.exists()
                {
                    continue;
                }
                self.jump_index = idx;
                if target_buf != self.active_buffer {
                    self.activate_buffer_without_history(target_buf, true);
                }
                let clamped = target_pos.min(self.active().rope.len_chars());
                self.active_mut().cursors = CursorSet::single(Cursor::point(clamped));
                return;
            }
        }

        // If no valid jump target exists and the current file is gone, fall back to pwd.
        if let Some(ref abs) = active_file_abs
            && !abs.exists()
        {
            self.open_oil_parent_of_active();
        }
    }

    /// Jump forward through the cross-buffer jump stack (`Alt+i`).
    pub fn jump_forward(&mut self) {
        if self.jumplist.is_empty() {
            return;
        }
        let cur = (self.active_buffer, self.active().cursors.primary().head);
        let mut idx = self.jump_index;
        while idx + 1 < self.jumplist.len() {
            idx += 1;
            let (target_buf, target_pos) = self.jumplist[idx];
            if self.buffers.contains_key(&target_buf) && (target_buf, target_pos) != cur {
                self.jump_index = idx;
                if target_buf != self.active_buffer {
                    self.activate_buffer_without_history(target_buf, true);
                }
                let clamped = target_pos.min(self.active().rope.len_chars());
                self.active_mut().cursors = CursorSet::single(Cursor::point(clamped));
                return;
            }
        }
    }

    /// Opens a file path (or `oil` directory buffer if `path` is a directory).
    /// Resolves a user-supplied path: expands leading `~` and environment variables,
    /// joins relative paths with `self.workspace_root`, and normalizes lexically.
    pub(crate) fn resolve_user_path(&self, raw_path: &Path) -> PathBuf {
        let expanded: std::borrow::Cow<'_, Path> = if raw_path.is_absolute() && raw_path.exists() {
            std::borrow::Cow::Borrowed(raw_path)
        } else {
            std::borrow::Cow::Owned(crate::config::expand_path_vars(raw_path))
        };
        let path = expanded.as_ref();
        if path.is_absolute() {
            vee_core::path::normalize_path(path)
        } else {
            vee_core::path::join_path(&self.workspace_root, path)
        }
    }

    /// Expands leading `~` and environment variables (`%VAR%`, `$VAR`, `${VAR}`).
    pub async fn open_path(&mut self, path: impl AsRef<Path>) -> Result<BufferId> {
        let raw_path = path.as_ref();
        let expanded: std::borrow::Cow<'_, Path> = if raw_path.is_absolute() && raw_path.exists() {
            std::borrow::Cow::Borrowed(raw_path)
        } else {
            std::borrow::Cow::Owned(crate::config::expand_path_vars(raw_path))
        };
        let path = expanded.as_ref();
        if path.is_dir() {
            return self.open_oil(path, true);
        }

        let abs = self.resolve_user_path(raw_path);
        if abs.is_dir() {
            return self.open_oil(&abs, true);
        }

        if is_image_path(&abs) {
            return self.open_image(&abs);
        }

        // Reuse already open buffer if present (and reload if changed on disk while clean)
        if let Some((&id, _)) = self
            .buffers
            .iter()
            .find(|(_, b)| matches!(&b.kind, BufferKind::File(p) if p == &abs))
        {
            self.switch_buffer(id);
            self.check_external_modifications(true);
            return Ok(id);
        }

        let text = if abs.exists() {
            std::fs::read_to_string(&abs)?
        } else {
            String::new()
        };

        let id = self.create_buffer(BufferKind::File(abs.clone()), &text);
        if self.config.undofile
            && let Some(undo_dir) = self.config.resolved_undo_dir()
        {
            let undo_path = vee_core::undo_file_path_for(&undo_dir, &abs);
            if let Ok(Some(restored)) = vee_core::UndoTree::load_compressed(&undo_path, &text)
                && let Some(buf) = self.buffers.get_mut(&id)
            {
                buf.undo_tree = restored;
                buf.dirty = !buf.undo_tree.is_at_saved();
            }
        }
        if let Ok(meta) = std::fs::metadata(&abs)
            && let Ok(mtime) = meta.modified()
        {
            self.buffer_mtimes.insert(id, mtime);
        }
        self.switch_buffer(id);

        if let Some(fff) = &self.fff {
            fff.record_file_open(&abs);
        }

        self.init_syntax_for_buffer(id);
        self.reload_git_base_and_signs(id);
        if self.config.enable_lsp {
            self.ensure_lsp_for_buffer(id);
        }

        Ok(id)
    }

    /// Opens piped standard input in a `[Stdin]` scratch buffer.
    ///
    /// By default (`require_save == false`), the buffer is marked clean so `:q` exits without
    /// requiring the user to save. When `require_save == true` (`--require-save`), the buffer is
    /// marked dirty and the user is notified that the piped input has not been saved.
    pub fn open_piped_input(&mut self, content: &str, require_save: bool) -> BufferId {
        let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
        let reuse_initial = self.buffers.len() == 1
            && matches!(&self.active().kind, BufferKind::Scratch(name) if name == "[No Name]")
            && self.active().rope.len_chars() == 0
            && !self.active().dirty;

        let id = if reuse_initial {
            let id = self.active_buffer;
            if let Some(buf) = self.buffers.get_mut(&id) {
                buf.kind = BufferKind::Scratch("[Stdin]".into());
                buf.set_virtual_content(&normalized);
                buf.dirty = require_save;
            }
            id
        } else {
            let id = self.create_buffer(BufferKind::Scratch("[Stdin]".into()), &normalized);
            if let Some(buf) = self.buffers.get_mut(&id) {
                buf.dirty = require_save;
            }
            self.switch_buffer(id);
            id
        };

        if require_save {
            self.status_message =
                "Piped input is not saved — use :w <file> to save or :q! to discard".into();
        }
        id
    }

    /// Configures terminal image rendering capabilities detected at startup.
    pub fn set_image_capabilities(&mut self, caps: TerminalCapabilities) {
        self.image_capabilities = caps;
    }

    /// Returns desired Kitty graphics image placements computed during the most recent `render()`.
    pub fn image_placements(&self) -> &[ImagePlacementRequest] {
        &self.image_placements
    }

    /// Drains image paths whose decoded/transmitted terminal caches should be invalidated.
    pub fn take_image_invalidations(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.image_invalidations)
    }

    pub(crate) fn format_image_status_label(label: &str, info: &ImageInfo, zoom: f32) -> String {
        let pct = (clamp_zoom(zoom) * 100.0).round() as u32;
        format!(
            "{label} — {} {}×{} ({}) · {pct}% [+/= zoom in, _ zoom out, 0 reset, r reload, gx open, q close]",
            info.format_name,
            info.width,
            info.height,
            format_file_size(info.file_size),
        )
    }

    pub(crate) fn format_image_status(path: &Path, info: &ImageInfo, zoom: f32) -> String {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        Self::format_image_status_label(&name, info, zoom)
    }

    fn build_svg_preview_buffer_state(
        &self,
        display_name: &str,
        info: &ImageInfo,
        zoom: f32,
    ) -> (String, String) {
        let label = format!("{display_name} [svg preview]");
        if self.image_capabilities.supports_images() {
            let status = Self::format_image_status_label(&label, info, zoom);
            (String::new(), status)
        } else {
            let mut lines = vec![
                "SVG Preview".to_string(),
                String::new(),
                format!("Source: {display_name}"),
                format!(
                    "Format: {} · {}×{} · {}",
                    info.format_name,
                    info.width,
                    info.height,
                    format_file_size(info.file_size),
                ),
                String::new(),
                "Terminal does not support image rendering (requires Kitty Graphics Protocol, e.g. Ghostty or Kitty)."
                    .to_string(),
            ];
            if self.image_capabilities.in_tmux {
                lines.push(
                    "Hint: Inside tmux, enable `set -g allow-passthrough on` and restart vee."
                        .to_string(),
                );
            }
            lines.push(String::new());
            lines.push("Press `r` to re-render, `<A-o>` to return, or `q` to close.".to_string());
            (
                lines.join("\n"),
                "Image rendering is not supported in this terminal (requires Ghostty/Kitty)".into(),
            )
        }
    }

    fn alloc_svg_preview_temp_path(display_name: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT_SVG_ID: AtomicU64 = AtomicU64::new(1);

        let seq = NEXT_SVG_ID.fetch_add(1, Ordering::Relaxed);
        let stem: String = Path::new(display_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("preview")
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                    c
                } else {
                    '_'
                }
            })
            .take(40)
            .collect();
        let stem = if stem.is_empty() {
            "preview".to_string()
        } else {
            stem
        };
        std::env::temp_dir()
            .join(format!("vee-svg-preview-{}", std::process::id()))
            .join(format!("{stem}-{seq}.svg.png"))
    }

    fn load_svg_source_bytes(
        &self,
        source_buffer: Option<BufferId>,
        source_path: Option<&Path>,
    ) -> Result<(Vec<u8>, Option<PathBuf>)> {
        if let Some(bid) = source_buffer
            && let Some(buf) = self.buffers.get(&bid)
        {
            let resources_dir = buf
                .kind
                .file_path()
                .and_then(|p| p.parent().map(PathBuf::from))
                .or_else(|| source_path.and_then(|p| p.parent().map(PathBuf::from)));
            return Ok((buf.text().into_bytes(), resources_dir));
        }
        if let Some(path) = source_path {
            let bytes = std::fs::read(path)
                .map_err(|e| anyhow::anyhow!("failed to read SVG '{}': {e}", path.display()))?;
            let resources_dir = path.parent().map(PathBuf::from);
            return Ok((bytes, resources_dir));
        }
        anyhow::bail!("SVG preview source buffer is no longer open")
    }

    /// Renders an SVG (from the active buffer or optional `path_arg`) into a temporary PNG
    /// and shows it in a temporary `BufferKind::Image` buffer (`:svg preview [path]`).
    /// Standard buffer history (`<A-o>` / `<A-i>`) works normally.
    pub fn preview_svg(&mut self, path_arg: &str) -> Result<BufferId> {
        let arg = path_arg.trim();
        let (source_buffer, source_path, display_name) = if !arg.is_empty() {
            let abs = self.resolve_user_path(Path::new(arg));
            if !abs.is_file() {
                anyhow::bail!("SVG file not found: {}", abs.display());
            }
            let open_bid = self
                .buffers
                .iter()
                .find_map(|(&bid, b)| (b.kind.file_path() == Some(abs.as_path())).then_some(bid));
            let name = vee_core::path::strip_prefix_normalized(&abs, &self.workspace_root)
                .map(|p| vee_core::path::display_path(&p))
                .unwrap_or_else(|| {
                    abs.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| vee_core::path::display_path(&abs))
                });
            (open_bid, Some(abs), name)
        } else {
            let active_id = self.active_buffer;
            if self.svg_preview_sources.contains_key(&active_id) {
                if self.reload_buffer(active_id, true) {
                    return Ok(active_id);
                }
                anyhow::bail!("Failed to re-render SVG preview");
            }
            let active = self.active();
            let file_path = active.kind.file_path().map(PathBuf::from);
            let is_svg =
                file_path.as_deref().is_some_and(is_svg_path) || looks_like_svg(&active.text());
            if !is_svg {
                anyhow::bail!(
                    "Active buffer is not an SVG (open an .svg file or pass :svg preview <path>)"
                );
            }
            let name = file_path
                .as_deref()
                .and_then(|p| vee_core::path::strip_prefix_normalized(p, &self.workspace_root))
                .map(|p| vee_core::path::display_path(&p))
                .unwrap_or_else(|| active.kind.display_name());
            (Some(active_id), file_path, name)
        };

        let (svg_bytes, resources_dir) =
            self.load_svg_source_bytes(source_buffer, source_path.as_deref())?;

        // Reuse existing preview buffer for the same source if already open.
        let existing_preview_id = self.svg_preview_sources.iter().find_map(|(&bid, src)| {
            let same_buf = source_buffer.is_some() && src.source_buffer == source_buffer;
            let same_path = source_path.is_some() && src.source_path == source_path;
            (same_buf || same_path).then_some(bid)
        });

        if let Some(preview_id) = existing_preview_id
            && self.buffers.contains_key(&preview_id)
            && let Some(src) = self.svg_preview_sources.get(&preview_id).cloned()
        {
            let info =
                render_svg_to_png_file(&svg_bytes, resources_dir.as_deref(), &src.temp_png_path)?;
            let zoom = self.image_zooms.get(&preview_id).copied().unwrap_or(1.0);
            let (text, status) =
                self.build_svg_preview_buffer_state(&src.display_name, &info, zoom);
            if let Some(b) = self.buffers.get_mut(&preview_id) {
                b.set_virtual_content(&text);
            }
            self.image_infos.insert(preview_id, info);
            self.image_invalidations.push(src.temp_png_path);
            self.switch_buffer(preview_id);
            self.status_message = status;
            return Ok(preview_id);
        }

        let temp_png_path = Self::alloc_svg_preview_temp_path(&display_name);
        let info = render_svg_to_png_file(&svg_bytes, resources_dir.as_deref(), &temp_png_path)?;
        let (text, status) = self.build_svg_preview_buffer_state(&display_name, &info, 1.0);
        let id = self.create_buffer(BufferKind::Image(temp_png_path.clone()), &text);
        self.image_zooms.insert(id, 1.0);
        self.image_infos.insert(id, info);
        self.svg_preview_sources.insert(
            id,
            SvgPreviewSource {
                temp_png_path,
                display_name,
                source_buffer,
                source_path,
            },
        );
        self.switch_buffer(id);
        self.status_message = status;
        Ok(id)
    }

    pub(crate) fn build_image_buffer_state(
        &self,
        abs: &Path,
        zoom: f32,
    ) -> (String, Option<ImageInfo>, String) {
        let probed = probe_image_info(abs);
        if self.image_capabilities.supports_images() {
            match probed {
                Ok(info) => {
                    let status = Self::format_image_status(abs, &info, zoom);
                    (String::new(), Some(info), status)
                }
                Err(e) => {
                    tracing::warn!(
                        target: "vee_editor::image",
                        path = %abs.display(),
                        error = %e,
                        "failed to inspect image file"
                    );
                    let text = format!(
                        "Image Viewer\n\nFile: {}\nError: {e}\n\nPress `gx` to open externally, `r` to reload, `-` for Oil, or `q` to close.",
                        abs.display()
                    );
                    (text, None, format!("Image error: {e}"))
                }
            }
        } else {
            let mut lines = vec![
                "Image Viewer".to_string(),
                String::new(),
                format!("File: {}", abs.display()),
            ];
            let info = match probed {
                Ok(info) => {
                    lines.push(format!(
                        "Format: {} · {}×{} · {}",
                        info.format_name,
                        info.width,
                        info.height,
                        format_file_size(info.file_size),
                    ));
                    Some(info)
                }
                Err(e) => {
                    lines.push(format!("Info: {e}"));
                    None
                }
            };
            lines.push(String::new());
            lines.push(
                "Terminal does not support image rendering (requires Kitty Graphics Protocol, e.g. Ghostty or Kitty)."
                    .to_string(),
            );
            if self.image_capabilities.in_tmux {
                lines.push(
                    "Hint: Inside tmux, enable `set -g allow-passthrough on` and restart vee."
                        .to_string(),
                );
            }
            lines.push(String::new());
            lines.push("Press `gx` to open externally, `-` for Oil, or `q` to close.".to_string());
            (
                lines.join("\n"),
                info,
                "Image rendering is not supported in this terminal (requires Ghostty/Kitty)".into(),
            )
        }
    }

    /// Opens a raster image file as a dedicated `BufferKind::Image` buffer.
    pub fn open_image(&mut self, abs: &Path) -> Result<BufferId> {
        if let Some((&id, _)) = self
            .buffers
            .iter()
            .find(|(_, b)| matches!(&b.kind, BufferKind::Image(p) if p == abs))
        {
            self.switch_buffer(id);
            self.check_external_modifications(true);
            if let Some(info) = self.image_infos.get(&id)
                && self.image_capabilities.supports_images()
            {
                let zoom = self.image_zooms.get(&id).copied().unwrap_or(1.0);
                self.status_message = Self::format_image_status(abs, info, zoom);
            }
            return Ok(id);
        }

        let (text, info, status) = self.build_image_buffer_state(abs, 1.0);
        let id = self.create_buffer(BufferKind::Image(abs.to_path_buf()), &text);
        self.image_zooms.insert(id, 1.0);
        if let Some(info) = info {
            self.image_infos.insert(id, info);
        }
        self.record_buffer_mtime(id, abs);
        self.switch_buffer(id);
        self.status_message = status;

        if let Some(fff) = &self.fff {
            fff.record_file_open(abs);
        }
        Ok(id)
    }

    pub(crate) fn adjust_active_image_zoom(&mut self, delta: Option<f32>) {
        let id = self.active_buffer;
        let BufferKind::Image(path) = self.active().kind.clone() else {
            return;
        };
        let cur = self.image_zooms.get(&id).copied().unwrap_or(1.0);
        let next = match delta {
            Some(d) => clamp_zoom(((cur + d) * 100.0).round() / 100.0),
            None => 1.0,
        };
        self.image_zooms.insert(id, next);
        if let Some(info) = self.image_infos.get(&id)
            && self.image_capabilities.supports_images()
        {
            self.status_message = if let Some(svg_src) = self.svg_preview_sources.get(&id) {
                let label = format!("{} [svg preview]", svg_src.display_name);
                Self::format_image_status_label(&label, info, next)
            } else {
                Self::format_image_status(&path, info, next)
            };
        } else {
            let pct = (next * 100.0).round() as u32;
            self.status_message = format!("Image zoom: {pct}%");
        }
    }

    /// Reloads a file buffer from disk, or refreshes a Fugitive or Oil view buffer (`:e` / `:e!`).
    /// When `force == false`, refuses if the buffer has unsaved local edits.
    pub fn reload_buffer(&mut self, id: BufferId, force: bool) -> bool {
        if let Some(ok) = self.reload_fugitive_buffer(id) {
            self.highlight_cache.remove(&id);
            return ok;
        }
        let Some(buf) = self.buffers.get(&id) else {
            return false;
        };
        if let BufferKind::Oil(dir) = buf.kind.clone()
            && !self.archive_views.contains_key(&id)
        {
            if !force && buf.dirty {
                self.status_message = "No write since last change (add ! to override)".into();
                return false;
            }
            return match self.refresh_oil_buffer(id) {
                Ok(_) => {
                    self.status_message = format!("Reloaded {}", dir.display());
                    true
                }
                Err(e) => {
                    self.set_status_error(format!("Failed to read {}: {e}", dir.display()));
                    false
                }
            };
        }
        if let BufferKind::Image(path) = buf.kind.clone() {
            let zoom = self.image_zooms.get(&id).copied().unwrap_or(1.0);
            if let Some(svg_src) = self.svg_preview_sources.get(&id).cloned() {
                let res = self
                    .load_svg_source_bytes(svg_src.source_buffer, svg_src.source_path.as_deref())
                    .and_then(|(bytes, resources_dir)| {
                        render_svg_to_png_file(
                            &bytes,
                            resources_dir.as_deref(),
                            &svg_src.temp_png_path,
                        )
                    });
                return match res {
                    Ok(info) => {
                        let (text, status) =
                            self.build_svg_preview_buffer_state(&svg_src.display_name, &info, zoom);
                        if let Some(b) = self.buffers.get_mut(&id) {
                            b.set_virtual_content(&text);
                        }
                        self.image_infos.insert(id, info);
                        self.image_invalidations.push(svg_src.temp_png_path);
                        self.status_message = if self.image_capabilities.supports_images() {
                            status
                        } else {
                            format!("Reloaded {} [svg preview]", svg_src.display_name)
                        };
                        true
                    }
                    Err(e) => {
                        self.set_status_error(format!("SVG preview error: {e}"));
                        false
                    }
                };
            }
            let (text, info, status) = self.build_image_buffer_state(&path, zoom);
            if let Some(b) = self.buffers.get_mut(&id) {
                b.set_virtual_content(&text);
            }
            if let Some(info) = info {
                self.image_infos.insert(id, info);
            } else {
                self.image_infos.remove(&id);
            }
            self.record_buffer_mtime(id, &path);
            self.image_invalidations.push(path.clone());
            self.status_message = if self.image_capabilities.supports_images() {
                status
            } else {
                format!("Reloaded {}", path.display())
            };
            return true;
        }
        if matches!(buf.kind, BufferKind::Linked) {
            return self.reload_linked_buffer(id, force);
        }
        let BufferKind::File(path) = buf.kind.clone() else {
            self.status_message = "Not a file buffer".into();
            return false;
        };
        if !force && buf.dirty {
            self.status_message = "No write since last change (add ! to override)".into();
            return false;
        }
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => {
                self.set_status_error(format!("Failed to read {}: {e}", path.display()));
                return false;
            }
        };
        if let Some(buf) = self.buffers.get_mut(&id) {
            buf.rope = ropey::Rope::from_str(&text);
            buf.cursors.clamp_all(buf.rope.len_chars());
            buf.version += 1;
            buf.mark_saved();
        }
        if let Ok(meta) = std::fs::metadata(&path)
            && let Ok(mtime) = meta.modified()
        {
            self.buffer_mtimes.insert(id, mtime);
        }
        self.buffer_w12_mtimes.remove(&id);
        self.init_syntax_for_buffer(id);
        self.reload_git_base_and_signs(id);
        self.highlight_cache.remove(&id);
        self.notify_lsp_did_change(id);
        if !self.syncing_linked {
            self.sync_open_buffer_to_linked(id);
        }
        self.status_message = format!("Reloaded {}", path.display());
        true
    }

    /// Checks whether the active file buffer was modified externally on disk.
    /// If clean, auto-reloads it; if dirty, warns the user to run `:e!`.
    /// Returns `true` if any visible editor state changed.
    pub fn check_external_modifications(&mut self, force_check: bool) -> bool {
        if !force_check && self.last_mtime_check.elapsed() < std::time::Duration::from_secs(1) {
            return false;
        }
        self.last_mtime_check = std::time::Instant::now();
        let mut changed = self.check_git_index_changed();
        if self.check_external_oil_modifications(force_check) {
            changed = true;
        }
        let id = self.active_buffer;
        let Some(buf) = self.buffers.get(&id) else {
            return changed;
        };
        if let BufferKind::Image(path) = buf.kind.clone() {
            if let Ok(meta) = std::fs::metadata(&path)
                && let Ok(disk_mtime) = meta.modified()
                && self
                    .buffer_mtimes
                    .get(&id)
                    .copied()
                    .is_some_and(|m| m != disk_mtime)
                && self.reload_buffer(id, true)
            {
                changed = true;
            }
            return changed;
        }
        let BufferKind::File(path) = buf.kind.clone() else {
            return changed;
        };
        let Ok(meta) = std::fs::metadata(&path) else {
            return changed;
        };
        let Ok(disk_mtime) = meta.modified() else {
            return changed;
        };
        let prev_mtime = self.buffer_mtimes.get(&id).copied();
        if prev_mtime.is_some_and(|m| m != disk_mtime) {
            if !buf.dirty {
                if self.reload_buffer(id, true) {
                    self.status_message = format!(
                        "File changed on disk; reloaded {}",
                        path.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.display().to_string())
                    );
                    changed = true;
                }
            } else if self.buffer_w12_mtimes.get(&id).copied() != Some(disk_mtime)
                && self.can_open_prompt()
            {
                // `W12`: postpone until no other modal is open. Record the warned mtime
                // separately from `buffer_mtimes` so `:w` still warns if the user picks `[O]K`.
                self.buffer_w12_mtimes.insert(id, disk_mtime);
                self.open_prompt(PromptKind::FileChanged { buffer: id });
                changed = true;
            }
        } else if prev_mtime.is_none() {
            self.buffer_mtimes.insert(id, disk_mtime);
        }
        changed
    }

    /// Whether a file buffer's file has a different mtime on disk than when it was last read/written.
    pub(crate) fn changed_on_disk_since_read(&self, id: BufferId) -> bool {
        let Some(path) = self.buffers.get(&id).and_then(|b| b.kind.file_path()) else {
            return false;
        };
        let disk = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        matches!((self.buffer_mtimes.get(&id), disk), (Some(seen), Some(disk)) if *seen != disk)
    }

    /// Re-reads git index bases (and signs) of every open file buffer when the git index file
    /// changed on disk since the last check. One `stat` per call; no subprocess unless changed.
    /// Returns `true` if the git index changed.
    pub(crate) fn check_git_index_changed(&mut self) -> bool {
        let Some(root) = self.git_root.clone() else {
            return false;
        };
        let stamp = read_git_index_stamp(&root);
        let prev = self.git_index_stamp.replace(stamp);
        if prev.is_none_or(|p| p == stamp) {
            return false;
        }
        let ids: Vec<BufferId> = self.git_base_cache.keys().copied().collect();
        for id in ids {
            if self.buffers.contains_key(&id) {
                self.reload_git_base_and_signs(id);
            } else {
                self.git_base_cache.remove(&id);
            }
        }
        true
    }

    /// Updates the editor's workspace root directory (and refreshes git/fff context).
    pub fn set_workspace_root(&mut self, dir: PathBuf) {
        let canonical = vee_core::path::canonicalize_path(&dir);
        let prev_canonical = vee_core::path::canonicalize_path(&self.workspace_root);
        if canonical != prev_canonical {
            self.previous_workspace_root = Some(prev_canonical);
        }
        self.workspace_root = canonical.clone();
        self.git_root = vee_git::find_repo_root(&self.workspace_root);
        self.git_index_stamp = self.git_root.as_deref().map(read_git_index_stamp);
        self.git_branch = self.git_root.as_deref().and_then(vee_git::current_branch);
        self.invalidate_git_completion_caches();
        if self.fff_enabled {
            let (fff, err) = Self::init_fff_engine(&self.workspace_root);
            self.fff = fff;
            self.fff_init_error = err;
            self.fff_was_scanning = false;
        }
        self.status_message = format!("root: {}", self.workspace_root.display());
    }

    /// Changes the editor's current working directory (workspace root, git/fff context,
    /// and process cwd) with user notification. Returns `true` on success.
    pub fn change_working_directory(&mut self, dir: PathBuf) -> bool {
        self.change_working_directory_with_source(dir, "cwd", "Directory")
    }

    pub(crate) fn change_working_directory_with_source(
        &mut self,
        dir: PathBuf,
        notif_key: &str,
        notif_title: &str,
    ) -> bool {
        if !dir.exists() {
            let msg = format!("Directory not found: {}", dir.display());
            self.status_message = msg.clone();
            self.upsert_notification(
                Some(notif_key.to_string()),
                notif_title,
                msg,
                NotificationLevel::Error,
                Some(std::time::Duration::from_secs(4)),
            );
            return false;
        }
        if !dir.is_dir() {
            let msg = format!("Not a directory: {}", dir.display());
            self.status_message = msg.clone();
            self.upsert_notification(
                Some(notif_key.to_string()),
                notif_title,
                msg,
                NotificationLevel::Error,
                Some(std::time::Duration::from_secs(4)),
            );
            return false;
        }
        self.set_workspace_root(dir);
        #[cfg(not(test))]
        {
            if let Err(e) =
                std::env::set_current_dir(vee_core::path::to_os_path(&self.workspace_root))
            {
                tracing::warn!(
                    target: "vee_editor::cwd",
                    dir = %self.workspace_root.display(),
                    error = %e,
                    "failed to update process current directory"
                );
            }
        }
        if let Some(ref bin) = self.zoxide_bin {
            record_zoxide_visit(bin.clone(), self.workspace_root.clone());
        }
        let msg = format!("Directory changed to {}", self.workspace_root.display());
        self.status_message = msg.clone();
        self.upsert_notification(
            Some(notif_key.to_string()),
            notif_title,
            msg,
            NotificationLevel::Info,
            Some(std::time::Duration::from_secs(3)),
        );
        true
    }

    pub(crate) fn record_buffer_mtime(&mut self, id: BufferId, path: &Path) {
        if let Ok(meta) = std::fs::metadata(path)
            && let Ok(mtime) = meta.modified()
        {
            self.buffer_mtimes.insert(id, mtime);
        }
    }

    /// Waits for any in-flight background formatting job for `id` to complete and applies it.
    /// Used by `:wq`/`:x` so quitting immediately after save doesn't drop format-on-save.
    pub async fn flush_pending_format(&mut self, id: BufferId) {
        while self.format_in_flight.contains_key(&id) {
            let Some(ready) = self.format_ready_rx.recv().await else {
                break;
            };
            self.handle_format_ready(ready);
        }
    }

    pub(crate) fn handle_format_ready(&mut self, ready: FormatReady) {
        if self.format_in_flight.get(&ready.buffer_id) == Some(&ready.seq) {
            self.format_in_flight.remove(&ready.buffer_id);
        } else if self.format_in_flight.contains_key(&ready.buffer_id) {
            // Superseded by a newer format request on the same buffer.
            return;
        }

        match ready.outcome {
            FormatOutcome::Applied { tx, formatter_name } => {
                let version_matches = self
                    .buffers
                    .get(&ready.buffer_id)
                    .is_some_and(|b| b.version == ready.buffer_version);
                if !version_matches {
                    if !ready.on_save {
                        self.status_message =
                            "Format skipped (buffer modified while formatting)".into();
                    }
                    return;
                }
                if !tx.is_empty() {
                    self.apply_tx_to_buffer(ready.buffer_id, tx, "format", Assoc::Before);
                    if self.active_buffer == ready.buffer_id {
                        self.clamp_normal_cursors();
                    }
                    if let Some(target) = ready.save_path {
                        let text = self
                            .buffers
                            .get(&ready.buffer_id)
                            .map(|b| b.text())
                            .unwrap_or_default();
                        match std::fs::write(&target, &text) {
                            Ok(()) => {
                                if let Some(b) = self.buffers.get_mut(&ready.buffer_id) {
                                    b.mark_saved();
                                    if self.config.undofile
                                        && b.undo_tree.nodes().len() > 1
                                        && let Some(undo_dir) = self.config.resolved_undo_dir()
                                    {
                                        let undo_path =
                                            vee_core::undo_file_path_for(&undo_dir, &target);
                                        if let Err(e) =
                                            b.undo_tree.save_compressed(&undo_path, &text)
                                        {
                                            tracing::warn!(
                                                target: "vee_editor::undo",
                                                path = %undo_path.display(),
                                                error = %e,
                                                "failed to save compressed undo tree"
                                            );
                                        }
                                    }
                                }
                                if let Ok(meta) = std::fs::metadata(&target)
                                    && let Ok(mtime) = meta.modified()
                                {
                                    self.buffer_mtimes.insert(ready.buffer_id, mtime);
                                }
                                self.buffer_w12_mtimes.remove(&ready.buffer_id);
                                self.reload_git_base_and_signs(ready.buffer_id);
                                self.notify_lsp_did_save(ready.buffer_id, &target, &text);
                                self.status_message = format!(
                                    "\"{}\" {}B written (formatted with {formatter_name})",
                                    target.display(),
                                    text.len()
                                );
                            }
                            Err(e) => self.set_status_error(format!("Write error: {e}")),
                        }
                    } else if !ready.on_save {
                        self.status_message = format!("Formatted with {formatter_name}");
                    }
                } else if !ready.on_save {
                    self.status_message = format!("Formatted with {formatter_name}");
                }
            }
            FormatOutcome::Failed(msg) => {
                tracing::warn!(
                    target: "vee_editor::format",
                    on_save = ready.on_save,
                    "{msg}"
                );
                if !ready.on_save {
                    self.status_message = msg;
                }
            }
            FormatOutcome::Skipped => {}
        }
    }

    /// Safely auto-saves a single `BufferKind::File` buffer if dirty, writable, not externally
    /// modified on disk, and no blocking prompt is active. Returns `true` if written.
    pub fn auto_save_buffer(&mut self, id: BufferId) -> bool {
        if self.pending_prompt.is_some() {
            return false;
        }
        let path = match self.buffers.get(&id) {
            Some(b) if b.dirty && !b.readonly => match &b.kind {
                BufferKind::File(p) => p.clone(),
                _ => return false,
            },
            _ => return false,
        };
        if self.changed_on_disk_since_read(id) {
            return false;
        }
        let text = self.buffers[&id].text();
        if let Err(e) = std::fs::write(&path, &text) {
            tracing::warn!(
                target: "vee_editor::autosave",
                path = %path.display(),
                error = %e,
                "auto-save write failed"
            );
            return false;
        }
        if let Some(buf) = self.buffers.get_mut(&id) {
            buf.mark_saved();
        }
        self.last_edit_at.remove(&id);
        if self.config.undofile
            && let Some(buf) = self.buffers.get(&id)
            && buf.undo_tree.nodes().len() > 1
            && let Some(undo_dir) = self.config.resolved_undo_dir()
        {
            let undo_path = vee_core::undo_file_path_for(&undo_dir, &path);
            if let Err(e) = buf.undo_tree.save_compressed(&undo_path, &text) {
                tracing::warn!(
                    target: "vee_editor::undo",
                    path = %undo_path.display(),
                    error = %e,
                    "failed to save compressed undo tree during auto-save"
                );
            }
        }
        if let Ok(meta) = std::fs::metadata(&path)
            && let Ok(mtime) = meta.modified()
        {
            self.buffer_mtimes.insert(id, mtime);
        }
        self.buffer_w12_mtimes.remove(&id);
        self.reload_git_base_and_signs(id);
        self.notify_lsp_did_save(id, &path, &text);
        if self.config.auto_save.format_on_auto_save && self.mode != Mode::Insert {
            self.dispatch_format_buffer(id, true, Some(path));
        }
        true
    }

    pub(crate) fn auto_save_all_eligible(&mut self) {
        let ids: Vec<BufferId> = self.buffers.keys().copied().collect();
        for id in ids {
            self.auto_save_buffer(id);
        }
    }

    pub(crate) fn poll_autosave(&mut self) -> bool {
        if self.config.auto_save.mode != crate::config::AutoSaveMode::AfterDelay {
            return false;
        }
        let delay = std::time::Duration::from_millis(self.config.auto_save.delay_ms);
        let now = std::time::Instant::now();
        let ready: Vec<BufferId> = self
            .last_edit_at
            .iter()
            .filter_map(|(&id, &at)| (now.duration_since(at) >= delay).then_some(id))
            .collect();
        let mut saved_any = false;
        for id in ready {
            if self.auto_save_buffer(id) {
                saved_any = true;
            } else {
                self.last_edit_at.remove(&id);
            }
        }
        saved_any
    }

    /// Reinitializes all config-dependent subsystems in-place (theme, keymaps, zen mode,
    /// Tree-sitter registry & highlights, LSP clients/caches, grapple, git caches, popups).
    pub fn apply_config(&mut self, cfg: EditorConfig, langs: LanguagesConfig) {
        self.theme = crate::config::load_theme(&cfg.theme);
        self.default_keymaps = Self::compile_default_keymaps(cfg.leader, self.zoxide_bin.is_some());
        self.keymaps = cfg.keys.compile(cfg.leader);
        self.special_buffers = SpecialBufferRegistry::from_keymaps(&self.default_keymaps);
        self.saved_line_numbers = cfg.show_line_numbers;
        self.saved_signcolumn = cfg.show_signcolumn;
        self.saved_listchars_enabled = cfg.listchars.enabled;

        let syntax_cfg = cfg.treesitter.to_syntax_config();
        let new_log_level = cfg.log.resolved_level();
        self.config = cfg;
        self.languages = langs;
        vee_core::logging::set_log_level(new_log_level);
        tracing::info!(
            target: "vee_editor::config",
            theme = %self.theme.name,
            log_level = %new_log_level.as_str(),
            "applied editor configuration"
        );

        // Reinitialize zen mode cleanly from the reloaded config
        self.zen_mode = false;
        if self.config.zen.start_enabled {
            self.toggle_zen_mode();
        }

        // Clear transient key/popup/completion caches that may reference old keymaps or config
        self.pending_custom_keys.clear();
        self.pending_since = None;
        self.clear_cmdline_suggestions();
        self.cmp = None;
        self.cursor_popup = None;
        self.yank_highlight = None;
        self.grapple_store = None;
        self.invalidate_git_completion_caches();

        // Rebuild Tree-sitter registry and re-initialize syntax for all open file buffers
        self.syntax_registry = Arc::new(SyntaxRegistry::with_config(syntax_cfg));
        self.syntax_states.clear();
        self.highlight_cache.clear();

        // Reset LSP clients/caches (old child processes terminate via kill_on_drop)
        self.lsp_clients.clear();
        self.lsp_spawning.clear();
        self.lsp_spawn_errors.clear();
        self.lsp_opened_docs.clear();
        self.lsp_diagnostics.clear();
        self.lsp_document_colors.clear();
        self.lsp_server_display_names.clear();
        self.invalidate_lsp_buffer_cache();
        self.hover_cache.clear();
        self.hover_in_flight = None;
        self.local_spell_engine = None;

        let buffer_ids: Vec<BufferId> = self.buffer_order.clone();
        for id in &buffer_ids {
            if let Some(buf) = self.buffers.get_mut(id) {
                buf.diagnostics.clear();
                buf.document_colors.clear();
                buf.highlights.clear();
                if self.config.wrap {
                    buf.scroll_col = 0;
                }
            }
        }
        for id in buffer_ids {
            let is_file = self
                .buffers
                .get(&id)
                .is_some_and(|b| matches!(b.kind, BufferKind::File(_)));
            if is_file {
                self.init_syntax_for_buffer(id);
                if self.config.enable_lsp {
                    self.ensure_lsp_for_buffer(id);
                }
            }
        }
    }

    pub fn reload_config_from_dir(&mut self, dir: &Path) {
        match crate::config::try_load_config_from_dir(dir) {
            Ok((cfg, langs)) => {
                self.apply_config(cfg, langs);
                self.status_message = format!("Reloaded config (theme: {})", self.theme.name);
            }
            Err(e) => {
                self.set_status_error(format!("Config reload error: {e}"));
            }
        }
    }

    pub fn reload_config(&mut self) {
        match crate::config::try_load_config() {
            Ok((cfg, langs)) => {
                self.apply_config(cfg, langs);
                self.status_message = format!("Reloaded config (theme: {})", self.theme.name);
            }
            Err(e) => {
                self.set_status_error(format!("Config reload error: {e}"));
            }
        }
    }

    /// Returns the first modified buffer blocking editor exit (preferring the active buffer).
    pub(crate) fn first_dirty_buffer(&self) -> Option<BufferId> {
        if self.active().dirty {
            return Some(self.active_buffer);
        }
        self.first_other_dirty_buffer()
    }

    /// Returns the first modified buffer other than the currently active buffer.
    pub(crate) fn first_other_dirty_buffer(&self) -> Option<BufferId> {
        self.buffer_order
            .iter()
            .copied()
            .find(|&id| id != self.active_buffer && self.buffers.get(&id).is_some_and(|b| b.dirty))
            .or_else(|| {
                self.buffers
                    .iter()
                    .find_map(|(&id, b)| (id != self.active_buffer && b.dirty).then_some(id))
            })
    }

    pub(crate) fn refuse_quit_for_dirty(&mut self, dirty_id: BufferId) {
        self.status_message = self.dirty_quit_error(dirty_id);
        if dirty_id != self.active_buffer {
            self.switch_buffer(dirty_id);
        }
    }

    pub(crate) fn dirty_quit_error(&self, id: BufferId) -> String {
        if id == self.active_buffer {
            "E37: No write since last change (add ! to override)".into()
        } else {
            let name = self
                .buffers
                .get(&id)
                .map(|b| b.kind.display_name())
                .unwrap_or_else(|| format!("#{id:?}"));
            format!("E162: No write since last change for buffer \"{name}\" (use :qa! to override)")
        }
    }

    /// Prepares the editor to cleanly restart the current executable in-place.
    pub(crate) fn request_restart(&mut self, force: bool, arg: &str) {
        if !force && self.buffers.values().any(|b| b.dirty) {
            self.status_message = "No write since last change (add ! to override)".into();
            return;
        }
        let target_arg = if !arg.is_empty() {
            Some(arg.to_string())
        } else {
            match &self.active().kind {
                BufferKind::File(path) => Some(path.to_string_lossy().into_owned()),
                BufferKind::Oil(dir) => Some(dir.to_string_lossy().into_owned()),
                _ => self
                    .buffer_order
                    .iter()
                    .rev()
                    .find_map(|id| self.buffers.get(id)?.kind.file_path())
                    .map(|p| p.to_string_lossy().into_owned()),
            }
        };
        self.restart_args = target_arg.into_iter().collect();
        self.should_restart = true;
        self.should_quit = true;
    }

    /// Removes trailing spaces and tabs from every line in the active buffer as one undoable transaction.
    /// Returns the number of lines modified.
    pub fn trim_trailing_whitespace_in_active_buffer(&mut self) -> usize {
        self.trim_trailing_whitespace_in_buffer(self.active_buffer)
    }

    pub fn trim_trailing_whitespace_in_buffer(&mut self, id: BufferId) -> usize {
        let Some(buf) = self.buffers.get(&id) else {
            return 0;
        };
        let total = buf.line_count();
        let is_linked = matches!(buf.kind, BufferKind::Linked);
        let mut changes = Vec::new();
        for l in 0..total {
            if is_linked && self.is_linked_header_line(id, l) {
                continue;
            }
            let line_start = buf.rope.line_to_char(l);
            let slice = buf.rope.line(l);
            let mut end = slice.len_chars();
            while end > 0 && matches!(slice.char(end - 1), '\n' | '\r') {
                end -= 1;
            }
            let content_end = end;
            while end > 0 && matches!(slice.char(end - 1), ' ' | '\t') {
                end -= 1;
            }
            if end < content_end {
                changes.push(Change::new(line_start + end, line_start + content_end, ""));
            }
        }
        let count = changes.len();
        if !changes.is_empty() {
            self.apply_tx_to_buffer(
                id,
                Transaction::from_changes(changes),
                "trim trailing whitespace",
                Assoc::Before,
            );
        }
        count
    }

    pub(crate) async fn save_active_buffer(&mut self, path_override: Option<&str>) {
        self.save_active_buffer_with(path_override, false).await;
    }

    pub(crate) async fn save_active_buffer_with(
        &mut self,
        path_override: Option<&str>,
        force: bool,
    ) {
        if self
            .cursor_popup
            .as_ref()
            .is_some_and(|p| p.kind == CursorPopupKind::LspRename && p.focused)
        {
            self.lsp_rename_confirm().await;
            return;
        }
        let id = self.active_buffer;
        let kind = self.active().kind.clone();

        match kind {
            BufferKind::CommandWindow => {
                if let Some(cmd) = self.close_command_window()
                    && !cmd.is_empty()
                {
                    Box::pin(self.execute_ex_command(&cmd)).await;
                }
            }
            BufferKind::Quickfix => {
                self.save_quickfix_buffer();
            }
            BufferKind::Linked => {
                self.save_linked_buffer(force);
            }
            BufferKind::Oil(_) => {
                if self.archive_views.contains_key(&id) {
                    self.status_message =
                        "oil: archive view is read-only (use <leader>7u or :OilUnpack to extract)"
                            .into();
                    return;
                }
                // Gather all modified oil buffers plus the active oil buffer (mirrors oil.nvim mutator).
                let mut target_ids: Vec<BufferId> = self
                    .oil_views
                    .keys()
                    .copied()
                    .filter(|bid| {
                        !self.archive_views.contains_key(bid)
                            && (*bid == id || self.buffers.get(bid).is_some_and(|b| b.dirty))
                    })
                    .collect();
                target_ids.sort_by_key(|b| b.0);

                if target_ids.is_empty() {
                    return;
                }

                let snapshots: Vec<(OilView, String)> = target_ids
                    .iter()
                    .filter_map(|bid| {
                        let view = self.oil_views.get(bid)?.clone();
                        let text = self.buffers.get(bid)?.text();
                        Some((view, text))
                    })
                    .collect();
                let inputs: Vec<(&OilView, &str)> =
                    snapshots.iter().map(|(v, t)| (v, t.as_str())).collect();

                let ops = match self.oil_cache.try_plan_multi_buffer_operations(&inputs) {
                    Ok(ops) => ops,
                    Err(err) => {
                        let msg = err.to_string();
                        self.pending_oil_ops = None;
                        self.status_message = msg.clone();
                        self.set_confirm_overlay(
                            "Confirm oil.nvim changes (aborted)",
                            vec![
                                format!("Error: {msg}"),
                                String::new(),
                                "Operation aborted. Resolve the issue in the buffer and run :w again.".into(),
                                "Press any key to dismiss.".into(),
                            ],
                            vee_core::LogLevel::Error,
                        );
                        return;
                    }
                };
                if ops.is_empty() {
                    for bid in &target_ids {
                        if let Some(b) = self.buffers.get_mut(bid) {
                            b.dirty = false;
                        }
                    }
                    self.status_message = "oil: no filesystem changes".into();
                    return;
                }
                let base_dir = if target_ids.len() > 1 {
                    self.workspace_root.clone()
                } else {
                    self.oil_views
                        .get(&id)
                        .map(|v| v.dir.clone())
                        .unwrap_or_else(|| self.workspace_root.clone())
                };
                let mut lines: Vec<String> = ops.iter().map(|o| o.describe(&base_dir)).collect();
                lines.push(String::new());
                lines.push("Apply these filesystem changes? [y/N]".into());
                self.pending_oil_ops = Some((id, ops));
                self.set_confirm_overlay(
                    "Confirm oil.nvim changes",
                    lines,
                    vee_core::LogLevel::Info,
                );
            }
            BufferKind::File(existing_path) => {
                match self.save_file_buffer(id, &existing_path, path_override, force) {
                    SaveFileOutcome::Written { target, bytes } => {
                        self.status_message =
                            format!("\"{}\" {}B written", target.display(), bytes);
                    }
                    SaveFileOutcome::Conflict => {
                        self.open_prompt(PromptKind::WriteConflict {
                            buffer: id,
                            path_override: path_override.map(str::to_string),
                        });
                    }
                    SaveFileOutcome::Error(e) => {
                        self.set_status_error(format!("Write error: {e}"));
                    }
                }
            }
            BufferKind::Scratch(_) => {
                if let Some(p) = path_override {
                    if self.config.trim_trailing_whitespace {
                        self.trim_trailing_whitespace_in_active_buffer();
                    }
                    let target = self.resolve_user_path(Path::new(p));
                    let text = self.active().text();
                    match std::fs::write(&target, &text) {
                        Ok(()) => {
                            self.active_mut().kind = BufferKind::File(target.clone());
                            self.active_mut().mark_saved();
                            self.record_buffer_mtime(id, &target);
                            self.refresh_clean_oil_buffers_for_parent(&target);
                            self.status_message = format!("\"{}\" written", target.display());
                        }
                        Err(e) => {
                            self.set_status_error(format!("Write error: {e}"));
                        }
                    }
                } else {
                    self.status_message = "No file name (use :w <path>)".into();
                }
            }
            _ => {
                self.status_message = "Buffer is read-only".into();
            }
        }
    }

    pub(crate) fn save_file_buffer(
        &mut self,
        id: BufferId,
        existing_path: &Path,
        path_override: Option<&str>,
        force: bool,
    ) -> SaveFileOutcome {
        if self.config.trim_trailing_whitespace {
            self.trim_trailing_whitespace_in_buffer(id);
        }
        let target = path_override
            .map(|p| self.resolve_user_path(Path::new(p)))
            .unwrap_or_else(|| existing_path.to_path_buf());
        if !force && target == existing_path && self.changed_on_disk_since_read(id) {
            return SaveFileOutcome::Conflict;
        }
        let Some(text) = self.buffers.get(&id).map(Buffer::text) else {
            return SaveFileOutcome::Error("Buffer not found".into());
        };
        let bytes = text.len();
        match std::fs::write(&target, &text) {
            Ok(()) => {
                let lang_opt = if let Some(buf) = self.buffers.get_mut(&id) {
                    buf.mark_saved();
                    if self.config.undofile
                        && buf.undo_tree.nodes().len() > 1
                        && let Some(undo_dir) = self.config.resolved_undo_dir()
                    {
                        let undo_path = vee_core::undo_file_path_for(&undo_dir, &target);
                        if let Err(e) = buf.undo_tree.save_compressed(&undo_path, &text) {
                            tracing::warn!(
                                target: "vee_editor::undo",
                                path = %undo_path.display(),
                                error = %e,
                                "failed to save compressed undo tree"
                            );
                        }
                    }
                    buf.language.clone()
                } else {
                    None
                };
                self.record_buffer_mtime(id, &target);
                self.buffer_w12_mtimes.remove(&id);
                self.reload_git_base_and_signs(id);
                self.refresh_clean_oil_buffers_for_parent(&target);
                self.notify_lsp_did_save(id, &target, &text);
                if !self.syncing_linked {
                    self.sync_open_buffer_to_linked(id);
                }
                // Non-blocking format_after_save: buffer remains 100% responsive while formatting.
                if let Some(lang) = lang_opt
                    && self.config.format.should_format_on_save(&lang)
                {
                    self.dispatch_format_buffer(id, true, Some(target.clone()));
                }
                SaveFileOutcome::Written { target, bytes }
            }
            Err(e) => SaveFileOutcome::Error(e.to_string()),
        }
    }

    /// `:wa` / `:wall` / `:wa!`: writes all modified file-backed buffers.
    pub(crate) async fn save_all_buffers(&mut self, force: bool) -> Vec<BufferId> {
        let mut dirty_files: Vec<(BufferId, PathBuf)> = Vec::new();
        let mut dirty_linked: Vec<BufferId> = Vec::new();
        let mut unnamed_dirty = 0usize;
        for &bid in &self.buffer_order {
            let Some(buf) = self.buffers.get(&bid) else {
                continue;
            };
            if !buf.dirty {
                continue;
            }
            match &buf.kind {
                BufferKind::File(path) => dirty_files.push((bid, path.clone())),
                BufferKind::Linked => dirty_linked.push(bid),
                BufferKind::Scratch(_) => unnamed_dirty += 1,
                _ => {}
            }
        }

        let mut written_ids = Vec::new();
        let mut linked_written_files = 0usize;
        let mut conflicts = 0usize;
        let mut errors: Vec<String> = Vec::new();

        for (bid, path) in dirty_files {
            match self.save_file_buffer(bid, &path, None, force) {
                SaveFileOutcome::Written { .. } => written_ids.push(bid),
                SaveFileOutcome::Conflict => conflicts += 1,
                SaveFileOutcome::Error(e) => {
                    errors.push(format!("{}: {e}", path.display()));
                }
            }
        }
        for lid in dirty_linked {
            let (lw, lc, lerrs) = self.save_linked_buffer_by_id(lid, force);
            linked_written_files += lw;
            conflicts += lc;
            errors.extend(lerrs);
            if lw > 0 {
                written_ids.push(lid);
            }
        }

        let total_written = written_ids.len()
            + linked_written_files.saturating_sub(
                written_ids
                    .iter()
                    .filter(|id| {
                        self.buffers
                            .get(id)
                            .is_some_and(|b| matches!(b.kind, BufferKind::Linked))
                    })
                    .count(),
            );
        let mut parts = Vec::new();
        if total_written > 0 {
            let noun = if total_written == 1 {
                "buffer"
            } else {
                "buffers"
            };
            parts.push(format!("Wrote {total_written} {noun}"));
        }
        if conflicts > 0 {
            parts.push(format!("{conflicts} skipped (modified on disk, use :wa!)"));
        }
        if !errors.is_empty() {
            parts.push(format!("{} error(s): {}", errors.len(), errors[0]));
        }
        if unnamed_dirty > 0 {
            parts.push(format!("{unnamed_dirty} unnamed buffer(s) skipped"));
        }

        self.status_message = if parts.is_empty() {
            "No modified buffers to write".into()
        } else {
            parts.join("; ")
        };

        if !written_ids.is_empty() {
            let file_noun = if written_ids.len() == 1 {
                "file"
            } else {
                "files"
            };
            let toast_msg = if conflicts == 0 && errors.is_empty() {
                format!("Saved {} {file_noun}", written_ids.len())
            } else {
                self.status_message.clone()
            };
            self.upsert_notification(
                Some("ex:write-all".into()),
                "Write All",
                toast_msg,
                NotificationLevel::Success,
                Some(std::time::Duration::from_secs(3)),
            );
        }
        written_ids
    }

    pub(crate) async fn format_active_buffer(&mut self, on_save: bool) -> bool {
        self.dispatch_format_buffer(self.active_buffer, on_save, None)
    }

    /// Dispatches formatting asynchronously on a background `tokio::spawn` task so the editor
    /// remains 100% responsive while external formatters or LSP formatting run.
    pub(crate) fn dispatch_format_buffer(
        &mut self,
        buf_id: BufferId,
        on_save: bool,
        save_path: Option<PathBuf>,
    ) -> bool {
        if !self.config.format.enabled {
            if !on_save {
                self.status_message = "Format: disabled in config".into();
            }
            return false;
        }
        let Some(buf) = self.buffers.get(&buf_id) else {
            return false;
        };
        let Some(lang) = buf.language.clone() else {
            if !on_save {
                self.status_message = "Format: unknown language".into();
            }
            return false;
        };
        let buffer_version = buf.version;
        let original = buf.text();
        let file_path = buf.kind.file_path().map(PathBuf::from);
        let resolved = self
            .config
            .format
            .resolve_formatter(&lang, &self.languages)
            .map(|r| {
                let spec = FormatterSpec {
                    command: r.command.to_string_lossy().into_owned(),
                    args: r.args,
                    cwd: Some(self.workspace_root.clone()),
                    timeout_ms: r.timeout_ms,
                };
                (spec, r.display_name)
            });
        let lsp_fallback = self.config.format.lsp_fallback;
        let lsp_client = if lsp_fallback {
            self.clients_for_buffer(buf_id)
                .into_iter()
                .map(|(_, c)| c)
                .find(|c| c.supports_formatting())
        } else {
            None
        };
        if resolved.is_none() && (lsp_client.is_none() || file_path.is_none()) {
            return false;
        }

        let lsp_timeout_ms = self.config.format.timeout_ms.max(100);
        let tab_size = self.config.tab_size;

        self.format_seq = self.format_seq.wrapping_add(1);
        let seq = self.format_seq;
        self.format_in_flight.insert(buf_id, seq);
        let tx_out = self.format_ready_tx.clone();

        tokio::spawn(async move {
            let mut ext_err: Option<String> = None;
            let mut allow_lsp_fallback = true;
            if let Some((spec, display_name)) = resolved {
                match run_external_formatter_for_path(&spec, &original, file_path.as_deref()).await
                {
                    Ok(formatted) => {
                        let tx = if formatted != original {
                            diff_to_transaction(&original, &formatted)
                        } else {
                            Transaction::empty()
                        };
                        let _ = tx_out.send(FormatReady {
                            seq,
                            buffer_id: buf_id,
                            buffer_version,
                            on_save,
                            save_path,
                            outcome: FormatOutcome::Applied {
                                tx,
                                formatter_name: display_name,
                            },
                        });
                        return;
                    }
                    Err(e) => {
                        // Only fall back to LSP formatting when the external formatter binary
                        // itself is not installed; never fall back when it ran and rejected
                        // the file (e.g. syntax errors), which would let LSP mangle broken code.
                        let binary_missing = e.chain().any(|cause| {
                            cause
                                .downcast_ref::<std::io::Error>()
                                .is_some_and(|io_err| io_err.kind() == std::io::ErrorKind::NotFound)
                        });
                        allow_lsp_fallback = binary_missing;
                        ext_err = Some(format!("Formatter `{display_name}` failed: {e}"));
                    }
                }
            }

            if allow_lsp_fallback
                && let (Some(client), Some(path)) = (lsp_client, file_path)
                && let Ok(Ok(edits)) = tokio::time::timeout(
                    std::time::Duration::from_millis(lsp_timeout_ms),
                    client.formatting(&path, tab_size),
                )
                .await
            {
                let rope = ropey::Rope::from_str(&original);
                let changes: Vec<Change> = edits
                    .into_iter()
                    .map(|(sl, sc, el, ec, new_text)| {
                        let from = (motion::line_start_char(&rope, sl) + sc).min(rope.len_chars());
                        let to = (motion::line_start_char(&rope, el) + ec).min(rope.len_chars());
                        Change::new(from, to, new_text)
                    })
                    .collect();
                let tx = if changes.is_empty() {
                    Transaction::empty()
                } else {
                    Transaction::from_changes(changes)
                };
                let _ = tx_out.send(FormatReady {
                    seq,
                    buffer_id: buf_id,
                    buffer_version,
                    on_save,
                    save_path,
                    outcome: FormatOutcome::Applied {
                        tx,
                        formatter_name: "LSP".into(),
                    },
                });
                return;
            }

            let outcome = match ext_err {
                Some(msg) => FormatOutcome::Failed(msg),
                None => FormatOutcome::Skipped,
            };
            let _ = tx_out.send(FormatReady {
                seq,
                buffer_id: buf_id,
                buffer_version,
                on_save,
                save_path,
                outcome,
            });
        });
        true
    }

    // ========================================================================
    // Git Hunks & LSP Features
    // ========================================================================

    pub(crate) fn close_all_buffers(&mut self) {
        self.buffers.clear();
        self.buffer_order.clear();
        self.oil_views.clear();
        self.oil_cache.clear();
        self.linked_views.clear();
        self.linked_buffer = None;
        self.git_status_views.clear();
        for (_, tx) in self.git_editor_sessions.drain() {
            let _ = tx.send(1);
        }
        self.undotree_maps.clear();
        self.syntax_states.clear();
        self.highlight_cache.clear();
        self.git_base_cache.clear();
        self.git_hunks.clear();
        self.buffer_mtimes.clear();
        self.buffer_w12_mtimes.clear();
        let scratch = self.create_buffer(BufferKind::Scratch("[No Name]".into()), "");
        self.active_buffer = scratch;
        self.windows.only();
        self.windows.active_window_mut().buffer = scratch;
        self.jumplist.clear();
        self.jumplist_is_search.clear();
        self.jump_index = 0;
        self.active_search_cache = None;
        self.buffer_history = vec![scratch];
        self.buffer_history_idx = 0;
        self.previous_buffer = None;
        self.status_message = "Closed all buffers".into();
    }

    pub(crate) fn yank_relative_path(&mut self) {
        let rel = match self.active().kind.file_path() {
            Some(p) => vee_core::path::relative_display_path(p, &self.workspace_root),
            None => self.active().kind.display_name(),
        };
        let content = RegisterContent::charwise(rel.clone());
        self.register_write_yank(Some('+'), content);
        self.status_message = format!("Yanked path: {rel}");
    }

    /// Opens `path` and moves the cursor to `(line, col)`, recording a single origin jump beforehand.
    pub async fn goto_path_location(
        &mut self,
        path: &Path,
        line: usize,
        col: Option<usize>,
    ) -> Result<BufferId> {
        self.record_current_jump();
        let id = self.open_path(path).await?;
        self.jump_to_line_col(line, col);
        Ok(id)
    }

    pub(crate) fn jump_to_line_col(&mut self, line: usize, col: Option<usize>) {
        if matches!(self.active().kind, BufferKind::Oil(_)) {
            return;
        }
        if self.active().rope.len_lines() == 0 {
            return;
        }
        let buf = self.active_mut();
        let target_line = line.min(buf.rope.len_lines().saturating_sub(1));
        if buf.is_line_hidden_by_fold(target_line) {
            buf.unfold_line(target_line);
        }
        let line_start = motion::line_start_char(&buf.rope, target_line);
        let line_len = buf
            .rope
            .line(target_line)
            .chars()
            .take_while(|&c| c != '\n' && c != '\r')
            .count();
        let clamped_col = col.unwrap_or(0).min(line_len.saturating_sub(1));
        let pos = (line_start + clamped_col).min(buf.rope.len_chars());
        buf.cursors = CursorSet::single(Cursor::point(pos));
    }

    pub(crate) fn is_user_buffer(&self, id: BufferId) -> bool {
        self.buffers.get(&id).is_some_and(|b| {
            !matches!(
                b.kind,
                BufferKind::FinderPrompt
                    | BufferKind::FinderResults
                    | BufferKind::FinderPreview
                    | BufferKind::CommandWindow
            )
        })
    }

    /// Closes/replaces any windows showing `target_id` and purges all buffer state,
    /// including `jumplist` and `buffer_history`.
    pub(crate) fn close_and_purge_buffer(&mut self, target_id: BufferId) {
        if self.git_editor_sessions.contains_key(&target_id) {
            self.notify_git_editor_session(target_id, 0);
        }

        // Pick a replacement user buffer before removing `target_id`
        let replacement_id = self
            .previous_buffer
            .filter(|&id| id != target_id && self.is_user_buffer(id))
            .or_else(|| {
                self.buffer_history
                    .iter()
                    .rev()
                    .copied()
                    .find(|&id| id != target_id && self.is_user_buffer(id))
            })
            .or_else(|| {
                let idx = self
                    .buffer_order
                    .iter()
                    .position(|&id| id == target_id)
                    .unwrap_or(0);
                if idx > 0 {
                    self.buffer_order[..idx]
                        .iter()
                        .rev()
                        .copied()
                        .find(|&id| id != target_id && self.is_user_buffer(id))
                } else {
                    None
                }
                .or_else(|| {
                    self.buffer_order
                        .iter()
                        .copied()
                        .find(|&id| id != target_id && self.is_user_buffer(id))
                })
            })
            .unwrap_or_else(|| self.create_buffer(BufferKind::Scratch("[No Name]".into()), ""));

        // Close split windows showing `target_id` while multiple windows exist
        while self.windows.window_count() > 1 {
            let Some(win_id) = self.windows.find_window(|w| w.buffer == target_id) else {
                break;
            };
            if !self.windows.close_window(win_id) {
                break;
            }
        }
        // If any remaining window still displays `target_id`, switch it to `replacement_id`
        for win in self.windows.windows.values_mut() {
            if win.buffer == target_id {
                win.buffer = replacement_id;
            }
        }

        self.active_buffer = self.windows.active_window().buffer;
        self.purge_buffer_metadata(target_id);
        self.check_git_index_changed();
    }

    /// Deletes (closes) the active buffer or the buffer specified by `arg` (`:bd` / `:bdelete`).
    pub fn delete_buffer(&mut self, arg: &str, force: bool) {
        let trimmed = arg.trim();
        let target_id = if trimmed.is_empty() {
            self.active_buffer
        } else if let Ok(num) = trimmed.parse::<usize>() {
            let candidate = BufferId(num);
            if self.buffers.contains_key(&candidate) {
                candidate
            } else {
                self.status_message = format!("E94: No matching buffer for {trimmed}");
                return;
            }
        } else {
            let found = self.buffer_order.iter().copied().find(|&id| {
                self.buffers.get(&id).is_some_and(|b| match &b.kind {
                    BufferKind::File(p) => {
                        let s = p.to_string_lossy();
                        s == trimmed
                            || p.file_name()
                                .and_then(|n| n.to_str())
                                .is_some_and(|n| n == trimmed)
                            || s.ends_with(trimmed)
                    }
                    _ => b.kind.display_name() == trimmed,
                })
            });
            match found {
                Some(id) => id,
                None => {
                    self.status_message = format!("E94: No matching buffer for {trimmed}");
                    return;
                }
            }
        };

        if !force && self.buffers.get(&target_id).is_some_and(|b| b.dirty) {
            self.status_message = format!(
                "E89: No write since last change for buffer {} (add ! to override)",
                target_id.0
            );
            return;
        }

        self.close_and_purge_buffer(target_id);
        self.status_message = format!("Deleted buffer {}", target_id.0);
    }

    pub(crate) fn cycle_buffer(&mut self, delta: isize) {
        let valid: Vec<BufferId> = self
            .buffer_order
            .iter()
            .copied()
            .filter(|id| {
                self.buffers.get(id).is_some_and(|b| {
                    !matches!(
                        b.kind,
                        BufferKind::FinderPrompt
                            | BufferKind::FinderResults
                            | BufferKind::FinderPreview
                    )
                })
            })
            .collect();
        if valid.len() <= 1 {
            return;
        }
        if let Some(pos) = valid.iter().position(|&id| id == self.active_buffer) {
            let next = (pos as isize + delta).rem_euclid(valid.len() as isize) as usize;
            self.switch_buffer(valid[next]);
        }
    }
}

/// Resolves the executable path to re-exec on `:restart`.
///
/// On Linux, if the running binary was replaced on disk (e.g. via `cargo install --path .`),
/// `/proc/self/exe` appends `" (deleted)"`. Stripping that suffix lets `:restart` launch
/// the newly installed binary seamlessly.
pub fn resolve_restart_exe(exe: PathBuf) -> PathBuf {
    let raw = exe.to_string_lossy();
    if let Some(stripped) = raw.strip_suffix(" (deleted)") {
        PathBuf::from(stripped)
    } else {
        exe
    }
}
