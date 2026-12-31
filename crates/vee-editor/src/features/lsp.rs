use crate::editor::*;

/// A configured LSP server bound to the concrete project `root_dir` resolved for a buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BufferLspServer {
    pub server: crate::config::ResolvedLspServer,
    pub root_dir: PathBuf,
}

impl BufferLspServer {
    pub(crate) fn key(&self) -> LspClientKey {
        LspClientKey::new(self.server.id.clone(), self.root_dir.clone())
    }
}

/// Cached per-buffer LSP resolution snapshot (self-validating on path/language/workspace_root).
#[derive(Debug, Clone)]
pub(crate) struct CachedBufferLsp {
    pub file_path: PathBuf,
    pub language: Option<String>,
    pub workspace_root: PathBuf,
    pub normalized_buf_dir: PathBuf,
    pub servers: Vec<BufferLspServer>,
}

impl Editor {
    /// Clears all cached per-buffer LSP resolutions and spell-dictionary presence.
    pub(crate) fn invalidate_lsp_buffer_cache(&self) {
        self.lsp_buffer_cache.borrow_mut().clear();
        self.spell_has_dicts_cache.set(None);
    }

    /// Invalidates cached LSP resolution for a single buffer `id`.
    pub(crate) fn invalidate_lsp_buffer_cache_for(&self, id: BufferId) {
        self.lsp_buffer_cache.borrow_mut().remove(&id);
    }

    /// Returns (and lazily caches) the resolved LSP bindings and normalized parent directory for `id`.
    pub(crate) fn cached_buffer_lsp(&self, id: BufferId) -> Option<CachedBufferLsp> {
        let buf = self.buffers.get(&id)?;
        let file_path = buf.kind.file_path()?;

        if let Some(entry) = self.lsp_buffer_cache.borrow().get(&id)
            && entry.file_path == file_path
            && entry.language == buf.language
            && entry.workspace_root == self.workspace_root
        {
            return Some(entry.clone());
        }

        let abs_file = if file_path.is_absolute() {
            file_path.to_path_buf()
        } else {
            self.workspace_root.join(file_path)
        };
        let normalized_buf_dir =
            vee_lsp::normalize_root_dir(abs_file.parent().unwrap_or(&self.workspace_root));

        let mut servers: Vec<BufferLspServer> = Vec::new();
        let resolved = self
            .config
            .lsp
            .resolve_servers_for_buffer(buf.language.as_deref(), &self.languages);
        for server in resolved {
            if let Some(root_dir) = server.resolve_root_dir(file_path, &self.workspace_root) {
                servers.push(BufferLspServer { server, root_dir });
            }
        }

        if self.config.spell.should_attach_to_buffer(
            file_path,
            buf.language.as_deref(),
            &self.workspace_root,
        ) && let Some(mut spell_srv) = self.config.spell.resolved_lsp_server_with_has_dicts(
            self.resolved_exe_path.clone(),
            |dirs| match self.spell_has_dicts_cache.get() {
                Some(cached) => cached,
                None => {
                    let has = vee_spell::has_any_installed_dictionary(dirs);
                    self.spell_has_dicts_cache.set(Some(has));
                    has
                }
            },
        ) && !servers.iter().any(|b| b.server.id == spell_srv.id)
        {
            spell_srv.args.push("--log-level".to_string());
            spell_srv
                .args
                .push(self.config.log.parse_level().0.as_str().to_string());
            let root_dir = spell_srv
                .resolve_root_dir(file_path, &self.workspace_root)
                .unwrap_or_else(|| vee_lsp::normalize_root_dir(&self.workspace_root));
            servers.push(BufferLspServer {
                server: spell_srv,
                root_dir,
            });
        }

        let entry = CachedBufferLsp {
            file_path: file_path.to_path_buf(),
            language: buf.language.clone(),
            workspace_root: self.workspace_root.clone(),
            normalized_buf_dir,
            servers,
        };
        self.lsp_buffer_cache.borrow_mut().insert(id, entry.clone());
        Some(entry)
    }

    /// Returns all configured LSP servers that apply to buffer `id` (including multi-server, `"*"`,
    /// and `vee-spell`), each bound to its resolved project `root_dir`.
    /// Servers whose root markers are required and absent for this buffer are omitted.
    pub(crate) fn resolved_servers_for_buffer(&self, id: BufferId) -> Vec<BufferLspServer> {
        self.cached_buffer_lsp(id)
            .map(|c| c.servers)
            .unwrap_or_default()
    }

