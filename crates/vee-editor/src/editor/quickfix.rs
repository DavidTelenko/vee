use super::*;

impl Editor {
    /// Opens the interactive `:Undotree` buffer in a vertical split on the left.
    pub fn open_undotree(&mut self) -> BufferId {
        // If an undotree window is already open, focus it.
        if let Some(existing_win) = self.windows.find_window(|w| {
            self.buffers
                .get(&w.buffer)
                .is_some_and(|b| matches!(b.kind, BufferKind::UndoTree { .. }))
        }) {
            let id = self.windows.windows[&existing_win].buffer;
            self.windows.active = existing_win;
            self.sync_active_buffer_from_window();
            return id;
        }
        let target_id = self.active_buffer;
        let current_undo = self.buffers[&target_id].undo_tree.current_id();
        let (text, mapping) = self.buffers[&target_id].undo_tree.render_tree();
        let id = self.create_buffer(BufferKind::UndoTree { target: target_id }, &text);
        if let Some(b) = self.buffers.get_mut(&id) {
            b.readonly = true;
            if let Some(line_idx) = mapping.iter().position(|n| *n == Some(current_undo)) {
                let clamped = line_idx.min(b.rope.len_lines().saturating_sub(1));
                let ch = b.rope.line_to_char(clamped);
                b.cursors = CursorSet::single(Cursor::point(ch));
            }
        }
        self.undotree_maps.insert(id, (target_id, mapping));
        self.windows
            .split_root(SplitDirection::Vertical, SplitPlacement::Before, id, 0.28);
        self.record_buffer_switch(id);
        id
    }

    /// Toggles the `:Undotree` left vertical split (`<leader>u`).
    pub fn toggle_undotree(&mut self) {
        if let Some(existing_win) = self.windows.find_window(|w| {
            self.buffers
                .get(&w.buffer)
                .is_some_and(|b| matches!(b.kind, BufferKind::UndoTree { .. }))
        }) {
            if self.windows.close_window(existing_win) {
                self.sync_active_buffer_from_window();
                return;
            }
        }
        self.open_undotree();
    }

    /// Synchronizes the `BufferKind::Quickfix` buffer's rope, readonly flag, and cursor with `self.quickfix`.
    pub fn sync_quickfix_buffer(&mut self) -> BufferId {
        let text = self.quickfix.render_buffer_text();
        let editable = self.quickfix.is_editable();
        let target_line = self
            .quickfix
            .current
            .unwrap_or(0)
            .min(self.quickfix.len().saturating_sub(1));

        if let Some(existing_id) = self.quickfix_buffer
            && self.buffers.contains_key(&existing_id)
        {
            if let Some(b) = self.buffers.get_mut(&existing_id) {
                b.set_virtual_content(&text);
                b.readonly = !editable;
                b.dirty = false;
                if b.rope.len_lines() > 0 {
                    let line = target_line.min(b.rope.len_lines().saturating_sub(1));
                    let ch = b.rope.line_to_char(line) + Self::oil_line_prefix_len(&b.rope, line);
                    b.cursors = CursorSet::single(Cursor::point(ch.min(b.rope.len_chars())));
                }
            }
            self.highlight_cache.remove(&existing_id);
            existing_id
        } else {
            let id = self.create_buffer(BufferKind::Quickfix, &text);
            if let Some(b) = self.buffers.get_mut(&id) {
                b.readonly = !editable;
                b.dirty = false;
                if b.rope.len_lines() > 0 {
                    let line = target_line.min(b.rope.len_lines().saturating_sub(1));
                    let ch = b.rope.line_to_char(line) + Self::oil_line_prefix_len(&b.rope, line);
                    b.cursors = CursorSet::single(Cursor::point(ch.min(b.rope.len_chars())));
                }
            }
            self.quickfix_buffer = Some(id);
            id
        }
    }

    /// Replaces the quickfix list entries and syncs the quickfix buffer.
    pub fn set_quickfix_entries(&mut self, entries: Vec<QuickfixEntry>) {
        let trim_mode = TrimWhitespaceMode::parse(&self.config.quickfix.trim_leading_whitespace);
        self.quickfix
            .set_entries(entries, &self.workspace_root, trim_mode);
        self.sync_quickfix_buffer();
    }

