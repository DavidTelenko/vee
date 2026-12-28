use crate::editor::*;

impl Editor {
    /// Returns all configured LSP servers that apply to buffer `id` (including multi-server, `"*"`, and `vee-spell`).
    pub(crate) fn resolved_servers_for_buffer(
        &self,
        id: BufferId,
    ) -> Vec<crate::config::ResolvedLspServer> {
        let Some(buf) = self.buffers.get(&id) else {
            return Vec::new();
        };
        let Some(file_path) = buf.kind.file_path() else {
            return Vec::new();
        };
        let mut servers = self
            .config
            .lsp
            .resolve_servers_for_buffer(buf.language.as_deref(), &self.languages);
        let spell_exe =
            resolve_restart_exe(std::env::current_exe().unwrap_or_else(|_| PathBuf::from("vee")));
        if self.config.spell.should_attach_to_buffer(
            file_path,
            buf.language.as_deref(),
            &self.workspace_root,
        ) && let Some(mut spell_srv) = self.config.spell.resolved_lsp_server(spell_exe)
            && !servers.iter().any(|s| s.id == spell_srv.id)
        {
            spell_srv.args.push("--log-level".to_string());
            spell_srv
                .args
                .push(self.config.log.parse_level().0.as_str().to_string());
            servers.push(spell_srv);
        }
        servers
    }

    /// Returns all active LSP clients attached to buffer `id`, in deterministic order.
    pub(crate) fn clients_for_buffer(&self, id: BufferId) -> Vec<(String, Arc<LspClient>)> {
        let Some(buf) = self.buffers.get(&id) else {
            return Vec::new();
        };
        if buf.kind.file_path().is_none() {
            return Vec::new();
        }
        let mut out: Vec<(String, Arc<LspClient>)> = Vec::new();
        let mut seen = std::collections::HashSet::new();

        for resolved in self.resolved_servers_for_buffer(id) {
            if let Some(client) = self.lsp_clients.get(&resolved.id)
                && seen.insert(resolved.id.clone())
            {
                out.push((resolved.id, client.clone()));
            }
        }

        // Also match clients inserted directly by language key or carrying `client.language == lang`
        // (supports direct test/benchmark injection and servers spawned before config reload).
        if let Some(lang) = buf.language.as_deref() {
            if let Some(client) = self.lsp_clients.get(lang)
                && seen.insert(lang.to_string())
            {
                out.push((lang.to_string(), client.clone()));
            }
            let mut extra_keys: Vec<&String> = self
                .lsp_clients
                .iter()
                .filter(|(k, c)| {
                    !seen.contains(k.as_str()) && (c.language == lang || c.language == "*")
                })
                .map(|(k, _)| k)
                .collect();
            extra_keys.sort();
            for key in extra_keys {
                if let Some(client) = self.lsp_clients.get(key)
                    && seen.insert(key.clone())
                {
                    out.push((key.clone(), client.clone()));
                }
            }
        }

        out
    }

    /// Rebuilds `buf.diagnostics` by merging per-server diagnostics from all active LSP servers.
    pub(crate) fn rebuild_buffer_diagnostics(&mut self, id: BufferId) {
        let mut merged: Vec<vee_core::Diagnostic> = self
            .lsp_diagnostics
            .iter()
            .filter(|((bid, _), _)| *bid == id)
            .flat_map(|(_, diags)| diags.iter().cloned())
            .collect();
        merged.sort_by(|a, b| {
            let sev = |s: DiagnosticSeverity| match s {
                DiagnosticSeverity::Error => 0u8,
                DiagnosticSeverity::Warning => 1,
                DiagnosticSeverity::Info => 2,
                DiagnosticSeverity::Hint => 3,
            };
            (a.line, a.col, sev(a.severity), &a.message).cmp(&(
                b.line,
                b.col,
                sev(b.severity),
                &b.message,
            ))
        });
        if let Some(buf) = self.buffers.get_mut(&id) {
            buf.diagnostics = merged;
        }
    }

    /// Spawns a non-blocking `textDocument/diagnostic` pull request for servers advertising
    /// LSP 3.17 `diagnosticProvider` (such as `tsc --lsp --stdio`).
    pub(crate) fn spawn_pull_diagnostics(
        &self,
        client: Arc<LspClient>,
        path: PathBuf,
        version: i64,
    ) {
        if !client.supports_pull_diagnostics() {
            return;
        }
        let tx = self.lsp_events_tx.clone();
        let server = client.server_id.clone();
        tokio::spawn(async move {
            if let Ok(PullDiagnosticsResult::Full { items, .. }) =
                client.pull_diagnostics(&path, None).await
            {
                let _ = tx.send(LspEvent::Diagnostics {
                    server,
                    path,
                    version: Some(version),
                    diagnostics: items,
                });
            }
        });
    }

    /// Broadcasts `didSave` and `didChangeWatchedFiles` to all LSP clients attached to `id`,
    /// and pulls diagnostics for servers using LSP 3.17 pull diagnostics.
    pub(crate) fn notify_lsp_did_save(&self, id: BufferId, path: &Path, text: &str) {
        let ver = self.buffers.get(&id).map_or(0, |b| b.version as i64);
        for (server_id, client) in self.clients_for_buffer(id) {
            if let Err(e) = client.did_save(path, Some(text)) {
                tracing::warn!(target: "vee_editor::lsp", server = %server_id, path = %path.display(), error = %e, "LSP didSave failed");
            }
            if let Err(e) = client.did_change_watched_files(path, 2) {
                tracing::warn!(target: "vee_editor::lsp", server = %server_id, path = %path.display(), error = %e, "LSP didChangeWatchedFiles failed");
            }
            self.spawn_pull_diagnostics(client, path.to_path_buf(), ver);
        }
    }

