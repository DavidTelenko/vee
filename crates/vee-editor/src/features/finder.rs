use crate::editor::*;

/// Debounce interval for `FindFiles` / `LiveGrep` prompt edits so rapid typing never lags.
pub(crate) const FINDER_SEARCH_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(35);

impl Editor {
    /// Initializes `FffEngine` for `root` (including `~` and `/` with broad-root optimizations).
    pub(crate) fn init_fff_engine(
        root: &Path,
    ) -> (Option<std::sync::Arc<FffEngine>>, Option<String>) {
        let db_dir = crate::config::data_dir().map(|d| d.join("fff-db"));
        match FffEngine::new(root, db_dir.as_deref()) {
            Ok(engine) => (Some(std::sync::Arc::new(engine)), None),
            Err(err) => (
                None,
                Some(format!("Finder unavailable for {}: {err}", root.display())),
            ),
        }
    }

    /// Closes the active finder session and purges its temporary prompt/results/preview buffers.
    pub(crate) fn close_finder(&mut self) -> Option<FinderSession> {
        let session = self.finder.take()?;
        self.overlay = None;
        self.purge_buffer_metadata(session.prompt_buf);
        self.purge_buffer_metadata(session.results_buf);
        self.purge_buffer_metadata(session.preview_buf);
        Some(session)
    }

