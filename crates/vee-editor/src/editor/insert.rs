use super::*;

impl Editor {
    /// Computes how many characters `<Backspace>` in Insert mode should delete:
    /// when `soft_tab_w > 1` and the character immediately before `head` is a space,
    /// deletes consecutive spaces back to the previous tab stop (matching Neovim's `softtabstop`).
    pub(crate) fn soft_tab_backspace_len(
        rope: &ropey::Rope,
        head: usize,
        line_start: usize,
        min_pos: usize,
        soft_tab_w: usize,
    ) -> usize {
        if soft_tab_w <= 1 || head <= line_start || head <= min_pos {
            return 1;
        }
        if rope.char(head - 1) != ' ' {
            return 1;
        }
        let col = head - line_start;
        let prev_stop = ((col - 1) / soft_tab_w) * soft_tab_w;
        let max_del = (col - prev_stop).min(head - min_pos);
        let mut del = 0usize;
        while del < max_del && rope.char(head - 1 - del) == ' ' {
            del += 1;
        }
        del.max(1)
    }

    pub(crate) async fn handle_insert_key(&mut self, key: KeyEvent) {
        if let Pending::SurroundInsert { linewise } = self.pending.clone() {
            self.pending = Pending::None;
            if let KeyCode::Char(ch) = key.code {
                self.apply_surround_insert(ch, linewise);
            }
            return;
        }

        // Only literal printable characters (no Ctrl/Alt modifiers) are handled as text input;
        // all Insert-mode keybindings come from `[keys.insert]` in config.
        if !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            && let KeyCode::Char(c) = key.code
        {
            self.insert_literal_char(c).await;
        }
    }

    pub(crate) fn leave_insert_mode(&mut self) {
        self.active_mut().end_undo_group();
        self.mode = Mode::Normal;
        self.finish_edit_recording();
        self.cmp = None;
        self.cmp_lsp_pending = None;
        self.overlay = None;
        self.move_all_cursors(|rope, c| motion::move_left(rope, c.head, 1));
        self.clamp_normal_cursors();
    }

    pub(crate) async fn insert_backspace_at_cursors(&mut self) {
        let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
        let pair_tx = if self.autopairs_active() && self.config.autopairs.map_bs {
            let rope = &self.active().rope;
            let cursors = self.active().cursors.cursors();
            crate::features::autopairs::plan_backspace_pair(rope, cursors, |line| {
                if is_oil {
                    let prefix = Self::oil_line_prefix_len(rope, line);
                    if prefix > 0 {
                        rope.line_to_char(line) + prefix
                    } else {
                        0
                    }
                } else {
                    0
                }
            })
        } else {
            None
        };
        if let Some(tx) = pair_tx {
            self.apply_tx(tx, "autopair backspace", Assoc::Before);
        } else {
            let rope = &self.active().rope;
            let indent_unit =
                crate::features::autopairs::detect_indent_unit(rope, self.config.tab_size);
            let soft_tab_w = if indent_unit == "\t" {
                1
            } else {
                indent_unit.len().max(1)
            };
            let changes: Vec<Change> = self
                .active()
                .cursors
                .cursors()
                .iter()
                .filter_map(|c| {
                    if c.head == 0 {
                        return None;
                    }
                    let line = rope.char_to_line(c.head.min(rope.len_chars()));
                    let line_start = rope.line_to_char(line);
                    let prefix_len = if is_oil {
                        Self::oil_line_prefix_len(rope, line)
                    } else {
                        0
                    };
                    let min_pos = if prefix_len > 0 {
                        line_start + prefix_len
                    } else {
                        0
                    };
                    if c.head <= min_pos {
                        return None;
                    }
                    let del =
                        Self::soft_tab_backspace_len(rope, c.head, line_start, min_pos, soft_tab_w);
                    Some(Change::delete(c.head - del, c.head))
                })
                .collect();
            self.apply_tx(
                Transaction::from_changes(changes),
                "backspace",
                Assoc::Before,
            );
        }
        if self.cmp.is_some() && self.config.cmp.enabled && self.config.cmp.auto_trigger {
            self.trigger_cmp(false).await;
        }
    }