    /// Spawns a single resolved LSP server (or attaches `didOpen` if already running) for buffer `id`.
    pub(crate) fn spawn_lsp_server_for_buffer(
        &mut self,
        id: BufferId,
        resolved: crate::config::ResolvedLspServer,
    ) {
        let Some(buf) = self.buffers.get(&id) else {
            return;
        };
        let Some(path) = buf.kind.file_path().map(PathBuf::from) else {
            return;
        };
        let lang_opt = buf.language.clone();
        let lsp_lang_id = lsp_language_id(lang_opt.as_deref(), &path);
        let version = buf.version as i32;
        let version_i64 = buf.version as i64;
        let text = buf.text();

        self.lsp_server_display_names
            .insert(resolved.id.clone(), resolved.display_name.clone());

        if let Some(client) = self.lsp_clients.get(&resolved.id).cloned() {
            if self
                .lsp_opened_docs
                .insert((resolved.id.clone(), path.clone()))
            {
                let _ = client.did_open(&path, &lsp_lang_id, version, &text);
                self.spawn_pull_diagnostics(client, path, version_i64);
            }
            return;
        }

        if self.lsp_spawning.contains(&resolved.id) {
            return;
        }

        self.lsp_spawning.insert(resolved.id.clone());
        let server_id = resolved.id;
        let lang_for_spawn = lsp_lang_id;
        let cmd = resolved.command.to_string_lossy().into_owned();
        let args = resolved.args;
        let root = self.workspace_root.clone();
        let tx = self.lsp_events_tx.clone();
        tokio::spawn(async move {
            match LspClient::spawn_named(
                server_id.clone(),
                lang_for_spawn.clone(),
                &cmd,
                &args,
                &root,
                tx.clone(),
            )
            .await
            {
                Ok(client) => {
                    let client = Arc::new(client);
                    let _ = tx.send(LspEvent::ClientReady {
                        server: server_id,
                        language: lang_for_spawn,
                        client,
                    });
                }
                Err(err) => {
                    let _ = tx.send(LspEvent::SpawnFailed {
                        server: server_id,
                        language: lang_for_spawn,
                        error: err.to_string(),
                    });
                }
            }
        });
    }

    /// Spawns all matching language servers in non-blocking background tasks so file open never stalls.
    pub fn ensure_lsp_for_buffer(&mut self, id: BufferId) {
        if !self.config.enable_lsp || !self.config.lsp.enabled {
            return;
        }
        let servers = self.resolved_servers_for_buffer(id);
        for resolved in servers {
            if self.lsp_manually_stopped.contains(&resolved.id) {
                continue;
            }
            self.spawn_lsp_server_for_buffer(id, resolved);
        }
    }

    /// Looks up a cached LSP hover response for `(buffer_id, buffer_version, line, col)`.
    /// Matches either an exact `(line, col)` or any position inside the LSP-reported `HoverRange`.
    #[inline]
    pub fn hover_cache_lookup(
        &self,
        buffer_id: BufferId,
        buffer_version: u64,
        line: usize,
        col: usize,
    ) -> Option<(&Arc<str>, &Arc<Vec<HighlightSpan>>)> {
        self.hover_cache.iter().rev().find_map(|entry| {
            if entry.buffer_id == buffer_id
                && entry.buffer_version == buffer_version
                && (entry.range.is_some_and(|r| r.contains(line, col))
                    || (entry.line == line && entry.col == col))
            {
                Some((&entry.text, &entry.highlights))
            } else {
                None
            }
        })
    }

    pub(crate) fn hover_cache_insert(&mut self, entry: HoverCacheEntry) {
        if self.hover_cache.len() >= HOVER_CACHE_CAPACITY {
            self.hover_cache.remove(0);
        }
        self.hover_cache.push(entry);
    }