    /// Opens the quickfix list in a bottom horizontal split (or focuses it if already open).
    pub fn open_quickfix(&mut self) -> BufferId {
        let id = self.sync_quickfix_buffer();
        if let Some(existing_win) = self.windows.find_window(|w| {
            self.buffers
                .get(&w.buffer)
                .is_some_and(|b| matches!(b.kind, BufferKind::Quickfix))
        }) {
            self.windows.active = existing_win;
            self.sync_active_buffer_from_window();
            self.clamp_oil_cursors();
            return id;
        }
        let top_ratio = (1.0 - self.config.quickfix.height_ratio.clamp(0.1, 0.8)).clamp(0.2, 0.9);
        self.windows.split_root(
            SplitDirection::Horizontal,
            SplitPlacement::After,
            id,
            top_ratio,
        );
        self.record_buffer_switch(id);
        self.clamp_oil_cursors();
        id
    }

    /// Closes the quickfix split window if open.
    pub fn close_quickfix(&mut self) {
        if let Some(existing_win) = self.windows.find_window(|w| {
            self.buffers
                .get(&w.buffer)
                .is_some_and(|b| matches!(b.kind, BufferKind::Quickfix))
        }) && self.windows.close_window(existing_win)
        {
            self.sync_active_buffer_from_window();
            return;
        }
        if matches!(self.active().kind, BufferKind::Quickfix)
            && let Some(&other) = self
                .buffers
                .keys()
                .find(|&&bid| !matches!(self.buffers[&bid].kind, BufferKind::Quickfix))
        {
            self.switch_buffer(other);
        }
    }

    /// Toggles the quickfix bottom split (`<leader>q`).
    pub fn toggle_quickfix(&mut self) {
        if self
            .windows
            .find_window(|w| {
                self.buffers
                    .get(&w.buffer)
                    .is_some_and(|b| matches!(b.kind, BufferKind::Quickfix))
            })
            .is_some()
        {
            self.close_quickfix();
        } else {
            self.open_quickfix();
        }
    }

    /// Clears all quickfix entries (`:qclear`).
    pub fn clear_quickfix(&mut self) {
        self.quickfix.clear();
        if self.quickfix_buffer.is_some() {
            self.sync_quickfix_buffer();
        }
        self.status_message = "Quickfix: cleared".into();
    }

    /// Steps to the next (`forward = true`, `:qnext` / `]q`) or previous (`:qprev` / `[q`) entry.
    pub async fn quickfix_step(&mut self, forward: bool) {
        let next = if forward {
            self.quickfix.next_entry().map(|(i, _)| i)
        } else {
            self.quickfix.prev_entry().map(|(i, _)| i)
        };
        let Some(idx) = next else {
            self.status_message = "Quickfix list is empty".into();
            return;
        };
        self.quickfix_jump_to_index(idx).await;
    }