    pub(crate) async fn insert_delete_at_cursors(&mut self) {
        let changes: Vec<Change> = self
            .active()
            .cursors
            .cursors()
            .iter()
            .filter_map(|c| {
                let len = self.active().rope.len_chars();
                if c.head < len {
                    Some(Change::delete(c.head, c.head + 1))
                } else {
                    None
                }
            })
            .collect();
        self.apply_tx(Transaction::from_changes(changes), "delete", Assoc::Before);
    }

    pub(crate) fn insert_tab_at_cursors(&mut self) {
        let spaces = " ".repeat(self.config.tab_size);
        self.insert_text_at_all_cursors(&spaces);
    }

    pub(crate) async fn insert_literal_char(&mut self, c: char) {
        let autotag_plan = if c == '>' && self.autotag_active() {
            let id = self.active_buffer;
            let buf = self.active();
            let rope = buf.rope.clone();
            let cursors: Vec<Cursor> = buf.cursors.cursors().to_vec();
            let is_html = buf.language.as_deref() == Some("html");
            let allow_jsx_fragment =
                matches!(buf.language.as_deref(), Some("tsx" | "jsx" | "javascript"))
                    || buf
                        .kind
                        .file_path()
                        .and_then(|p| p.extension())
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| {
                            e.eq_ignore_ascii_case("tsx") || e.eq_ignore_ascii_case("jsx")
                        });
            crate::features::autopairs::plan_autotag_close(
                &rope,
                &cursors,
                is_html,
                allow_jsx_fragment,
                |char_pos| {
                    let byte_pos = rope.char_to_byte(char_pos.min(rope.len_chars()));
                    self.syntax_states
                        .get(&id)
                        .is_some_and(|st| st.is_in_string_or_comment(byte_pos))
                },
            )
        } else {
            None
        };