    /// Drains any pending async LSP and background Tree-sitter / Git events.
    pub fn poll_lsp_events(&mut self) {
        self.check_external_modifications(false);
        self.poll_autosave();
        self.poll_treesitter_events();
        self.poll_spell_events();
        self.poll_fff_scan_progress();
        self.poll_finder_search();
        self.prune_expired_notifications();
        while let Ok(req) = self.git_shim_rx.try_recv() {
            self.handle_git_shim_request(req);
        }
        while let Ok(ev) = self.git_job_rx.try_recv() {
            self.handle_git_job_event(ev);
        }
        while let Ok(ready) = self.format_ready_rx.try_recv() {
            self.handle_format_ready(ready);
        }
        if let Some((bid, ver, line, col, manual, mut rx)) = self.cmp_lsp_pending.take() {
            match rx.try_recv() {
                Ok((lsp_items, spell_items)) => {
                    if self.mode == Mode::Insert
                        && self.active_buffer == bid
                        && self.active().version == ver
                    {
                        let buf = self.active();
                        let ctx = crate::features::cmp::CompletionContext {
                            rope: &buf.rope,
                            buffer_kind: &buf.kind,
                            workspace_root: &self.workspace_root,
                            cursor_line: line,
                            cursor_col: col,
                            has_lsp: !lsp_items.is_empty(),
                            manual,
                            lsp_items: &lsp_items,
                            spell_items: &spell_items,
                        };
                        let items =
                            crate::features::cmp::collect_completions(&self.config.cmp, &ctx);
                        if !items.is_empty() {
                            let prefix = crate::features::cmp::active_completion_prefix(
                                &buf.rope, line, col,
                            );
                            let mut next =
                                crate::features::cmp::CmpState::new(items, prefix, line, col);
                            if let Some(prev) = &self.cmp
                                && prev.anchor_line == line
                                && prev.anchor_col <= col
                            {
                                next.anchor_col = prev.anchor_col;
                            }
                            self.cmp = Some(next);
                        }
                    }
                }
                Err(tokio::sync::oneshot::error::TryRecvError::Empty) => {
                    if self.mode == Mode::Insert
                        && self.active_buffer == bid
                        && self.active().version == ver
                    {
                        self.cmp_lsp_pending = Some((bid, ver, line, col, manual, rx));
                    }
                }
                Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {}
            }
        }
        while let Ok(ready) = self.hover_ready_rx.try_recv() {
            if self.hover_in_flight == Some(ready.seq) {
                self.hover_in_flight = None;
            }
            if let Some((range, text, highlights)) = ready.result {
                let text_for_popup = text.clone();
                let hl_for_popup = highlights.clone();
                self.hover_cache_insert(HoverCacheEntry {
                    buffer_id: ready.buffer_id,
                    buffer_version: ready.buffer_version,
                    line: ready.line,
                    col: ready.col,
                    range,
                    text,
                    highlights,
                });
                let still_valid = ready.seq == self.hover_request_seq
                    && self.active_buffer == ready.buffer_id
                    && self.mode == Mode::Normal
                    && self.buffers.get(&ready.buffer_id).is_some_and(|b| {
                        b.version == ready.buffer_version
                            && b.cursors.primary().head == ready.cursor_head
                    });
                if still_valid {
                    self.open_cursor_popup(
                        CursorPopupKind::LspHover,
                        "LSP Hover".into(),
                        text_for_popup.to_string(),
                        (*hl_for_popup).clone(),
                    );
                }
            }
        }
        while let Ok((id, state)) = self.syntax_ready_rx.try_recv() {
            self.syntax_states.insert(id, state);
            self.highlight_cache.remove(&id);
        }
        while let Ok(ev) = self.lsp_events_rx.try_recv() {
            match ev {
                LspEvent::Diagnostics {
                    server,
                    path,
                    version,
                    diagnostics,
                } => {
                    let matching_ids: Vec<BufferId> = self
                        .buffers
                        .values()
                        .filter_map(|b| {
                            let buf_path = b.kind.file_path()?;
                            if !paths_match(buf_path, &path) {
                                return None;
                            }
                            if let Some(diag_ver) = version
                                && diag_ver < b.version as i64
                            {
                                return None;
                            }
                            Some(b.id)
                        })
                        .collect();
                    for bid in matching_ids {
                        self.lsp_diagnostics
                            .insert((bid, server.clone()), diagnostics.clone());
                        self.rebuild_buffer_diagnostics(bid);
                    }
                }
                LspEvent::DiagnosticRefresh { server } => {
                    if let Some(client) = self.lsp_clients.get(&server).cloned() {
                        let targets: Vec<(PathBuf, i64)> = self
                            .buffers
                            .values()
                            .filter_map(|b| {
                                let path = b.kind.file_path()?;
                                if self
                                    .lsp_opened_docs
                                    .contains(&(server.clone(), path.to_path_buf()))
                                {
                                    Some((path.to_path_buf(), b.version as i64))
                                } else {
                                    None
                                }
                            })
                            .collect();
                        for (path, ver) in targets {
                            self.spawn_pull_diagnostics(client.clone(), path, ver);
                        }
                    }
                }
                LspEvent::ApplyEdit { label, edit } => {
                    let lbl = label.as_deref().unwrap_or("lsp applyEdit");
                    self.apply_workspace_edit(edit, lbl);
                }
                LspEvent::ClientReady {
                    server,
                    language,
                    client,
                } => {
                    self.lsp_spawning.remove(&server);
                    self.lsp_spawn_errors.remove(&server);
                    // Send didOpen once for every open file buffer this server attaches to.
                    let open_targets: Vec<(PathBuf, String, i32, i64, String)> = self
                        .buffers
                        .values()
                        .filter_map(|b| {
                            let path = b.kind.file_path()?;
                            let matches_config = self
                                .config
                                .lsp
                                .resolve_servers_for_buffer(b.language.as_deref(), &self.languages)
                                .iter()
                                .any(|s| s.id == server);
                            let matches_lang =
                                b.language.as_deref() == Some(language.as_str()) || language == "*";
                            if !matches_config && !matches_lang {
                                return None;
                            }
                            let lang_id = lsp_language_id(b.language.as_deref(), path);
                            Some((
                                path.to_path_buf(),
                                lang_id,
                                b.version as i32,
                                b.version as i64,
                                b.text(),
                            ))
                        })
                        .collect();
                    for (path, lang_id, ver, ver_i64, text) in open_targets {
                        if self.lsp_opened_docs.insert((server.clone(), path.clone())) {
                            if let Err(e) = client.did_open(&path, &lang_id, ver, &text) {
                                tracing::warn!(target: "vee_editor::lsp", server = %server, path = %path.display(), error = %e, "LSP didOpen failed");
                            }
                            self.spawn_pull_diagnostics(client.clone(), path, ver_i64);
                        }
                    }
                    self.lsp_clients.insert(server, client);
                }
                LspEvent::SpawnFailed {
                    server,
                    language,
                    error,
                } => {
                    tracing::error!(
                        target: "vee_editor::lsp",
                        server = %server,
                        language = %language,
                        error = %error,
                        "LSP server spawn failed"
                    );
                    self.lsp_spawning.remove(&server);
                    self.lsp_spawn_errors.insert(server, error);
                }
                LspEvent::LogMessage(msg) => {
                    self.status_message = msg;
                }
            }
        }
    }

    /// Converts an LSP UTF-16 column offset on `line` into a Rope char offset.
    pub(crate) fn utf16_col_to_char_offset(
        rope: &ropey::Rope,
        line: usize,
        utf16_col: usize,
    ) -> usize {
        let max_line = rope.len_lines().saturating_sub(1);
        let clamped_line = line.min(max_line);
        let line_start = rope.line_to_char(clamped_line);
        let line_slice = rope.line(clamped_line);
        let mut u16_acc = 0usize;
        let mut char_off = 0usize;
        for ch in line_slice.chars() {
            if ch == '\n' || ch == '\r' || u16_acc >= utf16_col {
                break;
            }
            u16_acc += ch.len_utf16();
            char_off += 1;
        }
        (line_start + char_off).min(rope.len_chars())
    }

    /// Converts a char column on `line` to a UTF-16 column offset for LSP requests.
    pub(crate) fn char_col_to_utf16(rope: &ropey::Rope, line: usize, char_col: usize) -> usize {
        if line >= rope.len_lines() {
            return 0;
        }
        rope.line(line)
            .chars()
            .take(char_col)
            .map(char::len_utf16)
            .sum()
    }

