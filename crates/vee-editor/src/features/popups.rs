use crate::editor::*;

impl Editor {
    /// Opens a floating "on cursor" popup backed by a real readonly `Buffer`.
    pub(crate) fn open_cursor_popup(
        &mut self,
        kind: CursorPopupKind,
        title: String,
        text: String,
        highlights: Vec<HighlightSpan>,
    ) {
        tracing::info!(
            target: "vee_editor::popup",
            kind = ?kind,
            title = %title,
            "{text}"
        );
        self.dismiss_cursor_popup();
        let parent_buffer = self.active_buffer;
        let parent_cursor = self.active().cursors.primary().head;
        let buf_id = self.create_buffer(BufferKind::Scratch(title.clone()), &text);
        if let Some(b) = self.buffers.get_mut(&buf_id) {
            b.readonly = true;
            b.highlights = highlights;
            b.cursors = CursorSet::single(Cursor::point(0));
            b.scroll_line = 0;
            b.scroll_sub_row = 0;
            b.scroll_col = 0;
        }
        self.cursor_popup = Some(CursorPopupState {
            kind,
            title,
            buffer_id: buf_id,
            parent_buffer,
            parent_cursor,
            focused: false,
            border: BorderStyle::Rounded,
        });
    }

    pub(crate) fn open_code_action_menu(
        &mut self,
        title: String,
        items: Vec<(LspClientKey, vee_lsp::CodeActionItem)>,
    ) {
        self.code_action_menu = Some(CodeActionMenuState {
            title,
            items,
            selected: 0,
        });
        self.sync_code_action_overlay();
    }

    pub(crate) fn sync_code_action_overlay(&mut self) {
        let Some(menu) = &self.code_action_menu else {
            return;
        };
        let distinct_servers: std::collections::HashSet<&str> = menu
            .items
            .iter()
            .map(|(k, _)| k.server_id.as_str())
            .collect();
        let show_server = distinct_servers.len() > 1;
        let max_visible = (self.last_surface_size.1 as usize).saturating_sub(8).max(6);
        let total = menu.items.len();
        let scroll = if total > max_visible {
            let half = max_visible / 2;
            menu.selected
                .saturating_sub(half)
                .min(total.saturating_sub(max_visible))
        } else {
            0
        };
        let end = (scroll + max_visible).min(total);

        let mut lines = Vec::with_capacity((end - scroll) + 2);
        for (i, (key, item)) in menu.items[scroll..end].iter().enumerate() {
            let abs_idx = scroll + i;
            let marker = if abs_idx == menu.selected { "▶" } else { " " };
            let star = if item.is_preferred && item.disabled.is_none() {
                " ★"
            } else {
                ""
            };
            let kind_tag = item
                .kind
                .as_deref()
                .map(|k| format!("[{k}] "))
                .unwrap_or_default();
            let server_tag = if show_server {
                format!(" ({})", self.lsp_display_name(&key.server_id))
            } else {
                String::new()
            };
            let disabled_tag = item
                .disabled
                .as_deref()
                .map(|r| format!(" [disabled: {r}]"))
                .unwrap_or_default();
            lines.push(format!(
                "{marker} {}. {kind_tag}{}{server_tag}{star}{disabled_tag}",
                abs_idx + 1,
                item.title
            ));
        }
        lines.push(String::new());
        if total > max_visible {
            lines.push(format!(
                "j/k/g/G: navigate ({}-{}/{total}) · <CR>/1-9: apply · <Esc>/q: cancel",
                scroll + 1,
                end
            ));
        } else {
            lines.push("j/k: navigate · <CR>/1-9: apply · <Esc>/q: cancel".into());
        }
        self.set_popup_overlay(menu.title.clone(), lines);
    }