    /// Jumps to the quickfix entry under the cursor in the quickfix buffer (`<CR>`).
    pub async fn quickfix_jump_at_cursor(&mut self) {
        if !matches!(self.active().kind, BufferKind::Quickfix) {
            return;
        }
        let (line_idx, _) = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head);
        let idx = if line_idx < self.active().rope.len_lines() {
            let line_str = self.active().rope.line(line_idx).to_string();
            parse_concealed_id(line_str.trim_end_matches(['\r', '\n']))
                .and_then(|(id, _)| self.quickfix.index_of_id(id))
                .or(Some(line_idx))
        } else {
            None
        };
        if let Some(i) = idx
            && i < self.quickfix.len()
        {
            self.quickfix_jump_to_index(i).await;
        }
    }

    pub(super) async fn quickfix_jump_to_index(&mut self, idx: usize) {
        let Some(entry) = self.quickfix.entries.get(idx).cloned() else {
            return;
        };
        self.quickfix.current = Some(idx);

        // Keep quickfix buffer cursor in sync with the active entry.
        if let Some(qf_bid) = self.quickfix_buffer
            && let Some(qf_buf) = self.buffers.get_mut(&qf_bid)
            && idx < qf_buf.rope.len_lines()
        {
            let ch = qf_buf.rope.line_to_char(idx) + Self::oil_line_prefix_len(&qf_buf.rope, idx);
            qf_buf.cursors = CursorSet::single(Cursor::point(ch.min(qf_buf.rope.len_chars())));
        }

        // If currently focused in the quickfix window, focus a non-quickfix window first
        // so the quickfix split stays open at the bottom while the target opens above it.
        if matches!(self.active().kind, BufferKind::Quickfix)
            && let Some(target_win) = self.windows.find_window(|w| {
                self.buffers
                    .get(&w.buffer)
                    .is_some_and(|b| !matches!(b.kind, BufferKind::Quickfix))
            })
        {
            self.windows.active = target_win;
            self.sync_active_buffer_from_window();
        }

        self.record_current_jump();
        if let Some(bid) = entry.buffer_id
            && self.buffers.contains_key(&bid)
        {
            self.switch_buffer(bid);
        } else if let Some(path) = &entry.path {
            if let Err(e) = self.open_path(path).await {
                self.set_status_error(format!("Quickfix: failed to open {}: {e}", path.display()));
                return;
            }
        } else {
            self.status_message = "Quickfix: entry has no file or buffer target".into();
            return;
        }

        let buf = self.active_mut();
        let max_line = buf.line_count().saturating_sub(1);
        let target_line = entry.line.min(max_line);
        let pos = motion::line_start_char(&buf.rope, target_line) + entry.col.unwrap_or(0);
        let clamped = pos.min(buf.rope.len_chars());
        buf.cursors = CursorSet::single(Cursor::point(clamped));
        self.status_message = format!(
            "Quickfix [{}/{}]: {}:{}",
            idx + 1,
            self.quickfix.len(),
            entry.display_path,
            entry.line + 1
        );
    }

    /// Exports the quickfix list in `<filepath>:<line>[:<col>]` format (`:qexport` / `<leader>Qs`).
    pub fn export_quickfix(&mut self, path_arg: Option<&str>) {
        let content = match self.quickfix.export_string(&self.workspace_root) {
            Ok(s) => s,
            Err(e) => {
                self.status_message = e.to_string();
                return;
            }
        };
        let raw = path_arg
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(self.config.quickfix.export_path.as_str());
        let target = {
            let p = PathBuf::from(raw);
            if p.is_absolute() {
                p
            } else {
                self.workspace_root.join(p)
            }
        };
        if let Some(parent) = target.parent()
            && !parent.as_os_str().is_empty()
        {
            let _ = std::fs::create_dir_all(parent);
        }
        match std::fs::write(&target, content) {
            Ok(()) => {
                let disp = shorten_display_path(&target, &self.workspace_root);
                self.status_message = format!(
                    "Quickfix: exported {} entries to {disp}",
                    self.quickfix.len()
                );
            }
            Err(e) => {
                self.set_status_error(format!("Quickfix export failed: {e}"));
            }
        }
    }

    /// Imports a quickfix list from `<filepath>:<line>[:<col>]` format (`:qimport` / `<leader>Ql`).
    pub fn import_quickfix(&mut self, path_arg: Option<&str>) {
        let raw = path_arg
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(self.config.quickfix.export_path.as_str());
        let target = {
            let p = PathBuf::from(raw);
            if p.is_absolute() {
                p
            } else {
                self.workspace_root.join(p)
            }
        };
        let content = match std::fs::read_to_string(&target) {
            Ok(s) => s,
            Err(e) => {
                self.set_status_error(format!("Quickfix import failed: {e}"));
                return;
            }
        };
        let items = match QuickfixList::parse_import_str(&content, &self.workspace_root) {
            Ok(v) => v,
            Err(e) => {
                self.status_message = e.to_string();
                return;
            }
        };

        let mut file_cache: HashMap<PathBuf, Vec<String>> = HashMap::new();
        let mut entries = Vec::with_capacity(items.len());
        for item in items {
            // Prefer open buffer text if the file is already loaded.
            let open_match = self.buffers.iter().find_map(|(&bid, b)| {
                let p = b.kind.file_path()?;
                if p == item.path {
                    let line_text = if item.line < b.rope.len_lines() {
                        b.rope
                            .line(item.line)
                            .to_string()
                            .trim_end_matches(['\r', '\n'])
                            .to_string()
                    } else {
                        String::new()
                    };
                    Some((bid, b.readonly, line_text))
                } else {
                    None
                }
            });

            let (buffer_id, immutable, text) = if let Some((bid, ro, txt)) = open_match {
                (Some(bid), ro, txt)
            } else {
                let lines = file_cache.entry(item.path.clone()).or_insert_with(|| {
                    std::fs::read_to_string(&item.path)
                        .map(|s| s.lines().map(ToString::to_string).collect())
                        .unwrap_or_default()
                });
                let txt = lines.get(item.line).cloned().unwrap_or_default();
                (None, false, txt)
            };

            let display_path = shorten_display_path(&item.path, &self.workspace_root);
            entries.push(QuickfixEntry {
                id: 0,
                path: Some(item.path),
                buffer_id,
                line: item.line,
                col: item.col,
                text,
                trimmed_prefix: String::new(),
                display_path,
                severity: None,
                valid: true,
                immutable,
            });
        }

        let count = entries.len();
        self.set_quickfix_entries(entries);
        self.open_quickfix();
        let disp = shorten_display_path(&target, &self.workspace_root);
        self.status_message = format!("Quickfix: imported {count} entries from {disp}");
    }

    /// Applies edits made in the magic quickfix buffer back to the backing files/buffers (`:w`).
    pub fn save_quickfix_buffer(&mut self) {
        if !self.quickfix.is_editable() {
            self.status_message = "Quickfix: buffer is immutable".into();
            return;
        }
        let buf_text = self.active().text();
        let plan = match self.quickfix.plan_edits(&buf_text) {
            Ok(p) => p,
            Err(e) => {
                self.status_message = e.to_string();
                return;
            }
        };

        let autosave = self.config.quickfix.autosave.trim().to_ascii_lowercase();
        let mut by_target: HashMap<QuickfixTarget, Vec<(usize, String, String)>> = HashMap::new();
        for edit in plan.edits {
            by_target.entry(edit.target).or_default().push((
                edit.line,
                edit.expected_old,
                edit.new_text,
            ));
        }

        let mut applied_edits = 0usize;
        let mut touched_targets = 0usize;
        let mut errors: Vec<String> = Vec::new();

        for (target, mut line_edits) in by_target {
            line_edits.sort_by_key(|(l, _, _)| *l);
            match target {
                QuickfixTarget::Buffer(bid) => {
                    if let Some(buf) = self.buffers.get_mut(&bid) {
                        if buf.readonly || buf.kind.is_special() {
                            errors.push(format!("{} is immutable", buf.kind.display_name()));
                            continue;
                        }
                        let mut changes = Vec::new();
                        for (line_idx, _old, new_text) in &line_edits {
                            if *line_idx >= buf.rope.len_lines() {
                                continue;
                            }
                            let start = buf.rope.line_to_char(*line_idx);
                            let slice = buf.rope.line(*line_idx);
                            let raw_len = slice.len_chars();
                            let nl_len = if raw_len >= 2
                                && slice.char(raw_len - 2) == '\r'
                                && slice.char(raw_len - 1) == '\n'
                            {
                                2
                            } else if raw_len >= 1 && matches!(slice.char(raw_len - 1), '\n' | '\r')
                            {
                                1
                            } else {
                                0
                            };
                            let end = start + raw_len - nl_len;
                            changes.push(Change::new(start, end, new_text.clone()));
                        }
                        if !changes.is_empty() {
                            let tx = Transaction::from_changes(changes);
                            buf.apply_transaction(tx, "quickfix edit", Assoc::After);
                            applied_edits += line_edits.len();
                            touched_targets += 1;
                            self.resync_buffer_after_undo(bid);
                        }
                    }
                }
                QuickfixTarget::File(path) => {
                    let open_bid = self.buffers.iter().find_map(|(&bid, b)| {
                        (b.kind.file_path() == Some(path.as_path())).then_some(bid)
                    });
                    if let Some(bid) = open_bid {
                        let was_dirty = self.buffers[&bid].dirty;
                        let is_ro = self.buffers[&bid].readonly;
                        if is_ro {
                            errors.push(format!("{} is read-only", path.display()));
                            continue;
                        }
                        let mut changes = Vec::new();
                        if let Some(buf) = self.buffers.get(&bid) {
                            for (line_idx, _old, new_text) in &line_edits {
                                if *line_idx >= buf.rope.len_lines() {
                                    continue;
                                }
                                let start = buf.rope.line_to_char(*line_idx);
                                let slice = buf.rope.line(*line_idx);
                                let raw_len = slice.len_chars();
                                let nl_len = if raw_len >= 2
                                    && slice.char(raw_len - 2) == '\r'
                                    && slice.char(raw_len - 1) == '\n'
                                {
                                    2
                                } else if raw_len >= 1
                                    && matches!(slice.char(raw_len - 1), '\n' | '\r')
                                {
                                    1
                                } else {
                                    0
                                };
                                let end = start + raw_len - nl_len;
                                changes.push(Change::new(start, end, new_text.clone()));
                            }
                        }
                        if !changes.is_empty() {
                            let tx = Transaction::from_changes(changes);
                            if let Some(buf) = self.buffers.get_mut(&bid) {
                                buf.apply_transaction(tx, "quickfix edit", Assoc::After);
                            }
                            self.resync_buffer_after_undo(bid);
                            applied_edits += line_edits.len();
                            touched_targets += 1;
                            let should_save = autosave == "always"
                                || autosave == "true"
                                || (autosave == "unmodified" && !was_dirty);
                            if should_save && let Some(buf) = self.buffers.get_mut(&bid) {
                                let content = buf.text();
                                if std::fs::write(&path, &content).is_ok() {
                                    buf.dirty = false;
                                    if let Ok(meta) = std::fs::metadata(&path)
                                        && let Ok(m) = meta.modified()
                                    {
                                        self.buffer_mtimes.insert(bid, m);
                                    }
                                }
                            }
                        }
                    } else {
                        let raw = match std::fs::read_to_string(&path) {
                            Ok(s) => s,
                            Err(e) => {
                                errors.push(format!("{}: {e}", path.display()));
                                continue;
                            }
                        };
                        let crlf = raw.contains("\r\n");
                        let trailing_nl = raw.ends_with('\n');
                        let mut lines: Vec<String> = raw
                            .split('\n')
                            .map(|l| l.trim_end_matches('\r').to_string())
                            .collect();
                        if trailing_nl && lines.last().is_some_and(|l| l.is_empty()) {
                            lines.pop();
                        }
                        let mut file_applied = 0usize;
                        for (line_idx, expected_old, new_text) in &line_edits {
                            if let Some(slot) = lines.get_mut(*line_idx) {
                                if *slot != *expected_old
                                    && slot.trim_start() != expected_old.trim_start()
                                {
                                    errors.push(format!(
                                        "{}:{}: source changed on disk",
                                        path.display(),
                                        line_idx + 1
                                    ));
                                    continue;
                                }
                                *slot = new_text.clone();
                                file_applied += 1;
                            }
                        }
                        if file_applied > 0 {
                            let sep = if crlf { "\r\n" } else { "\n" };
                            let mut out = lines.join(sep);
                            if trailing_nl {
                                out.push_str(sep);
                            }
                            match std::fs::write(&path, out) {
                                Ok(()) => {
                                    applied_edits += file_applied;
                                    touched_targets += 1;
                                }
                                Err(e) => errors.push(format!("{}: {e}", path.display())),
                            }
                        }
                    }
                }
            }
        }

        // Update quickfix list with kept/updated entries and refresh buffer.
        let trim_mode = TrimWhitespaceMode::parse(&self.config.quickfix.trim_leading_whitespace);
        let prev_cur = self.quickfix.current;
        self.quickfix
            .set_entries(plan.kept_entries, &self.workspace_root, trim_mode);
        if let Some(c) = prev_cur
            && !self.quickfix.is_empty()
        {
            self.quickfix.current = Some(c.min(self.quickfix.len() - 1));
        }
        self.sync_quickfix_buffer();

        if !errors.is_empty() {
            self.status_message = format!(
                "Quickfix: applied {applied_edits} change(s), {} error(s): {}",
                errors.len(),
                errors[0]
            );
        } else if applied_edits > 0 {
            self.status_message =
                format!("Quickfix: applied {applied_edits} change(s) in {touched_targets} file(s)");
        } else {
            self.status_message = format!("Quickfix: updated ({} entries)", self.quickfix.len());
        }
    }

    /// Computes Tree-sitter syntax highlights for visible lines of the quickfix buffer.
    pub(super) fn refresh_quickfix_highlights(
        &mut self,
        buf_id: BufferId,
        start_line: usize,
        end_line: usize,
    ) {
        let Some(buf) = self.buffers.get(&buf_id) else {
            return;
        };
        let total = buf.rope.len_lines();
        let clamped_end = end_line.min(total);
        if start_line >= clamped_end {
            if let Some(b) = self.buffers.get_mut(&buf_id) {
                b.highlights.clear();
            }
            return;
        }

        let by_id: HashMap<usize, &QuickfixEntry> =
            self.quickfix.entries.iter().map(|e| (e.id, e)).collect();

        // Collect `(lang, buf_code_start_byte, code_text)` per visible line.
        let mut by_lang: HashMap<&'static str, Vec<(usize, String)>> = HashMap::new();
        for line_idx in start_line..clamped_end {
            let line_start_byte = buf.rope.line_to_byte(line_idx);
            let line_str = buf.rope.line(line_idx).to_string();
            let trimmed = line_str.trim_end_matches(['\r', '\n']);
            let Some((id, prefix_bytes)) = parse_concealed_id(trimmed) else {
                continue;
            };
            let Some(entry) = by_id.get(&id) else {
                continue;
            };
            let lang = entry
                .path
                .as_deref()
                .and_then(vee_core::buffer::detect_language_from_path)
                .or_else(|| {
                    entry.buffer_id.and_then(|bid| {
                        self.buffers
                            .get(&bid)
                            .and_then(|b| b.kind.file_path())
                            .and_then(vee_core::buffer::detect_language_from_path)
                    })
                });
            let Some(lang) = lang else {
                continue;
            };
            let code = &trimmed[prefix_bytes..];
            if code.is_empty() {
                continue;
            }
            by_lang
                .entry(lang)
                .or_default()
                .push((line_start_byte + prefix_bytes, code.to_string()));
        }

        let mut spans: Vec<HighlightSpan> = Vec::new();
        for (lang, items) in by_lang {
            let mut combined = String::new();
            let mut ranges: Vec<(usize, usize, usize)> = Vec::with_capacity(items.len());
            for (buf_offset, code) in &items {
                if !combined.is_empty() {
                    combined.push('\n');
                }
                let s = combined.len();
                combined.push_str(code);
                let e = combined.len();
                ranges.push((*buf_offset, s, e));
            }
            if combined.is_empty() {
                continue;
            }
            let rope = ropey::Rope::from_str(&combined);
            let state = match self.quickfix_syntax_states.entry(lang.to_string()) {
                std::collections::hash_map::Entry::Occupied(e) => Some(e.into_mut()),
                std::collections::hash_map::Entry::Vacant(e) => {
                    SyntaxState::new(lang, &self.syntax_registry)
                        .ok()
                        .map(|st| e.insert(st))
                }
            };
            let Some(st) = state else {
                continue;
            };
            st.parse_full(&rope);
            let batch_spans =
                st.highlights_in_range(&rope, &self.syntax_registry, 0..combined.len());
            let mut r_idx = 0usize;
            for sp in batch_spans {
                while r_idx < ranges.len() && ranges[r_idx].2 <= sp.start_byte {
                    r_idx += 1;
                }
                if r_idx >= ranges.len() {
                    break;
                }
                let (buf_offset, s, e) = ranges[r_idx];
                if sp.end_byte <= s {
                    continue;
                }
                let rel_start = sp.start_byte.saturating_sub(s);
                let rel_end = sp.end_byte.min(e).saturating_sub(s);
                if rel_start < rel_end {
                    spans.push(HighlightSpan {
                        start_byte: buf_offset + rel_start,
                        end_byte: buf_offset + rel_end,
                        capture: sp.capture,
                    });
                }
            }
        }
        spans.sort_by_key(|s| (s.start_byte, s.end_byte));
        if let Some(b) = self.buffers.get_mut(&buf_id) {
            b.highlights = spans;
        }
    }

    pub(super) fn undotree_jump_at_cursor(&mut self) {
        let id = self.active_buffer;
        let line = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head)
            .0;
        if let Some((target_id, mapping)) = self.undotree_maps.get(&id).cloned()
            && let Some(Some(node_id)) = mapping.get(line).copied()
        {
            if let Some(target_buf) = self.buffers.get_mut(&target_id) {
                if let Some(cursors) = target_buf.undo_tree.jump_to(&mut target_buf.rope, node_id) {
                    target_buf.cursors = cursors;
                    target_buf.version += 1;
                    target_buf.dirty = !target_buf.undo_tree.is_at_saved();
                }
                let (txt, new_map) = target_buf.undo_tree.render_tree();
                self.undotree_maps.insert(id, (target_id, new_map));
                if let Some(ut_buf) = self.buffers.get_mut(&id) {
                    ut_buf.set_virtual_content(&txt);
                }
                self.status_message = format!("Undotree: jumped buffer to node #{}", node_id.0);
            }
            self.resync_buffer_after_undo(target_id);
        }
    }

    pub(super) fn undotree_close_active(&mut self) {
        let id = self.active_buffer;
        if !self.window_close()
            && let Some(target_id) = self.undotree_maps.get(&id).map(|(t, _)| *t)
        {
            self.switch_buffer(target_id);
        }
    }
}