    /// Applies an LSP `WorkspaceEdit` (text edits across open & unopened files + resource ops).
    /// Returns `(files_touched, edits_applied)`.
    pub fn apply_workspace_edit(
        &mut self,
        edit: vee_lsp::WorkspaceEdit,
        label: &str,
    ) -> (usize, usize) {
        let mut files_touched = 0usize;
        let mut edits_applied = 0usize;

        for (path, lsp_edits) in edit.file_edits {
            if lsp_edits.is_empty() {
                continue;
            }
            // Find existing open buffer or load the file into a buffer so edits are undoable
            let buf_id = self
                .buffers
                .iter()
                .find_map(|(&id, b)| {
                    b.kind
                        .file_path()
                        .is_some_and(|p| p == path.as_path())
                        .then_some(id)
                })
                .or_else(|| {
                    let text = std::fs::read_to_string(&path).ok()?;
                    let id = self.create_buffer(BufferKind::File(path.clone()), &text);
                    if let Ok(meta) = std::fs::metadata(&path)
                        && let Ok(mtime) = meta.modified()
                    {
                        self.buffer_mtimes.insert(id, mtime);
                    }
                    Some(id)
                });
            let Some(buf_id) = buf_id else {
                continue;
            };
            let changes: Vec<Change> = {
                let rope = &self.buffers[&buf_id].rope;
                lsp_edits
                    .into_iter()
                    .map(|e| {
                        let from = Self::utf16_col_to_char_offset(rope, e.start_line, e.start_col);
                        let to = Self::utf16_col_to_char_offset(rope, e.end_line, e.end_col);
                        Change::new(from.min(to), from.max(to), e.new_text)
                    })
                    .collect()
            };
            if !changes.is_empty() {
                edits_applied += changes.len();
                files_touched += 1;
                self.apply_tx_to_buffer(
                    buf_id,
                    Transaction::from_changes(changes),
                    label,
                    Assoc::Before,
                );
            }
        }

        for op in edit.resource_ops {
            match op {
                vee_lsp::ResourceOp::Create { path, overwrite } => {
                    if overwrite || !path.exists() {
                        if let Some(parent) = path.parent()
                            && let Err(e) = std::fs::create_dir_all(parent)
                        {
                            tracing::error!(target: "vee_editor::lsp", path = %parent.display(), error = %e, "workspaceEdit create_dir_all failed");
                        }
                        if let Err(e) = std::fs::write(&path, "") {
                            tracing::error!(target: "vee_editor::lsp", path = %path.display(), error = %e, "workspaceEdit create file failed");
                        }
                    }
                }
                vee_lsp::ResourceOp::Rename {
                    old_path,
                    new_path,
                    overwrite,
                } => {
                    if old_path.exists() && (overwrite || !new_path.exists()) {
                        if let Some(parent) = new_path.parent()
                            && let Err(e) = std::fs::create_dir_all(parent)
                        {
                            tracing::error!(target: "vee_editor::lsp", path = %parent.display(), error = %e, "workspaceEdit rename create_dir_all failed");
                        }
                        match std::fs::rename(&old_path, &new_path) {
                            Ok(()) => {
                                for buf in self.buffers.values_mut() {
                                    if buf.kind.file_path() == Some(old_path.as_path()) {
                                        buf.kind = BufferKind::File(new_path.clone());
                                    }
                                }
                            }
                            Err(e) => {
                                tracing::error!(
                                    target: "vee_editor::lsp",
                                    from = %old_path.display(),
                                    to = %new_path.display(),
                                    error = %e,
                                    "workspaceEdit rename failed"
                                );
                            }
                        }
                    }
                }
                vee_lsp::ResourceOp::Delete { path, recursive } => {
                    if path.is_dir() && recursive {
                        if let Err(e) = std::fs::remove_dir_all(&path) {
                            tracing::error!(target: "vee_editor::lsp", path = %path.display(), error = %e, "workspaceEdit remove_dir_all failed");
                        }
                    } else if path.is_file()
                        && let Err(e) = std::fs::remove_file(&path)
                    {
                        tracing::error!(target: "vee_editor::lsp", path = %path.display(), error = %e, "workspaceEdit remove_file failed");
                    }
                }
            }
        }

        if files_touched > 0 {
            self.status_message =
                format!("{label}: applied {edits_applied} edit(s) across {files_touched} file(s)");
        }
        (files_touched, edits_applied)
    }

    pub(crate) async fn lsp_rename_start(&mut self) {
        let Some((lang, path, line, u16_col, word)) = ({
            let buf = self.active();
            let head = buf.cursors.primary().head;
            let (line, col) = buf.cursor_line_col(head);
            let u16_col = Self::char_col_to_utf16(&buf.rope, line, col);
            let word = motion::word_range_at(&buf.rope, head, false)
                .map(|(s, e)| buf.rope.slice(s..e).to_string())
                .unwrap_or_default();
            match (buf.language.clone(), buf.kind.file_path()) {
                (Some(l), Some(p)) => Some((l, p.to_path_buf(), line, u16_col, word)),
                _ => None,
            }
        }) else {
            self.status_message = "LSP rename: not a file buffer".into();
            return;
        };
        let clients = self.clients_for_buffer(self.active_buffer);
        if clients.is_empty() {
            self.status_message = format!("LSP rename: no active client for {lang}");
            return;
        }
        let Some((_, client)) = clients.into_iter().find(|(_, c)| c.supports_rename()) else {
            self.status_message = format!("LSP rename: {lang} server does not support rename");
            return;
        };
        let mut initial = word;
        if client.supports_prepare_rename() {
            match client.prepare_rename(&path, line, u16_col).await {
                Ok(Some(prep)) => {
                    if let Some(ph) = prep.placeholder {
                        initial = ph;
                    } else if let Some(r) = prep.range {
                        let rope = &self.active().rope;
                        let s = Self::utf16_col_to_char_offset(rope, r.start_line, r.start_col);
                        let e = Self::utf16_col_to_char_offset(rope, r.end_line, r.end_col);
                        if s < e {
                            initial = rope.slice(s..e).to_string();
                        }
                    }
                }
                Ok(None) => {
                    self.status_message = "LSP rename: symbol cannot be renamed".into();
                    return;
                }
                Err(err) => {
                    self.status_message = format!("LSP prepareRename error: {err}");
                    return;
                }
            }
        }
        self.open_lsp_rename_popup(initial);
    }

    /// Opens an editable floating buffer popup anchored at the cursor for LSP rename input.
    /// Starts in Insert mode at the end of `initial`; `<Esc>` switches to Normal mode inside
    /// the popup for full Vim editing; `<CR>` (or `:w`) confirms; `<Esc>`/`q` in Normal cancels.
    pub(crate) fn open_lsp_rename_popup(&mut self, initial: String) {
        self.dismiss_cursor_popup();
        let parent_buffer = self.active_buffer;
        let parent_cursor = self.active().cursors.primary().head;
        let end_col = initial.chars().count();
        let buf_id = self.create_buffer(BufferKind::Scratch("Rename".into()), &initial);
        if let Some(b) = self.buffers.get_mut(&buf_id) {
            b.readonly = false;
            b.cursors = CursorSet::single(Cursor::point(end_col));
            b.scroll_line = 0;
            b.scroll_sub_row = 0;
            b.scroll_col = 0;
            b.begin_undo_group();
        }
        self.cursor_popup = Some(CursorPopupState {
            kind: CursorPopupKind::LspRename,
            title: "Rename".into(),
            buffer_id: buf_id,
            parent_buffer,
            parent_cursor,
            focused: true,
            border: BorderStyle::Rounded,
        });
        self.active_buffer = buf_id;
        self.mode = Mode::Insert;
        self.pending = Pending::None;
        self.cmp = None;
        self.cmp_lsp_pending = None;
    }