    pub(crate) async fn handle_code_action_menu_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.code_action_menu = None;
                self.overlay = None;
            }
            KeyCode::Char('j') | KeyCode::Down => {
                if let Some(menu) = &mut self.code_action_menu
                    && !menu.items.is_empty()
                {
                    menu.selected = (menu.selected + 1) % menu.items.len();
                }
                self.sync_code_action_overlay();
            }
            KeyCode::Char('n') if ctrl => {
                if let Some(menu) = &mut self.code_action_menu
                    && !menu.items.is_empty()
                {
                    menu.selected = (menu.selected + 1) % menu.items.len();
                }
                self.sync_code_action_overlay();
            }
            KeyCode::Char('k') | KeyCode::Up => {
                if let Some(menu) = &mut self.code_action_menu
                    && !menu.items.is_empty()
                {
                    menu.selected = menu.selected.checked_sub(1).unwrap_or(menu.items.len() - 1);
                }
                self.sync_code_action_overlay();
            }
            KeyCode::Char('p') if ctrl => {
                if let Some(menu) = &mut self.code_action_menu
                    && !menu.items.is_empty()
                {
                    menu.selected = menu.selected.checked_sub(1).unwrap_or(menu.items.len() - 1);
                }
                self.sync_code_action_overlay();
            }
            KeyCode::Char('g') => {
                if let Some(menu) = &mut self.code_action_menu {
                    menu.selected = 0;
                }
                self.sync_code_action_overlay();
            }
            KeyCode::Char('G') => {
                if let Some(menu) = &mut self.code_action_menu
                    && !menu.items.is_empty()
                {
                    menu.selected = menu.items.len() - 1;
                }
                self.sync_code_action_overlay();
            }
            KeyCode::Enter => {
                if let Some(mut menu) = self.code_action_menu.take() {
                    self.overlay = None;
                    if menu.selected < menu.items.len() {
                        let (server_id, item) = menu.items.remove(menu.selected);
                        self.execute_code_action_item(&server_id, item).await;
                    }
                }
            }
            KeyCode::Char(d @ '1'..='9') => {
                let idx = (d as usize) - ('1' as usize);
                if let Some(mut menu) = self.code_action_menu.take() {
                    self.overlay = None;
                    if idx < menu.items.len() {
                        let (server_id, item) = menu.items.remove(idx);
                        self.execute_code_action_item(&server_id, item).await;
                    }
                }
            }
            _ => {}
        }
    }

    /// Triggers spelling suggestions (`z=`) for the word under the cursor (or visual selection),
    /// even when the word is already spelled correctly.
    ///
    /// Uses the attached `vee-spell` LSP when available; otherwise falls back to a lazily cached
    /// in-process `SpellEngine` so `z=` also works in unsaved buffers or buffers without a CSpell
    /// root marker.
    pub(crate) async fn spell_suggestions(&mut self, is_visual: bool) {
        const LOCAL_SPELL_SERVER_ID: &str = "__vee_spell_local__";

        let (sl, sc, el, ec, line_text, lang, file_path, diags) = {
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
            let line_text = if sl < buf.rope.len_lines() {
                let raw = buf.rope.line(sl).to_string();
                raw.trim_end_matches(['\r', '\n']).to_string()
            } else {
                String::new()
            };
            (
                sl,
                sc,
                el,
                ec,
                line_text,
                buf.language.clone(),
                buf.kind.file_path().map(Path::to_path_buf),
                buf.diagnostics.clone(),
            )
        };

        if is_visual {
            self.mode = Mode::Normal;
            self.active_mut().cursors.collapse_selections();
        }

        // 1. Prefer attached `vee-spell` LSP client when present for this file buffer.
        if let Some(path) = file_path.as_deref()
            && let Some((client_key, client)) = self
                .clients_for_buffer(self.active_buffer)
                .into_iter()
                .find(|(key, c)| key.server_id == "vee-spell" && c.supports_code_action())
        {
            let spell_diags: Vec<vee_lsp::LspDiagnostic> = self
                .lsp_diagnostics
                .get(&(self.active_buffer, client_key.clone()))
                .map(|(_, ds)| ds.clone())
                .unwrap_or_else(|| {
                    diags
                        .iter()
                        .cloned()
                        .map(vee_lsp::LspDiagnostic::from_diagnostic)
                        .collect()
                });
            match client
                .code_actions(
                    path,
                    sl,
                    sc,
                    el,
                    ec,
                    Some(&[vee_spell::CODE_ACTION_KIND_SPELL]),
                    &spell_diags,
                )
                .await
            {
                Ok(items) if !items.is_empty() => {
                    let collected = items
                        .into_iter()
                        .map(|item| (client_key.clone(), item))
                        .collect();
                    self.open_code_action_menu("Spell Suggestions".to_string(), collected);
                    return;
                }
                Ok(_) => {
                    self.status_message = "Spell: no suggestions for word under cursor".into();
                    return;
                }
                Err(err) => {
                    tracing::warn!(
                        target: "vee_editor::spell",
                        error = %err,
                        "vee-spell LSP codeAction failed; falling back to local spell engine"
                    );
                }
            }
        }

        // 2. Fallback: lazily load local in-process `SpellEngine` using configured dict dirs.
        if sl != el {
            self.status_message = "Spell: select a single-line word".into();
            return;
        }
        if let Some(eng) = self.local_spell_engine.as_mut() {
            eng.reload_if_stale();
        } else {
            let options = vee_spell::SpellOptions {
                dict_dirs: self.config.spell.effective_search_dirs(),
                ensure_installed: self.config.spell.ensure_installed.clone(),
                min_word_length: self.config.spell.min_word_length.max(1),
                severity: vee_spell::SpellSeverity::parse(&self.config.spell.severity),
                user_dict_path: vee_spell::default_user_dict_path(),
            };
            self.local_spell_engine = Some(vee_spell::SpellEngine::load(
                options,
                Some(self.workspace_root.clone()),
            ));
        }

        let Some(engine) = self.local_spell_engine.as_ref() else {
            return;
        };
        if !engine.has_dictionaries() {
            self.status_message = "Spell: no dictionaries installed (run :spell install)".into();
            return;
        }

        let Some(span) = engine.word_span_at_line(&line_text, sl, sc, ec, lang.as_deref()) else {
            self.status_message = "Spell: no word under cursor".into();
            return;
        };

        let suggestions = engine.suggest(&span.word, lang.as_deref(), 9);
        let target_path = file_path.unwrap_or_default();
        let local_spell_key = LspClientKey::new(LOCAL_SPELL_SERVER_ID, PathBuf::new());
        let mut collected: Vec<(LspClientKey, vee_lsp::CodeActionItem)> = Vec::new();
        for (idx, sugg) in suggestions.into_iter().enumerate() {
            let edit = vee_lsp::WorkspaceEdit::from_file_edits(vec![(
                target_path.clone(),
                vec![vee_lsp::LspTextEdit {
                    start_line: span.line,
                    start_col: span.start_col,
                    end_line: span.line,
                    end_col: span.end_col,
                    new_text: sugg.clone(),
                }],
            )]);
            collected.push((
                local_spell_key.clone(),
                vee_lsp::CodeActionItem {
                    title: format!("Change \"{}\" to \"{}\"", span.word, sugg),
                    kind: Some(vee_spell::CODE_ACTION_KIND_SPELL.to_string()),
                    is_preferred: idx == 0,
                    is_command: false,
                    disabled: None,
                    edit: Some(edit),
                    command: None,
                    raw: serde_json::Value::Null,
                },
            ));
        }

        if engine.check_word(&span.word, lang.as_deref()) != vee_spell::LookupResult::Valid {
            for dict in engine.writable_dictionaries(lang.as_deref()) {
                collected.push((
                    local_spell_key.clone(),
                    vee_lsp::CodeActionItem {
                        title: format!("Add \"{}\" to dictionary \"{}\"", span.word, dict.name),
                        kind: Some(vee_spell::CODE_ACTION_KIND_SPELL.to_string()),
                        is_preferred: false,
                        is_command: false,
                        disabled: None,
                        edit: None,
                        command: Some((
                            vee_spell::CMD_ADD_TO_DICTIONARY.to_string(),
                            vec![
                                serde_json::Value::String(span.word.clone()),
                                serde_json::Value::String(dict.name.clone()),
                            ],
                        )),
                        raw: serde_json::Value::Null,
                    },
                ));
            }
            collected.push((
                local_spell_key.clone(),
                vee_lsp::CodeActionItem {
                    title: format!("Add \"{}\" to user dictionary", span.word),
                    kind: Some(vee_spell::CODE_ACTION_KIND_SPELL.to_string()),
                    is_preferred: false,
                    is_command: false,
                    disabled: None,
                    edit: None,
                    command: Some((
                        vee_spell::CMD_ADD_USER_WORD.to_string(),
                        vec![serde_json::Value::String(span.word.clone())],
                    )),
                    raw: serde_json::Value::Null,
                },
            ));
            if !engine.project_config_is_readonly() {
                let cfg_name = engine.project_config_display_name();
                collected.push((
                    local_spell_key.clone(),
                    vee_lsp::CodeActionItem {
                        title: format!("Add \"{}\" to project {}", span.word, cfg_name),
                        kind: Some(vee_spell::CODE_ACTION_KIND_SPELL.to_string()),
                        is_preferred: false,
                        is_command: false,
                        disabled: None,
                        edit: None,
                        command: Some((
                            vee_spell::CMD_ADD_PROJECT_WORD.to_string(),
                            vec![serde_json::Value::String(span.word.clone())],
                        )),
                        raw: serde_json::Value::Null,
                    },
                ));
            }
        }

        if collected.is_empty() {
            self.status_message = format!("Spell: no suggestions for \"{}\"", span.word);
        } else {
            self.open_code_action_menu(format!("Spell Suggestions: {}", span.word), collected);
        }
    }

    pub(crate) async fn execute_code_action_item(
        &mut self,
        client_key: &LspClientKey,
        mut item: vee_lsp::CodeActionItem,
    ) {
        if client_key.server_id == "__vee_spell_local__" {
            let title = item.title.clone();
            if let Some(edit) = item.edit {
                if edit.ops.len() == 1
                    && let vee_lsp::WorkspaceEditOp::TextEdits { path, edits } = &edit.ops[0]
                    && path.as_os_str().is_empty()
                {
                    let changes: Vec<Change> = {
                        let rope = &self.active().rope;
                        edits
                            .iter()
                            .map(|e| {
                                let from =
                                    Self::utf16_col_to_char_offset(rope, e.start_line, e.start_col);
                                let to =
                                    Self::utf16_col_to_char_offset(rope, e.end_line, e.end_col);
                                Change::new(from.min(to), from.max(to), e.new_text.clone())
                            })
                            .collect()
                    };
                    if !changes.is_empty() {
                        let buf_id = self.active_buffer;
                        self.apply_tx_to_buffer(
                            buf_id,
                            Transaction::from_changes(changes),
                            &title,
                            Assoc::Before,
                        );
                    }
                } else {
                    self.apply_workspace_edit(edit, &title);
                }
            }
            if let Some((cmd, args)) = item.command
                && let Some(word) = args.first().and_then(|v| v.as_str())
            {
                match cmd.as_str() {
                    vee_spell::CMD_ADD_USER_WORD => {
                        if let Some(user_path) = vee_spell::default_user_dict_path() {
                            if let Err(err) = vee_spell::add_word_to_user_dict(&user_path, word) {
                                self.set_status_error(format!("Spell: failed to save word: {err}"));
                            } else {
                                self.status_message =
                                    format!("Spell: added \"{word}\" to user dictionary");
                            }
                        }
                        if let Some(eng) = self.local_spell_engine.as_mut() {
                            eng.add_user_word_in_memory(word);
                        }
                    }
                    vee_spell::CMD_ADD_TO_DICTIONARY => {
                        if let Some(dict_name) = args.get(1).and_then(|v| v.as_str()) {
                            let target = self
                                .local_spell_engine
                                .as_ref()
                                .and_then(|e| e.project_config.find_writable_dictionary(dict_name))
                                .and_then(|d| d.path.clone());
                            if let Some(dict_path) = target {
                                match vee_spell::add_word_to_custom_dict(&dict_path, word) {
                                    Ok(()) => {
                                        if let Some(eng) = self.local_spell_engine.as_mut() {
                                            eng.add_dictionary_word_in_memory(dict_name, word);
                                        }
                                        self.status_message = format!(
                                            "Spell: added \"{word}\" to dictionary \"{dict_name}\""
                                        );
                                    }
                                    Err(err) => {
                                        self.set_status_error(format!(
                                            "Spell: failed to update dictionary \"{dict_name}\": {err}"
                                        ));
                                    }
                                }
                            }
                        }
                    }
                    vee_spell::CMD_ADD_PROJECT_WORD => {
                        let existing = self
                            .local_spell_engine
                            .as_ref()
                            .and_then(|e| e.project_config.path.clone());
                        match vee_spell::add_word_to_project_config(
                            existing.as_deref(),
                            &self.workspace_root,
                            word,
                        ) {
                            Ok(cfg_path) => {
                                if let Some(eng) = self.local_spell_engine.as_mut() {
                                    eng.project_config.path = Some(cfg_path);
                                    eng.add_project_word_in_memory(word);
                                }
                                self.status_message =
                                    format!("Spell: added \"{word}\" to project dictionary");
                            }
                            Err(err) => {
                                self.set_status_error(format!(
                                    "Spell: failed to update project dictionary: {err}"
                                ));
                            }
                        }
                    }
                    _ => {}
                }
            }
            return;
        }

        if let Some(reason) = &item.disabled {
            self.set_status_error(format!("LSP code action disabled: {reason}"));
            return;
        }

        let client = self.lsp_clients.get(client_key).cloned();
        let needs_resolve = !item.is_command
            && (item.edit.is_none() || (item.command.is_none() && item.raw.get("data").is_some()));
        if needs_resolve
            && let Some(c) = &client
            && c.supports_code_action_resolve()
        {
            match c.resolve_code_action(item.raw.clone()).await {
                Ok(Some(resolved)) => item = resolved,
                Ok(None) => {}
                Err(err) => {
                    tracing::warn!(
                        target: "vee_editor::lsp",
                        server = %client_key.server_id,
                        title = %item.title,
                        error = %err,
                        "LSP codeAction/resolve failed"
                    );
                    if item.edit.is_none() && item.command.is_none() {
                        self.set_status_error(format!("LSP codeAction/resolve error: {err}"));
                        return;
                    }
                }
            }
        }
        if let Some(reason) = &item.disabled {
            self.set_status_error(format!("LSP code action disabled: {reason}"));
            return;
        }
        let title = item.title.clone();
        let had_edit = item.edit.is_some();
        if let Some(edit) = item.edit {
            self.apply_workspace_edit(edit, &title);
        }
        let had_command = item.command.is_some();
        if let Some((cmd, args)) = item.command
            && let Some(c) = client
            && let Err(err) = c.execute_command(&cmd, args).await
        {
            self.set_status_error(format!("LSP executeCommand error: {err}"));
            return;
        }
        if !had_edit && !had_command {
            self.status_message = format!("{title}: no changes needed");
        }
    }

    /// Shows all diagnostics on the current line in a rounded cursor-anchored floating popup (`<leader>e`).
    /// Pressing `<leader>e` a second time while open focuses the popup (matching double-`K` hover).
    pub fn show_diagnostic_float(&mut self) {
        if self
            .cursor_popup
            .as_ref()
            .is_some_and(|p| p.kind == CursorPopupKind::DiagnosticFloat && !p.focused)
        {
            self.focus_cursor_popup();
            return;
        }

        let cur_line = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head)
            .0;
        let mut line_diags: Vec<vee_core::Diagnostic> = self
            .active()
            .diagnostics
            .iter()
            .filter(|d| cur_line >= d.line && cur_line <= d.end_line.max(d.line))
            .cloned()
            .collect();
        if line_diags.is_empty() {
            self.status_message = "No diagnostics on current line".into();
            return;
        }
        line_diags.sort_by_key(|d| (d.severity, d.col));

        let max_inner_w = (self.last_surface_size.0 as usize)
            .saturating_sub(6)
            .clamp(24, 84);
        let nerd = self.config.nerd_font;
        let mut out = String::new();
        let mut highlights = Vec::new();

        for (idx, d) in line_diags.iter().enumerate() {
            if idx > 0 {
                out.push('\n');
            }
            let icon = vee_ui::diagnostic_sign_icon(d.severity, nerd);
            let (label, scope) = match d.severity {
                DiagnosticSeverity::Error => ("ERROR", "diagnostic.error"),
                DiagnosticSeverity::Warning => ("WARN", "diagnostic.warning"),
                DiagnosticSeverity::Info => ("INFO", "diagnostic.info"),
                DiagnosticSeverity::Hint => ("HINT", "diagnostic.hint"),
            };

            let hdr_start = out.len();
            out.push_str(&format!("{icon} {label}"));
            let hdr_end = out.len();
            highlights.push(HighlightSpan {
                start_byte: hdr_start,
                end_byte: hdr_end,
                capture: std::borrow::Cow::Borrowed(scope),
            });

            if d.source.is_some() || d.code.is_some() {
                let meta_start = out.len();
                out.push_str(" [");
                if let Some(src) = &d.source {
                    out.push_str(src);
                    if d.code.is_some() {
                        out.push(' ');
                    }
                }
                if let Some(code) = &d.code {
                    out.push_str(code);
                }
                out.push(']');
                let meta_end = out.len();
                highlights.push(HighlightSpan {
                    start_byte: meta_start,
                    end_byte: meta_end,
                    capture: std::borrow::Cow::Borrowed("comment"),
                });
            }
            out.push('\n');

            for raw_line in d.message.lines() {
                for wrapped in Self::wrap_popup_line(raw_line, max_inner_w) {
                    out.push_str(&wrapped);
                    out.push('\n');
                }
            }
        }
        if out.ends_with('\n') {
            out.pop();
        }

        self.open_cursor_popup(
            CursorPopupKind::DiagnosticFloat,
            "Diagnostics".into(),
            out,
            highlights,
        );
    }

    pub(crate) fn wrap_popup_line(line: &str, max_w: usize) -> Vec<String> {
        if line.chars().count() <= max_w || max_w < 8 {
            return vec![line.to_string()];
        }
        let mut result = Vec::new();
        let mut current = String::new();
        let mut cur_len = 0usize;
        for word in line.split_inclusive(' ') {
            let wlen = word.chars().count();
            if cur_len > 0 && cur_len + wlen > max_w {
                result.push(current.trim_end().to_string());
                current.clear();
                cur_len = 0;
            }
            if wlen > max_w {
                for ch in word.chars() {
                    if cur_len >= max_w {
                        result.push(std::mem::take(&mut current));
                        cur_len = 0;
                    }
                    current.push(ch);
                    cur_len += 1;
                }
            } else {
                current.push_str(word);
                cur_len += wlen;
            }
        }
        if !current.is_empty() || result.is_empty() {
            result.push(current.trim_end().to_string());
        }
        result
    }

    /// Enters (focuses) the active cursor popup so regular Vim motions navigate inside its buffer.
    pub(crate) fn focus_cursor_popup(&mut self) {
        if let Some(popup) = &mut self.cursor_popup
            && !popup.focused
        {
            popup.focused = true;
            self.active_buffer = popup.buffer_id;
            self.mode = Mode::Normal;
            self.pending = Pending::None;
        }
    }

    /// Dismisses the active cursor popup, restoring `parent_buffer` if it was focused.
    pub(crate) fn dismiss_cursor_popup(&mut self) {
        if let Some(popup) = self.cursor_popup.take() {
            if self.active_buffer == popup.buffer_id {
                self.active_buffer = popup.parent_buffer;
                self.mode = Mode::Normal;
                self.pending = Pending::None;
            }
            self.buffers.remove(&popup.buffer_id);
            self.buffer_order.retain(|&id| id != popup.buffer_id);
            self.highlight_cache.remove(&popup.buffer_id);
            self.syntax_states.remove(&popup.buffer_id);
        }
    }

    /// Auto-dismisses an unfocused cursor popup if the cursor moved, buffer changed, or mode left Normal.
    pub(crate) fn maybe_auto_dismiss_cursor_popup(&mut self) {
        let should_dismiss = match &self.cursor_popup {
            Some(popup) if !popup.focused => {
                self.active_buffer != popup.parent_buffer
                    || self.active().cursors.primary().head != popup.parent_cursor
                    || self.mode != Mode::Normal
            }
            _ => false,
        };
        if should_dismiss {
            self.dismiss_cursor_popup();
        }
    }

    /// Opens an LSP hover cursor popup with Tree-sitter + Markdown syntax highlighting.
    pub fn open_lsp_hover_popup(&mut self, text: String, default_lang: Option<&str>) {
        let highlights = highlight_lsp_hover(&text, default_lang, &self.syntax_registry);
        self.open_cursor_popup(
            CursorPopupKind::LspHover,
            "LSP Hover".into(),
            text,
            highlights,
        );
    }
}