    /// Returns all active LSP clients attached to buffer `id`, in deterministic order.
    pub(crate) fn clients_for_buffer(&self, id: BufferId) -> Vec<(LspClientKey, Arc<LspClient>)> {
        if self.lsp_clients.is_empty() {
            return Vec::new();
        }
        let Some(buf) = self.buffers.get(&id) else {
            return Vec::new();
        };
        let Some(cached) = self.cached_buffer_lsp(id) else {
            return Vec::new();
        };
        let buf_dir = &cached.normalized_buf_dir;

        let mut out: Vec<(LspClientKey, Arc<LspClient>)> = Vec::new();
        let mut seen: std::collections::HashSet<LspClientKey> = std::collections::HashSet::new();
        let mut configured_server_ids: std::collections::HashSet<String> =
            std::collections::HashSet::new();

        for binding in cached.servers {
            configured_server_ids.insert(binding.server.id.clone());
            let key = binding.key();
            if let Some(client) = self.lsp_clients.get(&key)
                && seen.insert(key.clone())
            {
                out.push((key, client.clone()));
            }
        }

        // Also match directly injected clients (tests/benchmarks) whose root covers this buffer
        // (or has an empty root) and whose server_id/language matches, without leaking sibling
        // roots of already-configured servers.
        if let Some(lang) = buf.language.as_deref() {
            let mut extra_keys: Vec<LspClientKey> = self
                .lsp_clients
                .iter()
                .filter(|(k, c)| {
                    if seen.contains(*k) {
                        return false;
                    }
                    let root_covers_buf =
                        k.root_dir.as_os_str().is_empty() || buf_dir.starts_with(&k.root_dir);
                    if !root_covers_buf {
                        return false;
                    }
                    // Never fall back to a parent-root instance of a server that resolved to a
                    // specific (different) root for this buffer.
                    if configured_server_ids.contains(&k.server_id)
                        && !k.root_dir.as_os_str().is_empty()
                    {
                        return false;
                    }
                    k.server_id == lang || c.language == lang || c.language == "*"
                })
                .map(|(k, _)| k.clone())
                .collect();
            extra_keys.sort();
            for key in extra_keys {
                if let Some(client) = self.lsp_clients.get(&key)
                    && seen.insert(key.clone())
                {
                    out.push((key, client.clone()));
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
            .flat_map(|(_, (_, diags))| diags.iter().map(|d| d.diagnostic.clone()))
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

    /// Rebuilds `buf.document_colors` by merging per-server colors from all active LSP servers,
    /// sorted by range start and deduplicated by range so overlapping multi-server reports do not
    /// render duplicate inline swatches.
    pub(crate) fn rebuild_buffer_document_colors(&mut self, id: BufferId) {
        let mut merged: Vec<vee_core::DocumentColor> = self
            .lsp_document_colors
            .iter()
            .filter(|((bid, _), _)| *bid == id)
            .flat_map(|(_, colors)| colors.iter().copied())
            .collect();
        merged.sort_by_key(|c| (c.line, c.col, c.end_line, c.end_col));
        merged.dedup_by(|a, b| {
            a.line == b.line && a.col == b.col && a.end_line == b.end_line && a.end_col == b.end_col
        });
        if let Some(buf) = self.buffers.get_mut(&id) {
            buf.document_colors = merged;
        }
    }

    /// Spawns a non-blocking `textDocument/documentColor` request for servers advertising
    /// `colorProvider` when `[lsp.document_color].enabled` is true.
    pub(crate) fn spawn_document_colors(
        &self,
        client: Arc<LspClient>,
        path: PathBuf,
        version: i64,
    ) {
        if !self.config.lsp.document_color.enabled || !client.supports_document_color() {
            return;
        }
        let tx = self.lsp_events_tx.clone();
        let server = client.server_id.clone();
        let root_dir = client.root_dir.clone();
        tokio::spawn(async move {
            if let Ok(colors) = client.document_colors(&path).await {
                let _ = tx.send(LspEvent::DocumentColors {
                    server,
                    root_dir,
                    path,
                    version: Some(version),
                    colors,
                });
            }
        });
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
        let root_dir = client.root_dir.clone();
        tokio::spawn(async move {
            if let Ok(PullDiagnosticsResult::Full { items, .. }) =
                client.pull_diagnostics(&path, None).await
            {
                let _ = tx.send(LspEvent::Diagnostics {
                    server,
                    root_dir,
                    path,
                    version: Some(version),
                    diagnostics: items,
                });
            }
        });
    }

    /// Broadcasts `didSave` and `didChangeWatchedFiles` to all LSP clients attached to `id`,
    /// and pulls diagnostics for servers using LSP 3.17 pull diagnostics.
    /// When a CSpell configuration or word-list file is saved, also notifies all other active
    /// `vee-spell` clients so sibling/nested roots importing it hot-reload immediately.
    pub(crate) fn notify_lsp_did_save(&self, id: BufferId, path: &Path, text: &str) {
        let ver = self.buffers.get(&id).map_or(0, |b| b.version as i64);
        let mut notified_keys = std::collections::HashSet::new();
        for (client_key, client) in self.clients_for_buffer(id) {
            if let Err(e) = client.did_save(path, Some(text)) {
                tracing::warn!(target: "vee_editor::lsp", server = %client_key.server_id, root = %client_key.root_dir.display(), path = %path.display(), error = %e, "LSP didSave failed");
            }
            if let Err(e) = client.did_change_watched_files(path, 2) {
                tracing::warn!(target: "vee_editor::lsp", server = %client_key.server_id, root = %client_key.root_dir.display(), path = %path.display(), error = %e, "LSP didChangeWatchedFiles failed");
            }
            notified_keys.insert(client_key);
            self.spawn_pull_diagnostics(client.clone(), path.to_path_buf(), ver);
            self.spawn_document_colors(client, path.to_path_buf(), ver);
        }

        let is_spell_config_or_dict = vee_spell::is_cspell_config_file(path)
            || path
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("package.json"))
            || path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("txt"));
        if is_spell_config_or_dict {
            for (key, client) in &self.lsp_clients {
                if key.server_id == "vee-spell"
                    && !notified_keys.contains(key)
                    && let Err(e) = client.did_change_watched_files(path, 2)
                {
                    tracing::warn!(target: "vee_editor::lsp", server = %key.server_id, root = %key.root_dir.display(), path = %path.display(), error = %e, "LSP didChangeWatchedFiles broadcast failed");
                }
            }
        }
    }

    /// Spawns a single resolved LSP server (or attaches `didOpen` if already running) for buffer `id`.
    pub(crate) fn spawn_lsp_server_for_buffer(&mut self, id: BufferId, binding: BufferLspServer) {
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
        let key = binding.key();

        self.lsp_server_display_names.insert(
            binding.server.id.clone(),
            binding.server.display_name.clone(),
        );

        if let Some(client) = self.lsp_clients.get(&key).cloned() {
            if self.lsp_opened_docs.insert((key, path.clone())) {
                let _ = client.did_open(&path, &lsp_lang_id, version, &text);
                self.spawn_pull_diagnostics(client.clone(), path.clone(), version_i64);
                self.spawn_document_colors(client, path, version_i64);
            }
            return;
        }

        if self.lsp_spawning.contains(&key) {
            return;
        }

        self.lsp_spawning.insert(key.clone());
        let server_id = key.server_id;
        let root = key.root_dir;
        let lang_for_spawn = lsp_lang_id;
        let cmd = binding.server.command.to_string_lossy().into_owned();
        let args = binding.server.args;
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
                        root_dir: root,
                        language: lang_for_spawn,
                        client,
                    });
                }
                Err(err) => {
                    let _ = tx.send(LspEvent::SpawnFailed {
                        server: server_id,
                        root_dir: root,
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
        self.invalidate_lsp_buffer_cache_for(id);
        let servers = self.resolved_servers_for_buffer(id);
        for binding in servers {
            if self.lsp_manually_stopped.contains(&binding.key()) {
                continue;
            }
            self.spawn_lsp_server_for_buffer(id, binding);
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
    /// Returns `true` if any state changed and requires a redraw.
    pub fn poll_lsp_events(&mut self) -> bool {
        let mut changed = false;
        changed |= self.check_external_modifications(false);
        changed |= self.poll_autosave();
        changed |= self.poll_treesitter_events();
        changed |= self.poll_spell_events();
        changed |= self.poll_fff_scan_progress();
        changed |= self.poll_finder_search();
        changed |= self.prune_expired_notifications();
        while let Ok(req) = self.git_shim_rx.try_recv() {
            self.handle_git_shim_request(req);
            changed = true;
        }
        while let Ok(ev) = self.git_job_rx.try_recv() {
            self.handle_git_job_event(ev);
            changed = true;
        }
        while let Ok(ready) = self.format_ready_rx.try_recv() {
            self.handle_format_ready(ready);
            changed = true;
        }
        if let Some((bid, ver, line, col, manual, mut rx)) = self.cmp_lsp_pending.take() {
            match rx.try_recv() {
                Ok((lsp_items, spell_items)) => {
                    changed = true;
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
                            let mut next = crate::features::cmp::CmpState::new(
                                items, prefix, &buf.rope, line, col,
                            );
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
            changed = true;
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
            changed = true;
        }
        while let Ok(ev) = self.lsp_events_rx.try_recv() {
            changed = true;
            match ev {
                LspEvent::Diagnostics {
                    server,
                    root_dir,
                    path,
                    version,
                    diagnostics,
                } => {
                    let key = LspClientKey::new(server, root_dir);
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
                            .insert((bid, key.clone()), (version, diagnostics.clone()));
                        self.rebuild_buffer_diagnostics(bid);
                    }
                }
                LspEvent::DiagnosticRefresh { server, root_dir } => {
                    let key = LspClientKey::new(server, root_dir);
                    if let Some(client) = self.lsp_clients.get(&key).cloned() {
                        let targets: Vec<(PathBuf, i64)> = self
                            .buffers
                            .values()
                            .filter_map(|b| {
                                let path = b.kind.file_path()?;
                                if self
                                    .lsp_opened_docs
                                    .contains(&(key.clone(), path.to_path_buf()))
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
                LspEvent::DocumentColors {
                    server,
                    root_dir,
                    path,
                    version,
                    colors,
                } => {
                    let key = LspClientKey::new(server, root_dir);
                    let matching_ids: Vec<BufferId> = self
                        .buffers
                        .values()
                        .filter_map(|b| {
                            let buf_path = b.kind.file_path()?;
                            if !paths_match(buf_path, &path) {
                                return None;
                            }
                            if let Some(col_ver) = version
                                && col_ver < b.version as i64
                            {
                                return None;
                            }
                            Some(b.id)
                        })
                        .collect();
                    for bid in matching_ids {
                        let resolved: Vec<vee_core::DocumentColor> = if let Some(buf) =
                            self.buffers.get(&bid)
                        {
                            colors
                                .iter()
                                .map(|c| {
                                    let start_abs =
                                        Self::utf16_col_to_char_offset(&buf.rope, c.line, c.col);
                                    let end_abs = Self::utf16_col_to_char_offset(
                                        &buf.rope, c.end_line, c.end_col,
                                    );
                                    let (line, col) = buf.cursor_line_col(start_abs);
                                    let (end_line, end_col) = buf.cursor_line_col(end_abs);
                                    vee_core::DocumentColor {
                                        line,
                                        col,
                                        end_line,
                                        end_col,
                                        r: c.r,
                                        g: c.g,
                                        b: c.b,
                                        a: c.a,
                                    }
                                })
                                .collect()
                        } else {
                            Vec::new()
                        };
                        self.lsp_document_colors
                            .insert((bid, key.clone()), resolved);
                        self.rebuild_buffer_document_colors(bid);
                    }
                }
                LspEvent::ApplyEdit { label, edit } => {
                    let lbl = label.as_deref().unwrap_or("lsp applyEdit");
                    self.apply_workspace_edit(edit, lbl);
                }
                LspEvent::ClientReady {
                    server,
                    root_dir,
                    language,
                    client,
                } => {
                    let key = LspClientKey::new(server, root_dir);
                    self.lsp_spawning.remove(&key);
                    self.lsp_spawn_errors.remove(&key);
                    // Send didOpen once for every open file buffer bound to this `(server, root_dir)`.
                    let buf_ids: Vec<BufferId> = self.buffers.keys().copied().collect();
                    let open_targets: Vec<(PathBuf, String, i32, i64, String)> = buf_ids
                        .into_iter()
                        .filter_map(|bid| {
                            let b = self.buffers.get(&bid)?;
                            let path = b.kind.file_path()?;
                            let bindings = self.resolved_servers_for_buffer(bid);
                            let matches_binding = bindings.iter().any(|bs| bs.key() == key);
                            let matches_injected = !matches_binding
                                && !bindings.iter().any(|bs| bs.server.id == key.server_id)
                                && (key.root_dir.as_os_str().is_empty() || {
                                    let abs = if path.is_absolute() {
                                        path.to_path_buf()
                                    } else {
                                        self.workspace_root.join(path)
                                    };
                                    let bdir = vee_lsp::normalize_root_dir(
                                        abs.parent().unwrap_or(&self.workspace_root),
                                    );
                                    bdir.starts_with(&key.root_dir)
                                })
                                && (b.language.as_deref() == Some(language.as_str())
                                    || language == "*");
                            if !matches_binding && !matches_injected {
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
                        if self.lsp_opened_docs.insert((key.clone(), path.clone())) {
                            if let Err(e) = client.did_open(&path, &lang_id, ver, &text) {
                                tracing::warn!(target: "vee_editor::lsp", server = %key.server_id, root = %key.root_dir.display(), path = %path.display(), error = %e, "LSP didOpen failed");
                            }
                            self.spawn_pull_diagnostics(client.clone(), path.clone(), ver_i64);
                            self.spawn_document_colors(client.clone(), path, ver_i64);
                        }
                    }
                    self.lsp_clients.insert(key, client);
                }
                LspEvent::SpawnFailed {
                    server,
                    root_dir,
                    language,
                    error,
                } => {
                    let key = LspClientKey::new(server, root_dir);
                    tracing::error!(
                        target: "vee_editor::lsp",
                        server = %key.server_id,
                        root = %key.root_dir.display(),
                        language = %language,
                        error = %error,
                        "LSP server spawn failed"
                    );
                    self.lsp_spawning.remove(&key);
                    self.lsp_spawn_errors.insert(key, error);
                }
                LspEvent::LogMessage(msg) => {
                    self.status_message = msg;
                }
            }
        }
        changed
    }

    /// Converts an LSP UTF-16 column offset on `line` into a Rope char offset.
    pub(crate) fn utf16_col_to_char_offset(
        rope: &ropey::Rope,
        line: usize,
        utf16_col: usize,
    ) -> usize {
        if line >= rope.len_lines() {
            return rope.len_chars();
        }
        let line_start = rope.line_to_char(line);
        let char_off = crate::features::cmp::utf16_col_to_char_col(rope.line(line), utf16_col);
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

    /// Applies an LSP `WorkspaceEdit` (ordered text edits across open & unopened files + resource ops).
    /// Returns `(files_touched, edits_applied)`.
    pub fn apply_workspace_edit(
        &mut self,
        edit: vee_lsp::WorkspaceEdit,
        label: &str,
    ) -> (usize, usize) {
        let mut touched_files: std::collections::HashSet<PathBuf> =
            std::collections::HashSet::new();
        let mut edits_applied = 0usize;
        let mut resource_ops_applied = 0usize;

        for op in edit.ops {
            match op {
                vee_lsp::WorkspaceEditOp::TextEdits { path, edits } => {
                    if edits.is_empty() {
                        continue;
                    }
                    // Find existing open buffer (via normalized path matching) or load from disk
                    // so edits remain undoable across all touched files.
                    let buf_id = self
                        .buffers
                        .iter()
                        .find_map(|(&id, b)| {
                            b.kind
                                .file_path()
                                .is_some_and(|p| paths_match(p, &path))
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
                        tracing::warn!(
                            target: "vee_editor::lsp",
                            path = %path.display(),
                            "workspaceEdit could not open target file"
                        );
                        continue;
                    };
                    let changes: Vec<Change> = {
                        let rope = &self.buffers[&buf_id].rope;
                        edits
                            .into_iter()
                            .map(|e| {
                                let from =
                                    Self::utf16_col_to_char_offset(rope, e.start_line, e.start_col);
                                let to =
                                    Self::utf16_col_to_char_offset(rope, e.end_line, e.end_col);
                                Change::new(from.min(to), from.max(to), e.new_text)
                            })
                            .collect()
                    };
                    if !changes.is_empty() {
                        edits_applied += changes.len();
                        touched_files.insert(path);
                        self.apply_tx_to_buffer(
                            buf_id,
                            Transaction::from_changes(changes),
                            label,
                            Assoc::Before,
                        );
                    }
                }
                vee_lsp::WorkspaceEditOp::Resource(res_op) => match res_op {
                    vee_lsp::ResourceOp::Create { path, overwrite } => {
                        if overwrite || !path.exists() {
                            if let Some(parent) = path.parent()
                                && let Err(e) = std::fs::create_dir_all(parent)
                            {
                                tracing::error!(target: "vee_editor::lsp", path = %parent.display(), error = %e, "workspaceEdit create_dir_all failed");
                            }
                            match std::fs::write(&path, "") {
                                Ok(()) => resource_ops_applied += 1,
                                Err(e) => {
                                    tracing::error!(target: "vee_editor::lsp", path = %path.display(), error = %e, "workspaceEdit create file failed");
                                }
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
                                    resource_ops_applied += 1;
                                    for buf in self.buffers.values_mut() {
                                        if buf
                                            .kind
                                            .file_path()
                                            .is_some_and(|p| paths_match(p, &old_path))
                                        {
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
                            match std::fs::remove_dir_all(&path) {
                                Ok(()) => resource_ops_applied += 1,
                                Err(e) => {
                                    tracing::error!(target: "vee_editor::lsp", path = %path.display(), error = %e, "workspaceEdit remove_dir_all failed");
                                }
                            }
                        } else if path.is_file() {
                            match std::fs::remove_file(&path) {
                                Ok(()) => resource_ops_applied += 1,
                                Err(e) => {
                                    tracing::error!(target: "vee_editor::lsp", path = %path.display(), error = %e, "workspaceEdit remove_file failed");
                                }
                            }
                        }
                    }
                },
            }
        }

        let files_touched = touched_files.len();
        if files_touched > 0 {
            self.status_message =
                format!("{label}: applied {edits_applied} edit(s) across {files_touched} file(s)");
        } else if resource_ops_applied > 0 {
            self.status_message =
                format!("{label}: applied {resource_ops_applied} file operation(s)");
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
        let buf_id = self.active_buffer;
        let is_visual_line = is_visual && self.mode == Mode::VisualLine;
        let Some((lang, path, buf_version, sl, sc, el, ec)) = ({
            let buf = self.active();
            let (start_pos, end_pos) = if is_visual_line {
                let (s, e) = buf.cursors.primary().range();
                let (s_line, _) = buf.cursor_line_col(s);
                let (e_line, _) = buf.cursor_line_col(e);
                let line_start = motion::line_start_char(&buf.rope, s_line);
                let line_end = motion::line_last_char(&buf.rope, e_line, true);
                (line_start, line_end)
            } else if is_visual {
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
                    Some((l, p.to_path_buf(), buf.version as i64, sl, sc, el, ec))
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
        let clients = self.clients_for_buffer(buf_id);
        if clients.is_empty() {
            self.status_message = format!("LSP code action: no active client for {lang}");
            return;
        }
        let capable: Vec<(LspClientKey, Arc<LspClient>)> = clients
            .into_iter()
            .filter(|(_, c)| c.supports_code_action())
            .collect();
        if capable.is_empty() {
            self.status_message = format!("LSP: {lang} server does not support code actions");
            return;
        }

        // Prepare per-server verbatim diagnostics (and track which pull-diagnostic servers
        // have stale/missing diagnostics for the current buffer version).
        let only_owned: Option<Vec<String>> =
            only_kinds.map(|ks| ks.iter().map(|s| (*s).to_string()).collect());
        let mut handles = Vec::with_capacity(capable.len());
        for (client_key, client) in capable {
            let (cached_ver, cached_diags) = self
                .lsp_diagnostics
                .get(&(buf_id, client_key.clone()))
                .cloned()
                .unwrap_or_default();
            let needs_pull = client.supports_pull_diagnostics() && cached_ver != Some(buf_version);
            let path_clone = path.clone();
            let only_clone = only_owned.clone();
            handles.push(tokio::spawn(async move {
                let mut refreshed_diags: Option<Vec<vee_lsp::LspDiagnostic>> = None;
                let diags = if needs_pull {
                    match client.pull_diagnostics(&path_clone, None).await {
                        Ok(PullDiagnosticsResult::Full { items, .. }) => {
                            refreshed_diags = Some(items.clone());
                            items
                        }
                        _ => cached_diags,
                    }
                } else {
                    cached_diags
                };
                let only_refs: Option<Vec<&str>> = only_clone
                    .as_ref()
                    .map(|v| v.iter().map(String::as_str).collect());
                let res = client
                    .code_actions(&path_clone, sl, sc, el, ec, only_refs.as_deref(), &diags)
                    .await;
                (client_key, refreshed_diags, res)
            }));
        }

        let mut collected: Vec<(LspClientKey, vee_lsp::CodeActionItem)> = Vec::new();
        let mut last_err: Option<String> = None;
        let mut diags_updated = false;
        for h in handles {
            let Ok((client_key, refreshed_diags, res)) = h.await else {
                continue;
            };
            if let Some(items) = refreshed_diags {
                self.lsp_diagnostics
                    .insert((buf_id, client_key.clone()), (Some(buf_version), items));
                diags_updated = true;
            }
            match res {
                Ok(items) => {
                    for item in items {
                        if let Some(kinds) = only_kinds
                            && !vee_lsp::code_action_matches_kinds(item.kind.as_deref(), kinds)
                        {
                            continue;
                        }
                        collected.push((client_key.clone(), item));
                    }
                }
                Err(err) => {
                    tracing::warn!(
                        target: "vee_editor::lsp",
                        server = %client_key.server_id,
                        error = %err,
                        "LSP codeAction request failed"
                    );
                    last_err = Some(err.to_string());
                }
            }
        }
        if diags_updated {
            self.rebuild_buffer_diagnostics(buf_id);
        }

        // Sort: enabled preferred actions first, then enabled actions, then disabled actions
        // (preserving server order within each bucket).
        collected.sort_by_key(|(_, item)| (item.disabled.is_some(), !item.is_preferred));

        if collected.is_empty() {
            if let Some(err) = last_err {
                self.status_message = format!("LSP codeAction error: {err}");
            } else if let Some(kind) = only_kinds.and_then(|k| k.first().copied()) {
                self.status_message = format!("LSP: no {kind} actions available");
            } else {
                self.status_message = "LSP: no code actions available".into();
            }
        } else if only_kinds.is_some() && collected.len() == 1 && collected[0].1.disabled.is_none()
        {
            let (client_key, item) = collected.remove(0);
            self.execute_code_action_item(&client_key, item).await;
        } else {
            let title = match only_kinds.and_then(|k| k.first().copied()) {
                Some("refactor.extract") => "LSP Extract".to_string(),
                Some("refactor.inline") => "LSP Inline".to_string(),
                Some("source") => "LSP Source Actions".to_string(),
                Some("source.organizeImports") => "LSP Organize Imports".to_string(),
                Some(kind) => format!("LSP Code Actions ({kind})"),
                None => "LSP Code Actions".to_string(),
            };
            self.open_code_action_menu(title, collected);
        }
    }

    /// Returns deduplicated `codeActionKinds` advertised by active LSP clients for the
    /// active buffer, augmented with standard LSP 3.17 fallback kinds for `:lsp action` completion.
    pub(crate) fn lsp_code_action_kind_candidates(&self) -> Vec<(String, String)> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for (key, client) in self.clients_for_buffer(self.active_buffer) {
            if !client.supports_code_action() {
                continue;
            }
            let srv = self.lsp_display_name(&key.server_id);
            for kind in client.code_action_kinds() {
                if seen.insert(kind.clone()) {
                    out.push((kind, srv.clone()));
                }
            }
        }
        const STANDARD_KINDS: &[(&str, &str)] = &[
            ("quickfix", "Quick fixes"),
            ("refactor", "Refactorings"),
            ("refactor.extract", "Extract refactorings"),
            ("refactor.inline", "Inline refactorings"),
            ("refactor.rewrite", "Rewrite refactorings"),
            ("source", "Source actions"),
            ("source.organizeImports", "Organize imports"),
            ("source.fixAll", "Fix all auto-fixable issues"),
        ];
        for &(kind, desc) in STANDARD_KINDS {
            if seen.insert(kind.to_string()) {
                out.push((kind.to_string(), desc.to_string()));
            }
        }
        out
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
        if self.lsp_clients.is_empty() {
            return;
        }
        let clients = self.clients_for_buffer(id);
        if clients.is_empty() {
            return;
        }
        if let Some(buf) = self.buffers.get(&id)
            && let Some(path) = buf.kind.file_path()
        {
            let ver = buf.version as i32;
            let ver_i64 = buf.version as i64;
            let text = buf.text();
            for (client_key, client) in clients {
                if let Err(e) = client.did_change(path, ver, &text) {
                    tracing::warn!(target: "vee_editor::lsp", server = %client_key.server_id, root = %client_key.root_dir.display(), path = %path.display(), error = %e, "LSP didChange failed");
                }
                self.spawn_pull_diagnostics(client.clone(), path.to_path_buf(), ver_i64);
                self.spawn_document_colors(client, path.to_path_buf(), ver_i64);
            }
        }
    }

    pub(crate) fn lsp_display_name(&self, server_id: &str) -> String {
        self.lsp_server_display_names
            .get(server_id)
            .cloned()
            .unwrap_or_else(|| server_id.to_string())
    }

    fn format_root_label(&self, root_dir: &Path) -> String {
        let norm_ws = vee_lsp::normalize_root_dir(&self.workspace_root);
        if root_dir.as_os_str().is_empty() {
            return "(none)".to_string();
        }
        if root_dir == norm_ws {
            return ".".to_string();
        }
        if let Ok(rel) = root_dir.strip_prefix(&norm_ws) {
            return rel.display().to_string();
        }
        root_dir.display().to_string()
    }

    /// Displays active and configured LSP servers in a centered floating popup (`:LspInfo` / `:lsp info`)
    /// and updates `status_message` with a one-line summary.
    pub(crate) fn show_lsp_info(&mut self) {
        self.invalidate_lsp_buffer_cache_for(self.active_buffer);
        let resolved = self.resolved_servers_for_buffer(self.active_buffer);
        let norm_ws = vee_lsp::normalize_root_dir(&self.workspace_root);
        let mut server_id_counts: HashMap<&str, usize> = HashMap::new();
        for key in self.lsp_clients.keys() {
            *server_id_counts.entry(key.server_id.as_str()).or_insert(0) += 1;
        }
        let mut active_lsps: Vec<String> = self
            .lsp_clients
            .keys()
            .map(|key| {
                let name = resolved
                    .iter()
                    .find(|b| b.server.id == key.server_id)
                    .map(|b| b.server.display_name.clone())
                    .unwrap_or_else(|| self.lsp_display_name(&key.server_id));
                let multi = server_id_counts
                    .get(key.server_id.as_str())
                    .copied()
                    .unwrap_or(0)
                    > 1;
                if multi || (!key.root_dir.as_os_str().is_empty() && key.root_dir != norm_ws) {
                    format!("{name} ({})", self.format_root_label(&key.root_dir))
                } else {
                    name
                }
            })
            .collect();
        active_lsps.sort();

        let attached_clients = self.clients_for_buffer(self.active_buffer);
        let lang_label = self.active().language.as_deref().unwrap_or("plaintext");
        let buf_label = self.active().kind.display_name();
        let lsp_enabled = self.config.enable_lsp && self.config.lsp.enabled;

        let mut lines: Vec<String> = Vec::new();
        lines.push(format!("Buffer:    {buf_label}"));
        lines.push(format!("Filetype:  {lang_label}"));
        lines.push(format!("Workspace: {}", self.workspace_root.display()));
        if !lsp_enabled {
            lines.push("Status:    disabled in config".into());
        }
        lines.push(String::new());
        lines.push("Configured / attached servers for this buffer:".into());

        let mut summary_parts: Vec<String> = Vec::new();
        let mut shown_keys: std::collections::HashSet<LspClientKey> =
            std::collections::HashSet::new();

        for binding in &resolved {
            let s = &binding.server;
            let key = binding.key();
            shown_keys.insert(key.clone());
            let state = if self.lsp_clients.contains_key(&key) {
                "active".to_string()
            } else if self.lsp_manually_stopped.contains(&key) {
                "stopped".to_string()
            } else if let Some(err) = self.lsp_spawn_errors.get(&key) {
                format!("failed: {err}")
            } else if self.lsp_spawning.contains(&key) {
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
            lines.push(format!("      root: {}", binding.root_dir.display()));
            lines.push(format!("      cmd:  {cmd_line}"));
            if s.id != s.display_name {
                lines.push(format!("      id:   {}", s.id));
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

        for (key, _) in &attached_clients {
            if shown_keys.insert(key.clone()) {
                let label = self.lsp_display_name(&key.server_id);
                lines.push(format!("  • {label} [active]"));
                if !key.root_dir.as_os_str().is_empty() {
                    lines.push(format!("      root: {}", key.root_dir.display()));
                }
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
        let mut seen: std::collections::HashSet<LspClientKey> = std::collections::HashSet::new();
        let mut out = Vec::new();

        for binding in &resolved {
            let key = binding.key();
            if !seen.insert(key.clone()) {
                continue;
            }
            let is_running =
                self.lsp_clients.contains_key(&key) || self.lsp_spawning.contains(&key);
            let status = if self.lsp_clients.contains_key(&key) {
                "active"
            } else if self.lsp_spawning.contains(&key) {
                "starting"
            } else if self.lsp_manually_stopped.contains(&key) {
                "stopped"
            } else {
                "inactive"
            };
            if subcmd == "stop" && !is_running {
                continue;
            }
            out.push((binding.server.display_name.clone(), status.to_string()));
        }

        for (key, _) in &attached {
            if seen.insert(key.clone()) {
                out.push((self.lsp_display_name(&key.server_id), "active".to_string()));
            }
        }
        out
    }

    fn lsp_matches_target(id: &str, display_name: &str, target: &str) -> bool {
        id.eq_ignore_ascii_case(target) || display_name.eq_ignore_ascii_case(target)
    }

    fn teardown_lsp_servers(&mut self, keys: &[LspClientKey]) {
        for key in keys {
            self.lsp_clients.remove(key);
            self.lsp_spawning.remove(key);
            self.lsp_spawn_errors.remove(key);
            self.lsp_opened_docs.retain(|(k, _)| k != key);
            self.lsp_diagnostics.retain(|(_, k), _| k != key);
            self.lsp_document_colors.retain(|(_, k), _| k != key);
            let still_used = self
                .lsp_clients
                .keys()
                .any(|k| k.server_id == key.server_id)
                || self
                    .lsp_spawning
                    .iter()
                    .any(|k| k.server_id == key.server_id);
            if !still_used {
                self.lsp_server_display_names.remove(&key.server_id);
            }
        }
        let all_buf_ids: Vec<BufferId> = self.buffers.keys().copied().collect();
        for bid in all_buf_ids {
            self.rebuild_buffer_diagnostics(bid);
            self.rebuild_buffer_document_colors(bid);
        }
    }

    pub(crate) fn stop_lsp_for_active_buffer(&mut self, target: Option<&str>) {
        let id = self.active_buffer;
        let resolved = self.resolved_servers_for_buffer(id);
        let attached = self.clients_for_buffer(id);
        let mut keys: Vec<LspClientKey> = Vec::new();
        let mut labels: Vec<String> = Vec::new();

        for binding in &resolved {
            let s = &binding.server;
            let key = binding.key();
            let matches =
                target.is_none_or(|t| Self::lsp_matches_target(&s.id, &s.display_name, t));
            if matches
                && (self.lsp_clients.contains_key(&key) || self.lsp_spawning.contains(&key))
                && !keys.contains(&key)
            {
                keys.push(key);
                labels.push(s.display_name.clone());
            }
        }
        for (key, _) in attached {
            let label = self.lsp_display_name(&key.server_id);
            let matches =
                target.is_none_or(|t| Self::lsp_matches_target(&key.server_id, &label, t));
            if matches && !keys.contains(&key) {
                keys.push(key);
                labels.push(label);
            }
        }

        if keys.is_empty() {
            self.status_message = match target {
                Some(name) => format!("LSP: '{name}' is not running for current buffer"),
                None => "LSP: no running servers for current buffer".into(),
            };
            return;
        }
        for key in &keys {
            self.lsp_manually_stopped.insert(key.clone());
        }
        self.teardown_lsp_servers(&keys);
        self.status_message = format!("LSP stopped: {}", labels.join(", "));
    }

    pub(crate) fn start_lsp_for_active_buffer(&mut self, target: Option<&str>) {
        if !self.config.enable_lsp || !self.config.lsp.enabled {
            self.status_message = "LSP is disabled in config".into();
            return;
        }
        let id = self.active_buffer;
        self.invalidate_lsp_buffer_cache_for(id);
        let resolved = self.resolved_servers_for_buffer(id);
        let matched: Vec<BufferLspServer> = resolved
            .into_iter()
            .filter(|b| {
                target.is_none_or(|t| {
                    Self::lsp_matches_target(&b.server.id, &b.server.display_name, t)
                })
            })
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
        for binding in matched {
            let key = binding.key();
            self.lsp_manually_stopped.remove(&key);
            if self.lsp_clients.contains_key(&key) || self.lsp_spawning.contains(&key) {
                already_running.push(binding.server.display_name.clone());
            } else {
                started.push(binding.server.display_name.clone());
                self.spawn_lsp_server_for_buffer(id, binding);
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
        self.invalidate_lsp_buffer_cache_for(id);
        let resolved = self.resolved_servers_for_buffer(id);
        let active_keys: Vec<LspClientKey> = self
            .clients_for_buffer(id)
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        let mut keys: Vec<LspClientKey> = Vec::new();
        let mut restart_labels: Vec<String> = Vec::new();
        let mut matched_resolved: Vec<BufferLspServer> = Vec::new();

        for binding in resolved {
            let key = binding.key();
            let matches = target.is_none_or(|t| {
                Self::lsp_matches_target(&binding.server.id, &binding.server.display_name, t)
            });
            if matches && !keys.contains(&key) {
                keys.push(key);
                restart_labels.push(binding.server.display_name.clone());
                matched_resolved.push(binding);
            }
        }
        for key in active_keys {
            let label = self.lsp_display_name(&key.server_id);
            let matches =
                target.is_none_or(|t| Self::lsp_matches_target(&key.server_id, &label, t));
            if matches && !keys.contains(&key) {
                restart_labels.push(label);
                keys.push(key);
            }
        }
        if keys.is_empty() {
            self.status_message = match target {
                Some(name) => format!("LSP: unknown server '{name}' for current buffer"),
                None => "LSP: no servers configured for current buffer".into(),
            };
            return;
        }
        for key in &keys {
            self.lsp_manually_stopped.remove(key);
        }
        self.teardown_lsp_servers(&keys);
        if target.is_some() {
            if self.config.enable_lsp && self.config.lsp.enabled {
                for binding in matched_resolved {
                    self.spawn_lsp_server_for_buffer(id, binding);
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