    pub(crate) async fn lsp_rename_confirm(&mut self) {
        let new_name = self
            .active()
            .text()
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        self.dismiss_cursor_popup();
        if !new_name.is_empty() {
            self.lsp_rename_apply(&new_name).await;
        }
    }

    pub(crate) async fn lsp_rename_apply(&mut self, new_name: &str) {
        let Some((_, path, line, u16_col)) = ({
            let buf = self.active();
            let (line, col) = buf.cursor_line_col(buf.cursors.primary().head);
            let u16_col = Self::char_col_to_utf16(&buf.rope, line, col);
            match (buf.language.clone(), buf.kind.file_path()) {
                (Some(l), Some(p)) => Some((l, p.to_path_buf(), line, u16_col)),
                _ => None,
            }
        }) else {
            return;
        };
        let Some((_, client)) = self
            .clients_for_buffer(self.active_buffer)
            .into_iter()
            .find(|(_, c)| c.supports_rename())
        else {
            return;
        };
        match client.rename(&path, line, u16_col, new_name).await {
            Ok(Some(edit)) => {
                self.apply_workspace_edit(edit, "LSP rename");
            }
            Ok(None) => {
                self.status_message = "LSP rename: no edits returned".into();
            }
            Err(err) => {
                self.status_message = format!("LSP rename error: {err}");
            }
        }
    }

    pub(crate) async fn lsp_code_actions(&mut self, only_kinds: Option<&[&str]>, is_visual: bool) {
        let Some((lang, path, sl, sc, el, ec, diags)) = ({
            let buf = self.active();
            let (start_pos, end_pos) = if is_visual {
                let (s, e) = buf.cursors.primary().range();
                (s, (e + 1).min(buf.rope.len_chars()))
            } else {
                let p = buf.cursors.primary().head;
                (p, p)
            };
            let (sl, sc_char) = buf.cursor_line_col(start_pos);
            let (el, ec_char) = buf.cursor_line_col(end_pos);
            let sc = Self::char_col_to_utf16(&buf.rope, sl, sc_char);
            let ec = Self::char_col_to_utf16(&buf.rope, el, ec_char);
            match (buf.language.clone(), buf.kind.file_path()) {
                (Some(l), Some(p)) => {
                    Some((l, p.to_path_buf(), sl, sc, el, ec, buf.diagnostics.clone()))
                }
                _ => None,
            }
        }) else {
            self.status_message = "LSP code action: not a file buffer".into();
            return;
        };
        if is_visual {
            self.mode = Mode::Normal;
            self.active_mut().cursors.collapse_selections();
        }
        let clients = self.clients_for_buffer(self.active_buffer);
        if clients.is_empty() {
            self.status_message = format!("LSP code action: no active client for {lang}");
            return;
        }
        let capable: Vec<(String, Arc<LspClient>)> = clients
            .into_iter()
            .filter(|(_, c)| c.supports_code_action())
            .collect();
        if capable.is_empty() {
            self.status_message = format!("LSP: {lang} server does not support code actions");
            return;
        }
        let mut collected: Vec<(String, vee_lsp::CodeActionItem)> = Vec::new();
        let mut last_err: Option<String> = None;
        for (server_id, client) in capable {
            match client
                .code_actions(&path, sl, sc, el, ec, only_kinds, &diags)
                .await
            {
                Ok(items) => {
                    for item in items {
                        collected.push((server_id.clone(), item));
                    }
                }
                Err(err) => {
                    last_err = Some(err.to_string());
                }
            }
        }
        if collected.is_empty() {
            if let Some(err) = last_err {
                self.status_message = format!("LSP codeAction error: {err}");
            } else {
                let label = only_kinds
                    .and_then(|k| k.first().copied())
                    .unwrap_or("code action");
                self.status_message = format!("LSP: no {label} actions available");
            }
        } else if only_kinds.is_some() && collected.len() == 1 {
            let (server_id, item) = collected.remove(0);
            self.execute_code_action_item(&server_id, item).await;
        } else {
            let title = match only_kinds.and_then(|k| k.first().copied()) {
                Some("refactor.extract") => "LSP Extract".to_string(),
                Some("refactor.inline") => "LSP Inline".to_string(),
                _ => "LSP Code Actions".to_string(),
            };
            self.open_code_action_menu(title, collected);
        }
    }