    /// Sends all matching Finder results into the quickfix list (`<C-q>` by default).
    /// For `FindFiles` and `LiveGrep`, re-queries `fff` exhaustively so all matches are
    /// added rather than only the interactive preview page.
    pub fn finder_send_to_quickfix(&mut self) {
        const QUICKFIX_MAX_RESULTS: usize = 10_000;
        let query = self
            .finder
            .as_ref()
            .and_then(|s| self.buffers.get(&s.prompt_buf))
            .map(|b| b.text())
            .unwrap_or_default();
        let current_file = self.buffers[&self.active_buffer]
            .kind
            .file_path()
            .map(|p| p.to_string_lossy().into_owned());

        let Some(session) = self.close_finder() else {
            return;
        };

        let items = match session.kind {
            PickerKind::FindFiles => {
                if let Some(fff) = &self.fff {
                    fff.find_files_all(&query, current_file.as_deref(), QUICKFIX_MAX_RESULTS)
                } else {
                    session.filtered
                }
            }
            PickerKind::LiveGrep => {
                if let Some(fff) = &self.fff {
                    fff.live_grep_all(&query, session.grep_mode, QUICKFIX_MAX_RESULTS)
                        .0
                } else {
                    session.filtered
                }
            }
            _ => session.filtered,
        };

        if items.is_empty() {
            self.status_message = "Quickfix: no finder results to add".into();
            return;
        }

        let mut file_cache: HashMap<PathBuf, Vec<String>> = HashMap::new();
        let mut entries = Vec::with_capacity(items.len());

        for item in items {
            let line_idx = item.line.unwrap_or(0);
            let col = item.col;
            let buf_info = item.buffer_id.and_then(|bid| {
                self.buffers.get(&bid).map(|b| {
                    let path = b.kind.file_path().map(PathBuf::from);
                    let immutable = b.readonly || b.kind.is_special();
                    let name = b.kind.display_name();
                    let line_text = if line_idx < b.rope.len_lines() {
                        Some(
                            b.rope
                                .line(line_idx)
                                .to_string()
                                .trim_end_matches(['\r', '\n'])
                                .to_string(),
                        )
                    } else {
                        None
                    };
                    (path, immutable, name, line_text)
                })
            });

            let path = item
                .path
                .clone()
                .or_else(|| buf_info.as_ref().and_then(|(p, _, _, _)| p.clone()));
            let immutable = match &buf_info {
                Some((_, imm, _, _)) => *imm,
                None => path.is_none(),
            };
            let display_path = item
                .relative_path
                .clone()
                .or_else(|| {
                    path.as_ref()
                        .map(|p| shorten_display_path(p, &self.workspace_root))
                })
                .or_else(|| buf_info.as_ref().map(|(_, _, n, _)| n.clone()))
                .unwrap_or_default();

            let text = if let Some(lc) = item.line_content {
                lc
            } else if let Some((_, _, _, Some(bt))) = buf_info {
                bt
            } else if let Some(ref p) = path {
                let lines = file_cache.entry(p.clone()).or_insert_with(|| {
                    std::fs::read_to_string(p)
                        .map(|s| s.lines().map(ToString::to_string).collect())
                        .unwrap_or_default()
                });
                lines
                    .get(line_idx)
                    .cloned()
                    .unwrap_or_else(|| item.display.clone())
            } else {
                item.display.clone()
            };

            entries.push(QuickfixEntry {
                id: 0,
                path,
                buffer_id: item.buffer_id,
                line: line_idx,
                col,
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
        if self.quickfix.is_editable() {
            self.status_message = format!("Quickfix: added {count} entries");
        } else {
            self.status_message = format!("Quickfix: added {count} entries (read-only)");
        }
    }

    /// Opens the Telescope-style built-in finder overlay backed by unified buffers.
    pub fn open_finder(&mut self, kind: PickerKind) {
        self.open_finder_with_query(kind, "");
    }

    pub fn open_finder_with_query(&mut self, kind: PickerKind, initial_query: &str) {
        if matches!(kind, PickerKind::FindFiles | PickerKind::LiveGrep)
            && self.fff.is_none()
            && let Some(msg) = self.fff_init_error.clone()
        {
            self.status_message = msg.clone();
            self.upsert_notification(
                Some("finder-root-refusal".to_string()),
                "Finder",
                msg,
                NotificationLevel::Error,
                Some(std::time::Duration::from_secs(6)),
            );
            return;
        }
        let zoxide_items = if kind == PickerKind::Zoxide {
            let Some(ref zoxide_bin) = self.zoxide_bin else {
                let msg = "Zoxide is not installed or not found on PATH".to_string();
                self.status_message = msg.clone();
                self.upsert_notification(
                    Some("zoxide-missing".to_string()),
                    "Zoxide",
                    msg,
                    NotificationLevel::Error,
                    Some(std::time::Duration::from_secs(4)),
                );
                return;
            };
            match query_zoxide_entries(zoxide_bin) {
                Ok(entries) if entries.is_empty() => {
                    let msg = "Zoxide: no directories found".to_string();
                    self.status_message = msg.clone();
                    self.upsert_notification(
                        Some("zoxide-empty".to_string()),
                        "Zoxide",
                        msg,
                        NotificationLevel::Info,
                        Some(std::time::Duration::from_secs(3)),
                    );
                    return;
                }
                Ok(entries) => Some(zoxide_entries_to_picker_items(&entries)),
                Err(err) => {
                    let msg = format!("Zoxide error: {err}");
                    self.status_message = msg.clone();
                    self.upsert_notification(
                        Some("zoxide-error".to_string()),
                        "Zoxide",
                        msg,
                        NotificationLevel::Error,
                        Some(std::time::Duration::from_secs(5)),
                    );
                    return;
                }
            }
        } else {
            None
        };
        self.close_finder();

        let prompt_cursor = initial_query.chars().count();
        let prompt_buf = self.create_buffer(BufferKind::FinderPrompt, initial_query);
        if let Some(b) = self.buffers.get_mut(&prompt_buf) {
            b.cursors = CursorSet::single(Cursor::point(prompt_cursor));
        }
        let results_buf = self.create_buffer(BufferKind::FinderResults, "");
        let preview_buf = self.create_buffer(BufferKind::FinderPreview, "");

        let all_items = match kind {
            PickerKind::Buffers => self
                .buffer_order
                .iter()
                .filter_map(|id| {
                    let b = self.buffers.get(id)?;
                    if matches!(
                        b.kind,
                        BufferKind::FinderPrompt
                            | BufferKind::FinderResults
                            | BufferKind::FinderPreview
                    ) {
                        return None;
                    }
                    let display = match &b.kind {
                        BufferKind::File(p) | BufferKind::Image(p) => p
                            .strip_prefix(&self.workspace_root)
                            .unwrap_or(p)
                            .to_string_lossy()
                            .replace('\\', "/"),
                        _ => b.kind.display_name(),
                    };
                    Some(PickerItem {
                        display,
                        path: b.kind.disk_path().map(PathBuf::from),
                        relative_path: None,
                        line: Some(b.cursor_line_col(b.cursors.primary().head).0),
                        col: None,
                        line_content: None,
                        match_ranges: Vec::new(),
                        buffer_id: Some(*id),
                        preview_override: None,
                        git_status: None,
                        frecency: None,
                        is_binary: false,
                    })
                })
                .collect(),
            PickerKind::Diagnostics | PickerKind::Errors => {
                let errors_only = kind == PickerKind::Errors;
                let mut items = Vec::new();
                for b in self.buffers.values() {
                    for d in &b.diagnostics {
                        if errors_only && d.severity != DiagnosticSeverity::Error {
                            continue;
                        }
                        items.push(PickerItem {
                            display: format!(
                                "{}:{}: {:?}: {}",
                                b.kind.display_name(),
                                d.line + 1,
                                d.severity,
                                d.message
                            ),
                            path: b.kind.file_path().map(PathBuf::from),
                            relative_path: None,
                            line: Some(d.line),
                            col: Some(d.col),
                            line_content: None,
                            match_ranges: Vec::new(),
                            buffer_id: Some(b.id),
                            preview_override: None,
                            git_status: None,
                            frecency: None,
                            is_binary: false,
                        });
                    }
                }
                items
            }
            PickerKind::CurrentBuffer => {
                let active_id = self.active_buffer;
                let show_ln = self.config.finder.show_line_numbers;
                let buf = self.active();
                let path = buf.kind.file_path().map(PathBuf::from);
                buf.text()
                    .lines()
                    .enumerate()
                    .map(|(idx, line)| PickerItem {
                        display: if show_ln {
                            format!("{:>4}: {}", idx + 1, line)
                        } else {
                            line.to_string()
                        },
                        path: path.clone(),
                        relative_path: None,
                        line: Some(idx),
                        col: Some(0),
                        line_content: None,
                        match_ranges: Vec::new(),
                        buffer_id: Some(active_id),
                        preview_override: None,
                        git_status: None,
                        frecency: None,
                        is_binary: false,
                    })
                    .collect()
            }
            PickerKind::GitCommits => {
                if let Some(root) = &self.git_root {
                    vee_git::run_git(root, &["log", "--oneline", "-n", "100"])
                        .unwrap_or_default()
                        .lines()
                        .map(|l| {
                            let hash = l.split_whitespace().next().unwrap_or("").to_string();
                            let show = vee_git::run_git(root, &["show", "--stat", &hash])
                                .unwrap_or_default();
                            PickerItem {
                                display: l.to_string(),
                                path: None,
                                relative_path: None,
                                line: None,
                                col: None,
                                line_content: None,
                                match_ranges: Vec::new(),
                                buffer_id: None,
                                preview_override: Some(show.lines().map(String::from).collect()),
                                git_status: None,
                                frecency: None,
                                is_binary: false,
                            }
                        })
                        .collect()
                } else {
                    Vec::new()
                }
            }
            PickerKind::TreeSitter => {
                if let Some(specs) = &self.ts_catalog {
                    self.build_treesitter_picker_items(specs)
                } else {
                    Vec::new()
                }
            }
            PickerKind::Spell => {
                if let Some(specs) = &self.spell_catalog {
                    self.build_spell_picker_items(specs)
                } else {
                    Vec::new()
                }
            }
            PickerKind::Zoxide => zoxide_items.unwrap_or_default(),
            _ => Vec::new(),
        };

        self.finder = Some(FinderSession {
            kind,
            prompt_buf,
            prompt_cursor,
            results_buf,
            preview_buf,
            all_items,
            filtered: Vec::new(),
            selected: 0,
            grep_mode: FinderGrepMode::Plain,
            grep_regex_error: None,
            preview_cache: HashMap::new(),
            preview_syntax_states: HashMap::new(),
            pending_location: None,
            search_debounce_deadline: None,
            search_generation: 0,
            search_in_flight: false,
            search_rx: None,
        });
        self.update_finder_results();
    }

    /// Loads or fetches the cached preview + syntax highlights for the currently selected finder item.
    pub(crate) fn resolve_selected_preview(
        session: &mut FinderSession,
        syntax_registry: &SyntaxRegistry,
    ) -> CachedPreviewData {
        let Some(item) = session.filtered.get(session.selected) else {
            return ("Preview".to_string(), Vec::new(), None, None, Vec::new());
        };
        let key: PreviewCacheKey = (item.path.clone(), item.line, item.display.clone());
        if let Some(cached) = session.preview_cache.get(&key) {
            return cached.clone();
        }
        let data = load_preview_data(item, 50);
        let preview_text = data.lines.join("\n");
        // Skip Tree-sitter highlighting for binary/non-file previews or oversized text payloads.
        let highlights = if data.start_line.is_some()
            && preview_text.len() <= 64 * 1024
            && let Some(path) = &item.path
            && let Some(lang) = vee_core::buffer::detect_language_from_path(path)
        {
            let rope = ropey::Rope::from_str(&preview_text);
            let state = match session.preview_syntax_states.entry(lang.to_string()) {
                std::collections::hash_map::Entry::Occupied(e) => Some(e.into_mut()),
                std::collections::hash_map::Entry::Vacant(e) => {
                    SyntaxState::new(lang, syntax_registry)
                        .ok()
                        .map(|st| e.insert(st))
                }
            };
            if let Some(st) = state {
                st.parse_full(&rope);
                st.highlights_in_range(&rope, syntax_registry, 0..rope.len_bytes())
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };
        let tuple = (
            data.title,
            data.lines,
            data.start_line,
            data.highlight_line,
            highlights,
        );
        if session.preview_cache.len() >= 64 {
            session.preview_cache.clear();
        }
        session.preview_cache.insert(key, tuple.clone());
        tuple
    }

    /// Fast path for finder cursor movement (`Up`/`Down`/`Ctrl-n`/`Ctrl-p`/`Ctrl-j`/`Ctrl-k`):
    /// skips re-running fuzzy search / grep and updates `Overlay::Finder` in place.
    pub fn update_finder_selection(&mut self) {
        let Some(session) = &mut self.finder else {
            return;
        };
        if session.selected >= session.filtered.len() {
            session.selected = session.filtered.len().saturating_sub(1);
        }
        let selected = session.selected;
        let preview_id = session.preview_buf;
        let (preview_title, preview_lines, preview_start_line, preview_hl, preview_highlights) =
            Self::resolve_selected_preview(session, &self.syntax_registry);

        if let Some(pb) = self.buffers.get_mut(&preview_id) {
            pb.set_virtual_content(&preview_lines.join("\n"));
            pb.highlights = preview_highlights.clone();
        }

        if let Some(Overlay::Finder {
            selected: ov_selected,
            preview_title: ov_title,
            preview_lines: ov_lines,
            preview_start_line: ov_start,
            preview_highlight_line: ov_hl,
            preview_highlights: ov_highlights,
            ..
        }) = &mut self.overlay
        {
            *ov_selected = selected;
            *ov_title = preview_title;
            *ov_lines = preview_lines;
            *ov_start = preview_start_line;
            *ov_hl = preview_hl;
            *ov_highlights = preview_highlights;
        } else {
            self.update_finder_results();
        }
    }

    /// Batch-highlights live grep match lines grouped by detected language using
    /// cached Tree-sitter `SyntaxState`s so each language is parsed at most once.
    pub(crate) fn highlight_grep_items(
        items: &[PickerItem],
        syntax_states: &mut HashMap<String, SyntaxState>,
        syntax_registry: &SyntaxRegistry,
    ) -> Vec<Vec<HighlightSpan>> {
        let mut per_item: Vec<Vec<HighlightSpan>> = vec![Vec::new(); items.len()];
        let mut by_lang: HashMap<&'static str, Vec<usize>> = HashMap::new();
        for (idx, item) in items.iter().enumerate() {
            if item.line_content.is_some()
                && let Some(path) = &item.path
                && let Some(lang) = vee_core::buffer::detect_language_from_path(path)
            {
                by_lang.entry(lang).or_default().push(idx);
            }
        }
        for (lang, indices) in by_lang {
            let mut combined = String::new();
            let mut ranges: Vec<(usize, usize, usize)> = Vec::with_capacity(indices.len());
            for &idx in &indices {
                let Some(line) = items[idx].line_content.as_deref() else {
                    continue;
                };
                // Skip giant minified lines and cap total bytes parsed per language to keep grep snappy.
                if line.len() > 1024 || combined.len() + line.len() > 32 * 1024 {
                    continue;
                }
                if !combined.is_empty() {
                    combined.push('\n');
                }
                let start = combined.len();
                combined.push_str(line);
                let end = combined.len();
                ranges.push((idx, start, end));
            }
            if combined.is_empty() {
                continue;
            }
            let rope = ropey::Rope::from_str(&combined);
            let state = match syntax_states.entry(lang.to_string()) {
                std::collections::hash_map::Entry::Occupied(e) => Some(e.into_mut()),
                std::collections::hash_map::Entry::Vacant(e) => {
                    SyntaxState::new(lang, syntax_registry)
                        .ok()
                        .map(|st| e.insert(st))
                }
            };
            let Some(st) = state else {
                continue;
            };
            st.parse_full(&rope);
            let spans = st.highlights_in_range(&rope, syntax_registry, 0..rope.len_bytes());
            let mut span_idx = 0usize;
            for (item_idx, line_start, line_end) in ranges {
                while span_idx < spans.len() && spans[span_idx].end_byte <= line_start {
                    span_idx += 1;
                }
                let mut k = span_idx;
                while k < spans.len() && spans[k].start_byte < line_end {
                    let sp = &spans[k];
                    let s = sp.start_byte.max(line_start) - line_start;
                    let e = sp.end_byte.min(line_end) - line_start;
                    if s < e {
                        per_item[item_idx].push(HighlightSpan {
                            start_byte: s,
                            end_byte: e,
                            capture: sp.capture.clone(),
                        });
                    }
                    k += 1;
                }
            }
        }
        per_item
    }

    pub fn update_finder_results(&mut self) {
        let Some(session) = &mut self.finder else {
            return;
        };
        // Cancel any pending debounced or in-flight background search.
        session.search_debounce_deadline = None;
        session.search_in_flight = false;
        session.search_rx = None;
        session.search_generation = session.search_generation.wrapping_add(1);

        let query = self.buffers[&session.prompt_buf].text();
        let current_file = self.buffers[&self.active_buffer]
            .kind
            .file_path()
            .map(|p| p.to_string_lossy().into_owned());

        session.filtered = match session.kind {
            PickerKind::FindFiles => {
                if let Some(fff) = &self.fff {
                    fff.find_files(&query, current_file.as_deref(), 100)
                } else {
                    Vec::new()
                }
            }
            PickerKind::LiveGrep => {
                if let Some(fff) = &self.fff {
                    let (items, regex_err) =
                        fff.live_grep_with_mode(&query, session.grep_mode, 200);
                    session.grep_regex_error = regex_err;
                    items
                } else {
                    session.grep_regex_error = None;
                    Vec::new()
                }
            }
            PickerKind::Zoxide => filter_zoxide_items(&session.all_items, &query),
            _ => filter_items(&session.all_items, &query),
        };

        self.apply_finder_results();
    }

    /// Syncs `session.filtered` into `results_buf`, `preview_buf`, and `Overlay::Finder`.
    pub(crate) fn apply_finder_results(&mut self) {
        let Some(session) = &mut self.finder else {
            return;
        };
        let query = self.buffers[&session.prompt_buf].text();

        if session.selected >= session.filtered.len() {
            session.selected = session.filtered.len().saturating_sub(1);
        }

        // Sync results & preview buffers ("Everything is a buffer")
        let results_text = session
            .filtered
            .iter()
            .map(|i| i.display.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let results_id = session.results_buf;
        let preview_id = session.preview_buf;
        let (preview_title, preview_lines, preview_start_line, preview_hl, preview_highlights) =
            Self::resolve_selected_preview(session, &self.syntax_registry);
        let preview_text = preview_lines.join("\n");

        let scan_progress = if matches!(session.kind, PickerKind::FindFiles | PickerKind::LiveGrep)
        {
            self.fff.as_ref().map(|f| f.scan_progress())
        } else {
            None
        };
        let is_live_grep = session.kind == PickerKind::LiveGrep;
        let (title, prompt_hint) = if is_live_grep {
            let t = if let Some(err) = &session.grep_regex_error {
                format!("Grep [fallback: {}]", err)
            } else if let Some((true, count)) = scan_progress {
                format!("Grep (scanning {count} files...)")
            } else {
                "Grep".to_string()
            };
            let hint = format!("<S-Tab> {}", session.grep_mode.label());
            (t, Some(hint))
        } else if let Some((true, count)) = scan_progress {
            (
                format!("{} (scanning {count} files...)", session.kind.title()),
                None,
            )
        } else {
            (session.kind.title().to_string(), None)
        };
        let grep_highlights = if is_live_grep {
            Self::highlight_grep_items(
                &session.filtered,
                &mut session.preview_syntax_states,
                &self.syntax_registry,
            )
        } else {
            Vec::new()
        };
        let show_finder_ln = self.config.finder.show_line_numbers;
        let is_buffers = matches!(session.kind, PickerKind::Buffers);
        let is_zoxide = matches!(session.kind, PickerKind::Zoxide);
        let results_display: Vec<vee_ui::FinderResultItem> = session
            .filtered
            .iter()
            .enumerate()
            .map(|(idx, i)| {
                let grep = if is_live_grep {
                    i.line_content.as_ref().map(|lc| vee_ui::GrepResultInfo {
                        relative_path: i.relative_path.clone().unwrap_or_else(|| i.display.clone()),
                        line_number: i.line.unwrap_or(0) + 1,
                        col_number: i.col.unwrap_or(0) + 1,
                        line_content: lc.clone(),
                        match_ranges: i.match_ranges.clone(),
                        highlights: grep_highlights.get(idx).cloned().unwrap_or_default(),
                    })
                } else {
                    None
                };
                let display = if !show_finder_ln && is_live_grep {
                    if let Some(line) = i.line {
                        let needle = format!(":{}: ", line + 1);
                        i.display.replacen(&needle, ": ", 1)
                    } else {
                        i.display.clone()
                    }
                } else {
                    i.display.clone()
                };
                let item_path = i.path.as_ref().map(|p| {
                    let s = p.to_string_lossy().into_owned();
                    if is_zoxide && !s.ends_with('/') && !s.ends_with('\\') {
                        format!("{s}/")
                    } else {
                        s
                    }
                });
                vee_ui::FinderResultItem {
                    display,
                    path: item_path,
                    git_status: i.git_status.clone(),
                    frecency: i.frecency,
                    grep,
                    buffer_number: if is_buffers {
                        i.buffer_id.map(|id| id.0)
                    } else {
                        None
                    },
                }
            })
            .collect();
        let selected = session.selected;
        let prompt_cursor = session.prompt_cursor;

        if let Some(rb) = self.buffers.get_mut(&results_id) {
            rb.set_virtual_content(&results_text);
        }
        if let Some(pb) = self.buffers.get_mut(&preview_id) {
            pb.set_virtual_content(&preview_text);
            pb.highlights = preview_highlights.clone();
        }

        let mut layout = self.config.finder.to_layout();
        layout.nerd_font = self.config.nerd_font;

        self.overlay = Some(Overlay::Finder {
            title,
            prompt: query,
            prompt_cursor,
            prompt_hint,
            results: results_display,
            selected,
            preview_title,
            preview_lines,
            preview_start_line,
            preview_highlight_line: preview_hl,
            preview_highlights,
            layout,
        });
    }

    /// Updates the finder prompt immediately without running a blocking search, then
    /// schedules a debounced background search for `FindFiles` / `LiveGrep` (or filters
    /// synchronously for small in-memory pickers).
    pub(crate) fn schedule_finder_search(&mut self) {
        let Some(session) = &mut self.finder else {
            return;
        };
        if !matches!(session.kind, PickerKind::FindFiles | PickerKind::LiveGrep) {
            self.update_finder_results();
            return;
        }
        let query = self.buffers[&session.prompt_buf].text();
        let cursor = session.prompt_cursor;
        session.search_generation = session.search_generation.wrapping_add(1);
        session.search_debounce_deadline = Some(std::time::Instant::now() + FINDER_SEARCH_DEBOUNCE);
        if let Some(Overlay::Finder {
            prompt,
            prompt_cursor,
            ..
        }) = &mut self.overlay
        {
            *prompt = query;
            *prompt_cursor = cursor;
        } else {
            self.apply_finder_results();
        }
    }

    /// Syncs `session.prompt_cursor` to `prompt_buf` and `Overlay::Finder` without re-searching.
    pub(crate) fn sync_finder_prompt_cursor(&mut self) {
        let Some(session) = &self.finder else {
            return;
        };
        let cursor = session.prompt_cursor;
        let pid = session.prompt_buf;
        if let Some(b) = self.buffers.get_mut(&pid) {
            b.cursors = CursorSet::single(Cursor::point(cursor.min(b.rope.len_chars())));
        }
        if let Some(Overlay::Finder { prompt_cursor, .. }) = &mut self.overlay {
            *prompt_cursor = cursor;
        }
    }

    /// Dispatches due debounced `FindFiles` / `LiveGrep` searches on a background thread
    /// and applies completed non-stale results to the overlay.
    /// Returns `true` if visible finder state changed.
    pub fn poll_finder_search(&mut self) -> bool {
        let Some(session) = &mut self.finder else {
            return false;
        };
        if !matches!(session.kind, PickerKind::FindFiles | PickerKind::LiveGrep) {
            return false;
        }

        let mut changed = false;

        // 1. Apply any completed background search result matching the current generation.
        let mut received = None;
        let mut disconnected = false;
        if let Some(rx) = &session.search_rx {
            match rx.try_recv() {
                Ok(res) => received = Some(res),
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => disconnected = true,
            }
        }
        if disconnected {
            session.search_rx = None;
            session.search_in_flight = false;
        }
        if let Some(res) = received {
            session.search_rx = None;
            session.search_in_flight = false;
            if res.generation == session.search_generation {
                session.filtered = res.items;
                session.grep_regex_error = res.grep_regex_error;
                self.apply_finder_results();
                changed = true;
            }
        }

        // 2. Dispatch a new background search once the debounce deadline has elapsed.
        let Some(session) = &mut self.finder else {
            return changed;
        };
        let due = session
            .search_debounce_deadline
            .is_some_and(|d| std::time::Instant::now() >= d);
        if !due {
            return changed;
        }
        session.search_debounce_deadline = None;
        let Some(fff) = self.fff.as_ref().map(std::sync::Arc::clone) else {
            session.filtered.clear();
            session.grep_regex_error = None;
            self.apply_finder_results();
            return true;
        };

        let generation = session.search_generation;
        let kind = session.kind;
        let grep_mode = session.grep_mode;
        let query = self.buffers[&session.prompt_buf].text();
        let current_file = self.buffers[&self.active_buffer]
            .kind
            .file_path()
            .map(|p| p.to_string_lossy().into_owned());
        let (tx, rx) = std::sync::mpsc::channel();
        session.search_in_flight = true;
        session.search_rx = Some(rx);

        std::thread::spawn(move || {
            let (items, grep_regex_error) = match kind {
                PickerKind::FindFiles => {
                    (fff.find_files(&query, current_file.as_deref(), 100), None)
                }
                PickerKind::LiveGrep => fff.live_grep_with_mode(&query, grep_mode, 200),
                _ => (Vec::new(), None),
            };
            let _ = tx.send(FinderSearchResult {
                generation,
                items,
                grep_regex_error,
            });
        });
        changed
    }

    /// Refreshes an open `FindFiles`/`LiveGrep` finder while `fff-search` is scanning a large
    /// directory and once immediately upon scan completion.
    pub(crate) fn poll_fff_scan_progress(&mut self) -> bool {
        let finder_uses_fff = self
            .finder
            .as_ref()
            .is_some_and(|s| matches!(s.kind, PickerKind::FindFiles | PickerKind::LiveGrep));
        let Some(fff) = &self.fff else {
            self.fff_was_scanning = false;
            return false;
        };
        let (is_scanning, _) = fff.scan_progress();
        if !finder_uses_fff {
            self.fff_was_scanning = is_scanning;
            return false;
        }
        let now = std::time::Instant::now();
        let finished = self.fff_was_scanning && !is_scanning;
        let throttled_tick =
            is_scanning && now.duration_since(self.fff_last_scan_refresh).as_millis() >= 120;
        self.fff_was_scanning = is_scanning;
        if (finished || throttled_tick)
            && self
                .finder
                .as_ref()
                .is_some_and(|s| s.search_debounce_deadline.is_none() && !s.search_in_flight)
        {
            self.fff_last_scan_refresh = now;
            if let Some(s) = &mut self.finder {
                s.search_debounce_deadline = Some(now);
            }
            return true;
        }
        false
    }

    pub(crate) async fn handle_finder_key(&mut self, key: KeyEvent) {
        let combo = KeyCombo::from_event(key);
        let finder_layers = [&self.keymaps.finder, &self.default_keymaps.finder];
        if let LookupResult::Matched(action) = KeyTrie::lookup_layered(&finder_layers, &[combo]) {
            self.execute_key_action(action).await;
            return;
        }
        match (key.modifiers, key.code) {
            (_, KeyCode::Esc)
            | (KeyModifiers::CONTROL, KeyCode::Char('c'))
            | (KeyModifiers::CONTROL, KeyCode::Char('o'))
            | (KeyModifiers::ALT, KeyCode::Char('o')) => {
                self.close_finder();
            }
            // `<S-Tab>` (and `<A-r>`) cycles grep mode: plain -> regex -> fuzzy (fff.nvim `cycle_grep_modes`)
            (_, KeyCode::BackTab) | (KeyModifiers::ALT, KeyCode::Char('r')) => {
                if let Some(s) = &mut self.finder
                    && s.kind == PickerKind::LiveGrep
                {
                    s.grep_mode = s.grep_mode.cycle();
                    self.update_finder_results();
                }
            }
            (KeyModifiers::CONTROL, KeyCode::Char('n'))
            | (KeyModifiers::CONTROL, KeyCode::Char('j'))
            | (KeyModifiers::ALT, KeyCode::Char('j'))
            | (_, KeyCode::Down) => {
                let bottom_to_top = vee_ui::ResultsOrder::parse(&self.config.finder.results_order)
                    == vee_ui::ResultsOrder::BottomToTop;
                if let Some(s) = &mut self.finder
                    && !s.filtered.is_empty()
                {
                    if bottom_to_top {
                        s.selected = if s.selected == 0 {
                            s.filtered.len() - 1
                        } else {
                            s.selected - 1
                        };
                    } else {
                        s.selected = (s.selected + 1) % s.filtered.len();
                    }
                }
                self.update_finder_selection();
            }
            (KeyModifiers::CONTROL, KeyCode::Char('p'))
            | (KeyModifiers::CONTROL, KeyCode::Char('k'))
            | (KeyModifiers::ALT, KeyCode::Char('k'))
            | (_, KeyCode::Up) => {
                let bottom_to_top = vee_ui::ResultsOrder::parse(&self.config.finder.results_order)
                    == vee_ui::ResultsOrder::BottomToTop;
                if let Some(s) = &mut self.finder
                    && !s.filtered.is_empty()
                {
                    if bottom_to_top {
                        s.selected = (s.selected + 1) % s.filtered.len();
                    } else {
                        s.selected = if s.selected == 0 {
                            s.filtered.len() - 1
                        } else {
                            s.selected - 1
                        };
                    }
                }
                self.update_finder_selection();
            }
            (KeyModifiers::CONTROL, KeyCode::Char('d' | 'D'))
                if self.finder.as_ref().is_some_and(|s| {
                    matches!(s.kind, PickerKind::TreeSitter | PickerKind::Spell)
                }) =>
            {
                if let Some(s) = &self.finder
                    && s.kind == PickerKind::TreeSitter
                    && let Some(item) = s.filtered.get(s.selected).cloned()
                    && let Some(lang) = item.relative_path
                {
                    self.uninstall_treesitter_language(&lang);
                    if let Some(specs) = self.ts_catalog.clone() {
                        let refreshed = self.build_treesitter_picker_items(&specs);
                        if let Some(sess) = &mut self.finder {
                            sess.all_items = refreshed;
                        }
                        self.update_finder_results();
                    }
                } else if let Some(s) = &self.finder
                    && s.kind == PickerKind::Spell
                    && let Some(item) = s.filtered.get(s.selected).cloned()
                    && let Some(dict) = item.relative_path
                {
                    self.uninstall_spell_dictionary(&dict);
                    if let Some(specs) = self.spell_catalog.clone() {
                        let refreshed = self.build_spell_picker_items(&specs);
                        if let Some(sess) = &mut self.finder {
                            sess.all_items = refreshed;
                        }
                        self.update_finder_results();
                    }
                }
            }
            (_, KeyCode::Enter) => {
                if self
                    .finder
                    .as_ref()
                    .is_some_and(|s| s.search_debounce_deadline.is_some() || s.search_in_flight)
                {
                    self.update_finder_results();
                }
                let picker_kind = self.finder.as_ref().map(|s| s.kind);
                let pending_location = self.finder.as_ref().and_then(|s| s.pending_location);
                let chosen = self
                    .finder
                    .as_ref()
                    .and_then(|s| s.filtered.get(s.selected).cloned());
                self.close_finder();
                if let Some(item) = chosen {
                    if picker_kind == Some(PickerKind::TreeSitter) {
                        if let Some(lang) = item.relative_path {
                            self.install_treesitter_language(&lang);
                        }
                    } else if picker_kind == Some(PickerKind::Spell) {
                        if let Some(dict) = item.relative_path {
                            if self.spell_picker_uninstall_mode {
                                self.uninstall_spell_dictionary(&dict);
                            } else {
                                self.install_spell_dictionary(&dict);
                            }
                        }
                    } else if picker_kind == Some(PickerKind::Zoxide) {
                        if let Some(path) = item.path {
                            self.change_working_directory_with_source(path, "zoxide-cd", "Zoxide");
                        }
                    } else {
                        self.record_current_jump();
                        if let Some(buf_id) = item.buffer_id {
                            self.switch_buffer(buf_id);
                        } else if let Some(path) = item.path {
                            let _ = self.open_path(&path).await;
                        }
                        if let Some(line) = item.line {
                            self.jump_to_line_col(line, item.col);
                        } else if let Some((line, col)) = pending_location {
                            self.jump_to_line_col(line, col);
                        }
                    }
                }
            }
            _ => {
                let outcome = if let Some(s) = &mut self.finder {
                    let pid = s.prompt_buf;
                    let allow_ctrl_d =
                        !matches!(s.kind, PickerKind::TreeSitter | PickerKind::Spell);
                    if let Some(b) = self.buffers.get_mut(&pid) {
                        let mut t = b.text();
                        let mut edit = LineInputMut {
                            text: &mut t,
                            cursor: &mut s.prompt_cursor,
                        };
                        let outcome = edit.handle_key(
                            key,
                            LineEditKeyOptions {
                                allow_ctrl_k_kill: false,
                                allow_ctrl_d_delete_word: allow_ctrl_d,
                            },
                        );
                        if outcome == LineEditOutcome::Edited {
                            b.set_virtual_content(&t);
                            b.cursors = CursorSet::single(Cursor::point(
                                s.prompt_cursor.min(b.rope.len_chars()),
                            ));
                        }
                        outcome
                    } else {
                        LineEditOutcome::Unhandled
                    }
                } else {
                    LineEditOutcome::Unhandled
                };
                match outcome {
                    LineEditOutcome::Edited => self.schedule_finder_search(),
                    LineEditOutcome::Moved => self.sync_finder_prompt_cursor(),
                    LineEditOutcome::BackspaceOnEmpty | LineEditOutcome::Unhandled => {}
                }
            }
        }
    }

    /// Inserts a pasted string atomically at the finder prompt cursor and updates results once.
    pub(crate) fn finder_paste(&mut self, text: &str) {
        let sanitized = sanitize_single_line_paste(text);
        if sanitized.is_empty() {
            return;
        }
        if let Some(s) = &mut self.finder {
            let pid = s.prompt_buf;
            if let Some(b) = self.buffers.get_mut(&pid) {
                let mut t = b.text();
                let mut edit = LineInputMut {
                    text: &mut t,
                    cursor: &mut s.prompt_cursor,
                };
                edit.insert_str(&sanitized);
                b.set_virtual_content(&t);
                b.cursors =
                    CursorSet::single(Cursor::point(s.prompt_cursor.min(b.rope.len_chars())));
            }
        }
        self.schedule_finder_search();
    }
}

/// Normalizes pasted text for single-line prompts (finder, command line, search):
/// strips trailing newlines and collapses internal line breaks to a single space.
pub(crate) fn sanitize_single_line_paste(text: &str) -> String {
    let trimmed = text.trim_end_matches(['\r', '\n']);
    let mut out = String::with_capacity(trimmed.len());
    let mut prev_nl = false;
    for ch in trimmed.chars() {
        if ch == '\r' || ch == '\n' {
            if !prev_nl {
                out.push(' ');
                prev_nl = true;
            }
        } else {
            out.push(ch);
            prev_nl = false;
        }
    }
    out
}