/// Highlights an LSP hover Markdown string using Tree-sitter for fenced code blocks
/// (via zero-Rope `SyntaxRegistry::highlight_str` with reused thread-local parser/cursor)
/// and lightweight Markdown prose highlighting for headings, rules, bold, and inline code.
pub fn highlight_lsp_hover(
    text: &str,
    default_lang: Option<&str>,
    registry: &SyntaxRegistry,
) -> Vec<HighlightSpan> {
    let mut spans: Vec<HighlightSpan> = Vec::with_capacity(text.len() / 16);
    let mut in_fence = false;
    let mut fence_lang: Option<std::borrow::Cow<'_, str>> = None;
    let mut block_start_byte: usize = 0;
    let mut offset: usize = 0;

    let flush_code_block = |block_text: &str,
                            block_offset: usize,
                            lang: Option<&str>,
                            spans: &mut Vec<HighlightSpan>| {
        if block_text.is_empty() {
            return;
        }
        let Some(lang_name) = lang.or(default_lang) else {
            return;
        };
        for mut s in registry.highlight_str(lang_name, block_text) {
            s.start_byte += block_offset;
            s.end_byte += block_offset;
            spans.push(s);
        }
    };

    for raw_line in text.split_inclusive('\n') {
        let line_len = raw_line.len();
        let line = raw_line.trim_end_matches(['\n', '\r']);
        let trimmed = line.trim_start();

        if let Some(after_ticks) = trimmed.strip_prefix("```") {
            if in_fence {
                flush_code_block(
                    &text[block_start_byte..offset],
                    block_start_byte,
                    fence_lang.as_deref(),
                    &mut spans,
                );
                in_fence = false;
                fence_lang = None;
            } else {
                in_fence = true;
                let tag = after_ticks.split_whitespace().next().unwrap_or("");
                fence_lang = if tag.is_empty() {
                    None
                } else {
                    Some(vee_core::normalize_language_id(tag))
                };
                block_start_byte = offset + line_len;
            }
            spans.push(HighlightSpan {
                start_byte: offset,
                end_byte: offset + line.len(),
                capture: std::borrow::Cow::Borrowed("comment"),
            });
            offset += line_len;
            continue;
        }

        if in_fence {
            offset += line_len;
            continue;
        }

        // Markdown prose highlighting outside code fences
        if trimmed.starts_with('#') {
            spans.push(HighlightSpan {
                start_byte: offset,
                end_byte: offset + line.len(),
                capture: std::borrow::Cow::Borrowed("keyword"),
            });
        } else if trimmed == "---" || trimmed == "***" || trimmed == "___" {
            spans.push(HighlightSpan {
                start_byte: offset,
                end_byte: offset + line.len(),
                capture: std::borrow::Cow::Borrowed("comment"),
            });
        } else {
            // Inline code (`...`) and bold (**...**)
            let bytes = line.as_bytes();
            let mut i = 0;
            while i < bytes.len() {
                if bytes[i] == b'`' {
                    if let Some(rel) = bytes[i + 1..].iter().position(|&b| b == b'`') {
                        let end = i + 1 + rel + 1;
                        spans.push(HighlightSpan {
                            start_byte: offset + i,
                            end_byte: offset + end,
                            capture: std::borrow::Cow::Borrowed("string"),
                        });
                        i = end;
                        continue;
                    }
                } else if i + 1 < bytes.len()
                    && bytes[i] == b'*'
                    && bytes[i + 1] == b'*'
                    && let Some(rel) = line[i + 2..].find("**")
                {
                    let end = i + 2 + rel + 2;
                    spans.push(HighlightSpan {
                        start_byte: offset + i,
                        end_byte: offset + end,
                        capture: std::borrow::Cow::Borrowed("type"),
                    });
                    i = end;
                    continue;
                }
                i += 1;
            }
        }

        offset += line_len;
    }

    // Flush unclosed fence if server omitted closing ticks
    if in_fence && block_start_byte < text.len() {
        flush_code_block(
            &text[block_start_byte..],
            block_start_byte,
            fence_lang.as_deref(),
            &mut spans,
        );
    }

    spans.sort_by_key(|s| (s.start_byte, s.end_byte));
    spans
}