    pub(crate) fn jump_diagnostic(
        &mut self,
        forward: bool,
        severity_filter: Option<DiagnosticSeverity>,
    ) {
        let (cur_line, cur_col) = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head);
        let mut diags: Vec<_> = self
            .active()
            .diagnostics
            .iter()
            .filter(|d| severity_filter.is_none_or(|s| d.severity == s))
            .cloned()
            .collect();
        diags.sort_by_key(|d| {
            let sev = match d.severity {
                DiagnosticSeverity::Error => 0u8,
                DiagnosticSeverity::Warning => 1,
                DiagnosticSeverity::Info => 2,
                DiagnosticSeverity::Hint => 3,
            };
            (d.line, d.col, sev)
        });
        let target = if forward {
            diags
                .iter()
                .find(|d| (d.line, d.col) > (cur_line, cur_col))
                .or_else(|| diags.first())
        } else {
            let prev_pos = diags
                .iter()
                .rev()
                .find(|d| (d.line, d.col) < (cur_line, cur_col))
                .or_else(|| diags.last())
                .map(|d| (d.line, d.col));
            prev_pos.and_then(|pos| diags.iter().find(|d| (d.line, d.col) == pos))
        };
        if let Some(d) = target.cloned() {
            self.record_current_jump();
            let pos = (motion::line_start_char(&self.active().rope, d.line) + d.col)
                .min(self.active().rope.len_chars());
            self.active_mut().cursors = CursorSet::single(Cursor::point(pos));
            self.status_message = format!(
                "{}: {}",
                match d.severity {
                    DiagnosticSeverity::Error => "ERROR",
                    DiagnosticSeverity::Warning => "WARN",
                    DiagnosticSeverity::Info => "INFO",
                    DiagnosticSeverity::Hint => "HINT",
                },
                d.message
            );
        }
    }

    pub(crate) async fn lsp_hover(&mut self) {
        // Pressing `K` a second time while LSP hover is open focuses the hover buffer
        // so regular Vim motions can navigate inside it.
        if let Some(popup) = &self.cursor_popup
            && popup.kind == CursorPopupKind::LspHover
        {
            if !popup.focused {
                self.focus_cursor_popup();
            }
            return;
        }
        let buf_id = self.active_buffer;
        let (buf_version, cursor_head, line, col, lang, path) = {
            let b = self.active();
            let head = b.cursors.primary().head;
            let (line, col) = b.cursor_line_col(head);
            let (Some(lang), Some(path)) =
                (b.language.clone(), b.kind.file_path().map(PathBuf::from))
            else {
                return;
            };
            (b.version, head, line, col, lang, path)
        };

        // Nanosecond fast path: range-aware cache hit for this `(buffer_id, version)`
        if let Some((text, highlights)) = self.hover_cache_lookup(buf_id, buf_version, line, col) {
            let text = text.to_string();
            let highlights = (**highlights).clone();
            self.open_cursor_popup(
                CursorPopupKind::LspHover,
                "LSP Hover".into(),
                text,
                highlights,
            );
            return;
        }

        let clients: Vec<Arc<LspClient>> = self
            .clients_for_buffer(buf_id)
            .into_iter()
            .map(|(_, c)| c)
            .collect();
        if clients.is_empty() {
            return;
        }

        // Non-blocking async hover across all attached LSP servers: offload LSP roundtrips
        // and Tree-sitter highlighting so the editor remains 100% responsive.
        self.hover_request_seq = self.hover_request_seq.wrapping_add(1);
        let seq = self.hover_request_seq;
        self.hover_in_flight = Some(seq);
        let tx = self.hover_ready_tx.clone();
        let registry = self.syntax_registry.clone();
        tokio::spawn(async move {
            let mut handles = Vec::with_capacity(clients.len());
            for client in clients {
                let p = path.clone();
                handles.push(tokio::spawn(async move {
                    client.hover_detailed(&p, line, col).await.ok().flatten()
                }));
            }
            let mut combined_parts: Vec<String> = Vec::new();
            let mut first_range = None;
            for h in handles {
                if let Ok(Some(resp)) = h.await {
                    if first_range.is_none() {
                        first_range = resp.range;
                    }
                    if !resp.text.trim().is_empty() {
                        combined_parts.push(resp.text);
                    }
                }
            }
            let result = if combined_parts.is_empty() {
                None
            } else {
                let combined = combined_parts.join("\n\n---\n\n");
                let highlights = Arc::new(highlight_lsp_hover(&combined, Some(&lang), &registry));
                let text: Arc<str> = Arc::from(combined);
                Some((first_range, text, highlights))
            };
            let _ = tx.send(HoverReady {
                seq,
                buffer_id: buf_id,
                buffer_version: buf_version,
                cursor_head,
                line,
                col,
                result,
            });
        });
    }

    pub(crate) async fn lsp_goto_definition(&mut self) {
        let Some(path) = self.active().kind.file_path().map(PathBuf::from) else {
            return;
        };
        let clients = self.clients_for_buffer(self.active_buffer);
        if clients.is_empty() {
            return;
        }
        let (line, col) = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head);
        for (_, client) in clients {
            if let Ok(Some((dst_path, dst_line, dst_col))) =
                client.goto_definition(&path, line, col).await
            {
                let _ = self
                    .goto_path_location(&dst_path, dst_line, Some(dst_col))
                    .await;
                return;
            }
        }
    }

    pub(crate) async fn lsp_references(&mut self) {
        let Some(path) = self.active().kind.file_path().map(PathBuf::from) else {
            return;
        };
        let clients = self.clients_for_buffer(self.active_buffer);
        if clients.is_empty() {
            return;
        }
        let (line, col) = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head);
        let mut all_locs: Vec<(PathBuf, usize, usize)> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (_, client) in clients {
            if let Ok(locs) = client.references(&path, line, col).await {
                for loc in locs {
                    if seen.insert(loc.clone()) {
                        all_locs.push(loc);
                    }
                }
            }
        }
        if !all_locs.is_empty() {
            self.open_finder(PickerKind::LspSymbols);
            if let Some(s) = &mut self.finder {
                s.all_items = all_locs
                    .into_iter()
                    .map(|(p, l, c)| PickerItem {
                        display: format!("{}:{}", p.display(), l + 1),
                        path: Some(p),
                        relative_path: None,
                        line: Some(l),
                        col: Some(c),
                        line_content: None,
                        match_ranges: Vec::new(),
                        buffer_id: None,
                        preview_override: None,
                        git_status: None,
                        frecency: None,
                        is_binary: false,
                    })
                    .collect();
            }
            self.update_finder_results();
        }
    }

    pub(crate) async fn lsp_document_symbols(&mut self) {
        let Some(path) = self.active().kind.file_path().map(PathBuf::from) else {
            return;
        };
        let clients = self.clients_for_buffer(self.active_buffer);
        if clients.is_empty() {
            return;
        }
        let mut all_syms: Vec<(String, usize)> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (_, client) in clients {
            if let Ok(syms) = client.document_symbols(&path).await {
                for sym in syms {
                    if seen.insert(sym.clone()) {
                        all_syms.push(sym);
                    }
                }
            }
        }
        if !all_syms.is_empty() {
            self.open_finder(PickerKind::LspSymbols);
            if let Some(s) = &mut self.finder {
                s.all_items = all_syms
                    .into_iter()
                    .map(|(name, l)| PickerItem {
                        display: format!("{name} (line {})", l + 1),
                        path: Some(path.clone()),
                        relative_path: None,
                        line: Some(l),
                        col: Some(0),
                        line_content: None,
                        match_ranges: Vec::new(),
                        buffer_id: Some(self.active_buffer),
                        preview_override: None,
                        git_status: None,
                        frecency: None,
                        is_binary: false,
                    })
                    .collect();
            }
            self.update_finder_results();
        }
    }

    pub(crate) fn notify_lsp_did_change(&self, id: BufferId) {
        if let Some(buf) = self.buffers.get(&id)
            && let Some(path) = buf.kind.file_path()
        {
            let ver = buf.version as i32;
            let ver_i64 = buf.version as i64;
            let text = buf.text();
            for (server_id, client) in self.clients_for_buffer(id) {
                if let Err(e) = client.did_change(path, ver, &text) {
                    tracing::warn!(target: "vee_editor::lsp", server = %server_id, path = %path.display(), error = %e, "LSP didChange failed");
                }
                self.spawn_pull_diagnostics(client, path.to_path_buf(), ver_i64);
            }
        }
    }

    pub(crate) fn lsp_display_name(&self, server_id: &str) -> String {
        self.lsp_server_display_names
            .get(server_id)
            .cloned()
            .unwrap_or_else(|| server_id.to_string())
    }

    /// Displays active and configured LSP servers in a centered floating popup (`:LspInfo` / `:lsp info`)
    /// and updates `status_message` with a one-line summary.
    pub(crate) fn show_lsp_info(&mut self) {
        let resolved = self.resolved_servers_for_buffer(self.active_buffer);
        let mut active_lsps: Vec<String> = self
            .lsp_clients
            .keys()
            .map(|sid| {
                resolved
                    .iter()
                    .find(|s| s.id == *sid)
                    .map(|s| s.display_name.clone())
                    .unwrap_or_else(|| self.lsp_display_name(sid))
            })
            .collect();
        active_lsps.sort();

        let attached_clients = self.clients_for_buffer(self.active_buffer);
        let lang_label = self.active().language.as_deref().unwrap_or("plaintext");
        let buf_label = self.active().kind.display_name();
        let lsp_enabled = self.config.enable_lsp && self.config.lsp.enabled;

        let mut lines: Vec<String> = Vec::new();
        lines.push(format!("Buffer:   {buf_label}"));
        lines.push(format!("Filetype: {lang_label}"));
        lines.push(format!("Root:     {}", self.workspace_root.display()));
        if !lsp_enabled {
            lines.push("Status:   disabled in config".into());
        }
        lines.push(String::new());
        lines.push("Configured / attached servers for this buffer:".into());

        let mut summary_parts: Vec<String> = Vec::new();
        let mut shown_ids: std::collections::HashSet<String> = std::collections::HashSet::new();

        for s in &resolved {
            shown_ids.insert(s.id.clone());
            let state = if self.lsp_clients.contains_key(&s.id) {
                "active".to_string()
            } else if self.lsp_manually_stopped.contains(&s.id) {
                "stopped".to_string()
            } else if let Some(err) = self.lsp_spawn_errors.get(&s.id) {
                format!("failed: {err}")
            } else if self.lsp_spawning.contains(&s.id) {
                "starting".to_string()
            } else {
                "inactive".to_string()
            };
            let cmd_line = if s.args.is_empty() {
                s.command.display().to_string()
            } else {
                format!("{} {}", s.command.display(), s.args.join(" "))
            };
            lines.push(format!("  • {} [{state}]", s.display_name));
            lines.push(format!("      cmd: {cmd_line}"));
            if s.id != s.display_name {
                lines.push(format!("      id:  {}", s.id));
            }
            let is_custom_id = s.id != s.display_name
                && s.command.file_name().and_then(|n| n.to_str()) != Some(s.id.as_str());
            if is_custom_id {
                summary_parts.push(format!(
                    "{} [{}] ({} [{state}])",
                    s.display_name,
                    s.id,
                    s.command.display()
                ));
            } else {
                summary_parts.push(format!(
                    "{} ({} [{state}])",
                    s.display_name,
                    s.command.display()
                ));
            }
        }

        for (sid, _) in &attached_clients {
            if shown_ids.insert(sid.clone()) {
                let label = self.lsp_display_name(sid);
                lines.push(format!("  • {label} [active]"));
                summary_parts.push(format!("{label} [active]"));
            }
        }

        if summary_parts.is_empty() {
            lines.push("  (none)".into());
        }

        lines.push(String::new());
        if active_lsps.is_empty() {
            lines.push("Active workspace servers: (none)".into());
        } else {
            lines.push(format!(
                "Active workspace servers: {}",
                active_lsps.join(", ")
            ));
        }
        lines.push(String::new());
        lines.push("Esc/q: close · :lsp <restart|stop|start> [lsp]".into());

        let buf_info = if !summary_parts.is_empty() {
            Some(format!("{lang_label} -> {}", summary_parts.join(", ")))
        } else {
            self.active()
                .language
                .as_deref()
                .map(|l| format!("{l} -> (none)"))
        };
        self.status_message = match (active_lsps.is_empty(), buf_info) {
            (true, Some(info)) => format!("LSP inactive ({info})"),
            (true, None) => "LSP: no active servers".into(),
            (false, Some(info)) => format!("LSP active: {} | {info}", active_lsps.join(", ")),
            (false, None) => format!("LSP active: {}", active_lsps.join(", ")),
        };
        self.set_popup_overlay("LSP Info", lines);
    }

    /// Returns autocomplete candidates `(label, status)` for `:lsp <restart|stop|start> <lsp>`.
    pub(crate) fn lsp_completion_candidates_for_active_buffer(
        &self,
        subcmd: &str,
    ) -> Vec<(String, String)> {
        let id = self.active_buffer;
        let resolved = self.resolved_servers_for_buffer(id);
        let attached = self.clients_for_buffer(id);
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();

        for s in &resolved {
            if !seen.insert(s.id.clone()) {
                continue;
            }
            let is_running =
                self.lsp_clients.contains_key(&s.id) || self.lsp_spawning.contains(&s.id);
            let status = if self.lsp_clients.contains_key(&s.id) {
                "active"
            } else if self.lsp_spawning.contains(&s.id) {
                "starting"
            } else if self.lsp_manually_stopped.contains(&s.id) {
                "stopped"
            } else {
                "inactive"
            };
            if subcmd == "stop" && !is_running {
                continue;
            }
            out.push((s.display_name.clone(), status.to_string()));
        }

        for (sid, _) in &attached {
            if seen.insert(sid.clone()) {
                out.push((self.lsp_display_name(sid), "active".to_string()));
            }
        }
        out
    }

    fn lsp_matches_target(id: &str, display_name: &str, target: &str) -> bool {
        id.eq_ignore_ascii_case(target) || display_name.eq_ignore_ascii_case(target)
    }

    fn teardown_lsp_servers(&mut self, server_ids: &[String]) {
        for sid in server_ids {
            self.lsp_clients.remove(sid);
            self.lsp_spawning.remove(sid);
            self.lsp_spawn_errors.remove(sid);
            self.lsp_server_display_names.remove(sid);
            self.lsp_opened_docs.retain(|(s, _)| s != sid);
            self.lsp_diagnostics.retain(|(_, s), _| s != sid);
        }
        let all_buf_ids: Vec<BufferId> = self.buffers.keys().copied().collect();
        for bid in all_buf_ids {
            self.rebuild_buffer_diagnostics(bid);
        }
    }

    pub(crate) fn stop_lsp_for_active_buffer(&mut self, target: Option<&str>) {
        let id = self.active_buffer;
        let resolved = self.resolved_servers_for_buffer(id);
        let attached = self.clients_for_buffer(id);
        let mut server_ids: Vec<String> = Vec::new();
        let mut labels: Vec<String> = Vec::new();

        for s in &resolved {
            let matches =
                target.is_none_or(|t| Self::lsp_matches_target(&s.id, &s.display_name, t));
            if matches
                && (self.lsp_clients.contains_key(&s.id) || self.lsp_spawning.contains(&s.id))
                && !server_ids.contains(&s.id)
            {
                server_ids.push(s.id.clone());
                labels.push(s.display_name.clone());
            }
        }
        for (sid, _) in attached {
            let label = self.lsp_display_name(&sid);
            let matches = target.is_none_or(|t| Self::lsp_matches_target(&sid, &label, t));
            if matches && !server_ids.contains(&sid) {
                server_ids.push(sid);
                labels.push(label);
            }
        }

        if server_ids.is_empty() {
            self.status_message = match target {
                Some(name) => format!("LSP: '{name}' is not running for current buffer"),
                None => "LSP: no running servers for current buffer".into(),
            };
            return;
        }
        for sid in &server_ids {
            self.lsp_manually_stopped.insert(sid.clone());
        }
        self.teardown_lsp_servers(&server_ids);
        self.status_message = format!("LSP stopped: {}", labels.join(", "));
    }

    pub(crate) fn start_lsp_for_active_buffer(&mut self, target: Option<&str>) {
        if !self.config.enable_lsp || !self.config.lsp.enabled {
            self.status_message = "LSP is disabled in config".into();
            return;
        }
        let id = self.active_buffer;
        let resolved = self.resolved_servers_for_buffer(id);
        let matched: Vec<crate::config::ResolvedLspServer> = resolved
            .into_iter()
            .filter(|s| target.is_none_or(|t| Self::lsp_matches_target(&s.id, &s.display_name, t)))
            .collect();

        if matched.is_empty() {
            self.status_message = match target {
                Some(name) => format!("LSP: unknown server '{name}' for current buffer"),
                None => "LSP: no servers configured for current buffer".into(),
            };
            return;
        }

        let mut started: Vec<String> = Vec::new();
        let mut already_running: Vec<String> = Vec::new();
        for s in matched {
            self.lsp_manually_stopped.remove(&s.id);
            if self.lsp_clients.contains_key(&s.id) || self.lsp_spawning.contains(&s.id) {
                already_running.push(s.display_name.clone());
            } else {
                started.push(s.display_name.clone());
                self.spawn_lsp_server_for_buffer(id, s);
            }
        }
        if !started.is_empty() {
            self.status_message = format!("LSP starting: {}", started.join(", "));
        } else {
            self.status_message = format!("LSP already running: {}", already_running.join(", "));
        }
    }

    pub(crate) fn restart_lsp_for_active_buffer(&mut self, target: Option<&str>) {
        let id = self.active_buffer;
        let resolved = self.resolved_servers_for_buffer(id);
        let active_ids: Vec<String> = self
            .clients_for_buffer(id)
            .into_iter()
            .map(|(sid, _)| sid)
            .collect();
        let mut server_ids: Vec<String> = Vec::new();
        let mut restart_labels: Vec<String> = Vec::new();
        let mut matched_resolved: Vec<crate::config::ResolvedLspServer> = Vec::new();

        for s in resolved {
            let matches =
                target.is_none_or(|t| Self::lsp_matches_target(&s.id, &s.display_name, t));
            if matches && !server_ids.contains(&s.id) {
                server_ids.push(s.id.clone());
                restart_labels.push(s.display_name.clone());
                matched_resolved.push(s);
            }
        }
        for sid in active_ids {
            let label = self.lsp_display_name(&sid);
            let matches = target.is_none_or(|t| Self::lsp_matches_target(&sid, &label, t));
            if matches && !server_ids.contains(&sid) {
                restart_labels.push(label);
                server_ids.push(sid);
            }
        }
        if server_ids.is_empty() {
            self.status_message = match target {
                Some(name) => format!("LSP: unknown server '{name}' for current buffer"),
                None => "LSP: no servers configured for current buffer".into(),
            };
            return;
        }
        for sid in &server_ids {
            self.lsp_manually_stopped.remove(sid);
        }
        self.teardown_lsp_servers(&server_ids);
        if target.is_some() {
            if self.config.enable_lsp && self.config.lsp.enabled {
                for s in matched_resolved {
                    self.spawn_lsp_server_for_buffer(id, s);
                }
            }
        } else {
            self.ensure_lsp_for_buffer(id);
        }
        self.status_message = format!("LSP restarting: {}", restart_labels.join(", "));
    }
}

/// Maps a canonical Vee/Tree-sitter language ID + file path to the LSP `languageId`
/// expected by language servers (e.g. `tsx` -> `typescriptreact`, `jsx` -> `javascriptreact`,
/// `bash`/`sh` -> `shellscript`).
pub(crate) fn lsp_language_id(lang: Option<&str>, path: &Path) -> String {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match lang {
        Some("tsx") => "typescriptreact".to_string(),
        Some("jsx") => "javascriptreact".to_string(),
        Some("javascript") if ext.as_deref() == Some("jsx") => "javascriptreact".to_string(),
        Some("typescript") if ext.as_deref() == Some("tsx") => "typescriptreact".to_string(),
        Some("bash" | "sh") => "shellscript".to_string(),
        Some(other) => other.to_string(),
        None => "plaintext".to_string(),
    }
}