        if let Some(plan) = autotag_plan {
            self.apply_autopair_plan(plan, "autotag");
        } else if self.autopairs_active() {
            let id = self.active_buffer;
            let rope = self.active().rope.clone();
            let cursors: Vec<Cursor> = self.active().cursors.cursors().to_vec();
            let cfg = self.config.autopairs.clone();
            let plan =
                crate::features::autopairs::plan_char_input(&rope, &cursors, c, &cfg, |char_pos| {
                    let byte_pos = rope.char_to_byte(char_pos.min(rope.len_chars()));
                    self.syntax_states
                        .get(&id)
                        .is_some_and(|st| st.is_in_string_or_comment(byte_pos))
                });
            self.apply_autopair_plan(plan, "insert");
        } else {
            let s = c.to_string();
            self.insert_text_at_all_cursors(&s);
        }
        if self.config.cmp.enabled && self.config.cmp.auto_trigger {
            if c.is_alphanumeric() || matches!(c, '_' | '/' | '.' | ':' | '-' | '~') {
                self.trigger_cmp(false).await;
            } else {
                self.cmp = None;
            }
        }
    }

    pub(crate) fn insert_text_at_all_cursors(&mut self, text: &str) {
        let changes: Vec<Change> = self
            .active()
            .cursors
            .cursors()
            .iter()
            .map(|c| Change::insert(c.head, text))
            .collect();
        self.apply_tx(Transaction::from_changes(changes), "insert", Assoc::After);
    }

    pub(crate) fn handle_replace_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.mode = Mode::Normal;
                self.clamp_normal_cursors();
            }
            KeyCode::Char(ch) => {
                let changes: Vec<Change> = self
                    .active()
                    .cursors
                    .cursors()
                    .iter()
                    .map(|c| {
                        let len = self.active().rope.len_chars();
                        if c.head < len && self.active().rope.char(c.head) != '\n' {
                            Change::new(c.head, c.head + 1, ch.to_string())
                        } else {
                            Change::insert(c.head, ch.to_string())
                        }
                    })
                    .collect();
                self.apply_tx(Transaction::from_changes(changes), "replace", Assoc::After);
            }
            _ => {}
        }
    }

    /// Evaluates fast local `cmp` sources (`path`, `buffer`) synchronously and dispatches
    /// `lsp` completion asynchronously (non-blocking) so Insert mode typing never stalls.
    pub async fn trigger_cmp(&mut self, manual: bool) {
        if !self.config.cmp.enabled
            || self
                .cursor_popup
                .as_ref()
                .is_some_and(|p| p.kind == CursorPopupKind::LspRename && p.focused)
        {
            self.cmp = None;
            self.cmp_lsp_pending = None;
            return;
        }
        let bid = self.active_buffer;
        let ver = self.active().version;
        let (line, col) = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head);

        // Immediately evaluate fast local sources (`path`, `buffer`)
        let (items, prefix) = {
            let buf = self.active();
            let ctx = crate::features::cmp::CompletionContext {
                rope: &buf.rope,
                buffer_kind: &buf.kind,
                workspace_root: &self.workspace_root,
                cursor_line: line,
                cursor_col: col,
                has_lsp: false,
                manual,
                lsp_items: &[],
                spell_items: &[],
            };
            (
                crate::features::cmp::collect_completions(&self.config.cmp, &ctx),
                crate::features::cmp::active_completion_prefix(&buf.rope, line, col),
            )
        };

        if items.is_empty() {
            self.cmp = None;
        } else {
            let mut next =
                crate::features::cmp::CmpState::new(items, prefix, &self.active().rope, line, col);
            if let Some(prev) = &self.cmp
                && prev.anchor_line == line
                && prev.anchor_col <= col
            {
                next.anchor_col = prev.anchor_col;
            }
            self.cmp = Some(next);
        }

        // Dispatch non-blocking LSP and `vee-spell` completion requests across attached clients
        self.cmp_lsp_pending = None;
        let lsp_enabled = self
            .config
            .cmp
            .sources
            .iter()
            .any(|s| s.enabled && s.name == "lsp");
        let spell_source = self
            .config
            .cmp
            .sources
            .iter()
            .find(|s| s.enabled && s.name == "spell");
        let spell_enabled = spell_source.is_some();
        let spell_min_kw = spell_source
            .and_then(|s| s.keyword_length)
            .unwrap_or(self.config.cmp.min_keyword_length);
        let word_len =
            crate::features::cmp::active_completion_prefix(&self.active().rope, line, col)
                .chars()
                .count();

        if (lsp_enabled || spell_enabled)
            && let Some(path) = self.active().kind.file_path().map(PathBuf::from)
        {
            let mut lsp_clients: Vec<Arc<LspClient>> = Vec::new();
            let mut spell_clients: Vec<Arc<LspClient>> = Vec::new();
            for (key, client) in self.clients_for_buffer(bid) {
                if key.server_id == "vee-spell" {
                    if spell_enabled && (manual || word_len >= spell_min_kw) {
                        spell_clients.push(client);
                    }
                } else if lsp_enabled {
                    lsp_clients.push(client);
                }
            }
            if !lsp_clients.is_empty() || !spell_clients.is_empty() {
                let u16_col = Self::char_col_to_utf16(&self.active().rope, line, col);
                let (tx, rx) = tokio::sync::oneshot::channel();
                self.cmp_lsp_pending = Some((bid, ver, line, col, manual, rx));
                tokio::spawn(async move {
                    let mut lsp_handles = Vec::with_capacity(lsp_clients.len());
                    for client in lsp_clients {
                        let p = path.clone();
                        lsp_handles.push(tokio::spawn(async move {
                            client
                                .completion(&p, line, u16_col)
                                .await
                                .unwrap_or_default()
                        }));
                    }
                    let mut spell_handles = Vec::with_capacity(spell_clients.len());
                    for client in spell_clients {
                        let p = path.clone();
                        spell_handles.push(tokio::spawn(async move {
                            client
                                .completion(&p, line, u16_col)
                                .await
                                .unwrap_or_default()
                        }));
                    }
                    let mut merged_lsp = Vec::new();
                    for h in lsp_handles {
                        if let Ok(items) = h.await {
                            merged_lsp.extend(items);
                        }
                    }
                    let mut merged_spell = Vec::new();
                    for h in spell_handles {
                        if let Ok(items) = h.await {
                            merged_spell.extend(items);
                        }
                    }
                    let _ = tx.send((merged_lsp, merged_spell));
                });
            }
        }
    }

    pub(crate) fn autopairs_active(&self) -> bool {
        self.config.autopairs.enabled
            && !(self.config.autopairs.disable_in_oil
                && matches!(self.active().kind, BufferKind::Oil(_)))
    }

    /// Returns `true` when `[autotag]` is enabled and applies to the active buffer's language/path.
    pub(crate) fn autotag_active(&self) -> bool {
        let buf = self.active();
        if buf.readonly || matches!(buf.kind, BufferKind::Oil(_)) {
            return false;
        }
        self.config
            .autotag
            .applies_to(buf.language.as_deref(), buf.kind.file_path())
    }

    pub(crate) fn insert_newline_at_cursors(&mut self, label: &str) {
        if self.autopairs_active() && self.config.autopairs.map_cr {
            let id = self.active_buffer;
            let rope = self.active().rope.clone();
            let cursors: Vec<Cursor> = self.active().cursors.cursors().to_vec();
            let tab_size = self.config.tab_size;
            let check_ts = self.config.autopairs.check_ts;
            let language = self.active().language.clone();
            let plan = crate::features::autopairs::plan_enter(
                &rope,
                &cursors,
                tab_size,
                language.as_deref(),
                |char_pos| {
                    if !check_ts {
                        return None;
                    }
                    let byte_pos = rope.char_to_byte(char_pos.min(rope.len_chars()));
                    self.syntax_states
                        .get(&id)
                        .and_then(|st| st.enclosing_block_start_row(byte_pos))
                },
            );
            self.apply_autopair_plan(plan, label);
        } else {
            self.insert_text_at_all_cursors("\n");
        }
    }

    pub(crate) fn apply_autopair_plan(
        &mut self,
        plan: crate::features::autopairs::AutopairEditPlan,
        label: &str,
    ) {
        let primary_idx = self.active().cursors.primary_index();
        if !plan.tx.is_empty() {
            self.apply_tx(plan.tx, label, Assoc::After);
        }
        let max_len = self.active().rope.len_chars();
        let next: Vec<Cursor> = plan
            .next_cursors
            .into_iter()
            .map(|p| Cursor::point(p.min(max_len)))
            .collect();
        if !next.is_empty() {
            self.active_mut().cursors = CursorSet::from_cursors(
                next,
                primary_idx.min(self.active().cursors.len().saturating_sub(1)),
            );
        }
    }

    pub(crate) fn replace_cmp_span(
        &mut self,
        delete_before: usize,
        delete_after: usize,
        before_text: &str,
        after_text: &str,
    ) {
        let len = self.active().rope.len_chars();
        let combined = if after_text.is_empty() {
            before_text.to_string()
        } else {
            format!("{before_text}{after_text}")
        };
        let changes: Vec<Change> = self
            .active()
            .cursors
            .cursors()
            .iter()
            .map(|c| {
                let start = c.head.saturating_sub(delete_before);
                let end = (c.head + delete_after).min(len);
                Change::new(start, end, combined.clone())
            })
            .collect();
        self.apply_tx(Transaction::from_changes(changes), "complete", Assoc::After);
        let after_chars = after_text.chars().count();
        if after_chars > 0 {
            let primary_idx = self.active().cursors.primary_index();
            let next: Vec<Cursor> = self
                .active()
                .cursors
                .cursors()
                .iter()
                .map(|c| Cursor::point(c.head.saturating_sub(after_chars)))
                .collect();
            self.active_mut().cursors = CursorSet::from_cursors(next, primary_idx);
        }
    }

    pub(crate) async fn finish_cmp_confirm(&mut self, item: &crate::features::cmp::CompletionItem) {
        if !item.additional_text_edits.is_empty() {
            let changes: Vec<Change> = {
                let rope = &self.active().rope;
                item.additional_text_edits
                    .iter()
                    .map(|e| {
                        let from = Self::utf16_col_to_char_offset(rope, e.start_line, e.start_col);
                        let to = Self::utf16_col_to_char_offset(rope, e.end_line, e.end_col);
                        Change::new(from.min(to), from.max(to), e.new_text.clone())
                    })
                    .collect()
            };
            if !changes.is_empty() {
                self.apply_tx(
                    Transaction::from_changes(changes),
                    "complete additional",
                    Assoc::Before,
                );
            }
        }
        // `nvim-autopairs` cmp integration: append `()` after callable LSP completions
        let is_callable = item.source == "lsp"
            && (matches!(
                item.kind,
                vee_ui::CompletionKind::Function
                    | vee_ui::CompletionKind::Method
                    | vee_ui::CompletionKind::Constructor
            ) || item.label.ends_with("()")
                || item.detail.starts_with("fn(")
                || item.detail.starts_with("func(")
                || item.detail.starts_with("def ")
                || item.detail.contains("Function")
                || item.detail.contains("Method"));
        if is_callable
            && self.autopairs_active()
            && self.config.autopairs.cmp_confirm_parens
            && !item.insert_text.ends_with(')')
            && !item.insert_text.ends_with('(')
        {
            let rope = self.active().rope.clone();
            let cursors: Vec<Cursor> = self.active().cursors.cursors().to_vec();
            let cfg = self.config.autopairs.clone();
            let next_is_paren = cursors
                .first()
                .and_then(|c| (c.head < rope.len_chars()).then(|| rope.char(c.head)))
                == Some('(');
            if !next_is_paren {
                let plan =
                    crate::features::autopairs::plan_char_input(&rope, &cursors, '(', &cfg, |_| {
                        false
                    });
                self.apply_autopair_plan(plan, "autopair cmp");
            }
        }
        let is_dir_path = item.source == "path" && item.insert_text.ends_with('/');
        if is_dir_path && self.config.cmp.auto_trigger {
            self.trigger_cmp(false).await;
        }
    }

    // ========================================================================
    // Helpers
    // ========================================================================

    pub(crate) fn delete_word_backward_insert(&mut self) {
        let buf = self.active();
        let is_oil = Self::has_concealed_id_prefix(&buf.kind);
        let changes: Vec<Change> = buf
            .cursors
            .cursors()
            .iter()
            .filter_map(|c| {
                if c.head == 0 {
                    return None;
                }
                let mut prev = motion::word_backward_in_line(&buf.rope, c.head);
                if is_oil {
                    let line = buf.rope.char_to_line(c.head.min(buf.rope.len_chars()));
                    let prefix_len = Self::oil_line_prefix_len(&buf.rope, line);
                    if prefix_len > 0 {
                        let min_pos = buf.rope.line_to_char(line) + prefix_len;
                        if c.head <= min_pos {
                            return None;
                        }
                        prev = prev.max(min_pos);
                    }
                }
                if prev < c.head {
                    Some(Change::delete(prev, c.head))
                } else {
                    None
                }
            })
            .collect();
        self.apply_tx(
            Transaction::from_changes(changes),
            "delete word back",
            Assoc::Before,
        );
    }

    pub(crate) fn delete_word_forward_insert(&mut self) {
        let buf = self.active();
        let len = buf.rope.len_chars();
        let changes: Vec<Change> = buf
            .cursors
            .cursors()
            .iter()
            .filter_map(|c| {
                if c.head >= len {
                    return None;
                }
                let next = motion::move_word_forward(&buf.rope, c.head, 1, false);
                if next > c.head {
                    Some(Change::delete(c.head, next))
                } else {
                    None
                }
            })
            .collect();
        self.apply_tx(
            Transaction::from_changes(changes),
            "delete word forward",
            Assoc::Before,
        );
    }
}
