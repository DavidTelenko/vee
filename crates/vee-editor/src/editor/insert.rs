use super::*;

impl Editor {
    /// Computes how many characters `<Backspace>` in Insert mode should delete:
    /// when `soft_tab_w > 1` and the character immediately before `head` is a space,
    /// deletes consecutive spaces back to the previous tab stop (matching Neovim's `softtabstop`).
    pub(super) fn soft_tab_backspace_len(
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

    pub(super) async fn handle_insert_key(&mut self, key: KeyEvent) {
        // Handle pending insert-mode surround (`<C-g>s{ch}`, `<C-g>S{ch}`)
        match self.pending.clone() {
            Pending::InsertCtrlG => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('u') => {
                        // Neovim `<C-g>u`: break current undo sequence inside Insert mode
                        self.active_mut().break_undo_group();
                        return;
                    }
                    KeyCode::Char('s') if self.config.surround.enabled => {
                        self.pending = Pending::SurroundInsert { linewise: false };
                        return;
                    }
                    KeyCode::Char('S') if self.config.surround.enabled => {
                        self.pending = Pending::SurroundInsert { linewise: true };
                        return;
                    }
                    _ => {}
                }
                return;
            }
            Pending::SurroundInsert { linewise } => {
                self.pending = Pending::None;
                if let KeyCode::Char(ch) = key.code {
                    self.apply_surround_insert(ch, linewise);
                }
                return;
            }
            _ => {}
        }

        // Unmapped in Neovim config (`<F1>`, `<C-k>`, `<C-j>`)
        if key.code == KeyCode::F(1) {
            return;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            if key.code == KeyCode::Char('g') {
                self.pending = Pending::InsertCtrlG;
                return;
            }
            if key.modifiers.contains(KeyModifiers::SHIFT)
                && matches!(key.code, KeyCode::Char('w') | KeyCode::Char('W'))
            {
                self.active_mut().end_undo_group();
                self.mode = Mode::Normal;
                self.execute_ex_command("q").await;
                return;
            }
            match key.code {
                KeyCode::Char('k') | KeyCode::Char('j') => return,
                KeyCode::Char('W') => {
                    self.active_mut().end_undo_group();
                    self.mode = Mode::Normal;
                    self.execute_ex_command("q").await;
                    return;
                }
                // `<C-h>` / `<C-BS>` / `<C-w>` -> delete word backward (Neovim `i_CTRL-W`)
                KeyCode::Char('h')
                | KeyCode::Char('H')
                | KeyCode::Backspace
                | KeyCode::Char('w') => {
                    self.delete_word_backward_insert();
                    return;
                }
                // `<C-d>` -> delete word forward (keymaps.lua)
                KeyCode::Char('d') | KeyCode::Char('D') => {
                    self.delete_word_forward_insert();
                    return;
                }
                KeyCode::Char(' ') => {
                    self.trigger_cmp(true).await;
                    return;
                }
                KeyCode::Left => {
                    self.active_mut().break_undo_group();
                    self.move_all_cursors(|rope, c| {
                        motion::move_word_backward(rope, c.head, 1, false)
                    });
                    return;
                }
                KeyCode::Right => {
                    self.active_mut().break_undo_group();
                    self.move_all_cursors(|rope, c| {
                        motion::move_word_forward(rope, c.head, 1, false)
                    });
                    return;
                }
                _ => {}
            }
        }
        if key.modifiers.contains(KeyModifiers::ALT) {
            match key.code {
                // Insert-mode navigation (keymaps.lua) — breaks undo sequence per `:help ins-undo`
                KeyCode::Char('h') => {
                    self.active_mut().break_undo_group();
                    self.move_all_cursors(|rope, c| motion::move_left(rope, c.head, 1));
                    return;
                }
                KeyCode::Char('l') => {
                    self.active_mut().break_undo_group();
                    self.move_all_cursors(|rope, c| motion::move_right(rope, c.head, 1, true));
                    return;
                }
                KeyCode::Char('k') => {
                    self.active_mut().break_undo_group();
                    self.move_vertical(false, 1, false, true, true);
                    return;
                }
                KeyCode::Char('j') => {
                    self.active_mut().break_undo_group();
                    self.move_vertical(true, 1, false, true, true);
                    return;
                }
                KeyCode::Char('b') => {
                    self.active_mut().break_undo_group();
                    self.move_all_cursors(|rope, c| {
                        motion::move_word_backward(rope, c.head, 1, false)
                    });
                    return;
                }
                KeyCode::Char('w') => {
                    self.active_mut().break_undo_group();
                    self.move_all_cursors(|rope, c| {
                        motion::move_word_forward(rope, c.head, 1, false)
                    });
                    return;
                }
                // `<A-BS>` -> delete word backward
                KeyCode::Backspace => {
                    self.delete_word_backward_insert();
                    return;
                }
                // `<A-i>` -> manually trigger inline completion (cmp.lua)
                KeyCode::Char('i') => {
                    self.trigger_cmp(true).await;
                    return;
                }
                // `<A-s>` -> save (noa update)
                KeyCode::Char('s') => {
                    if self.active().dirty {
                        self.save_active_buffer(None).await;
                    }
                    return;
                }
                _ => {}
            }
        }

        match (key.modifiers, key.code) {
            (_, KeyCode::Esc) => {
                self.active_mut().end_undo_group();
                self.mode = Mode::Normal;
                self.finish_edit_recording();
                self.cmp = None;
                self.overlay = None;
                // Neovim convention: leaving Insert mode steps cursor 1 left if not at line start
                self.move_all_cursors(|rope, c| motion::move_left(rope, c.head, 1));
                self.clamp_normal_cursors();
            }
            (_, KeyCode::Left) => {
                self.active_mut().break_undo_group();
                self.move_all_cursors(|rope, c| motion::move_left(rope, c.head, 1));
            }
            (_, KeyCode::Right) => {
                self.active_mut().break_undo_group();
                self.move_all_cursors(|rope, c| motion::move_right(rope, c.head, 1, true));
            }
            (_, KeyCode::Up) => {
                self.active_mut().break_undo_group();
                self.move_vertical(false, 1, false, true, true);
            }
            (_, KeyCode::Down) => {
                self.active_mut().break_undo_group();
                self.move_vertical(true, 1, false, true, true);
            }
            (_, KeyCode::Home) => {
                self.active_mut().break_undo_group();
                self.move_all_cursors(|rope, c| {
                    let line = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_start_char(rope, line)
                });
            }
            (_, KeyCode::End) => {
                self.active_mut().break_undo_group();
                self.move_all_cursors(|rope, c| {
                    let line = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_last_char(rope, line, true)
                });
            }
            (_, KeyCode::Enter) => {
                self.insert_newline_at_cursors("autopair enter");
            }
            (_, KeyCode::Tab) => {
                let spaces = " ".repeat(self.config.tab_size);
                self.insert_text_at_all_cursors(&spaces);
            }
            (_, KeyCode::Backspace) => {
                let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                let pair_tx = if self.autopairs_active() && self.config.autopairs.map_bs {
                    let rope = &self.active().rope;
                    let cursors = self.active().cursors.cursors();
                    crate::autopairs::plan_backspace_pair(rope, cursors, |line| {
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
                        crate::autopairs::detect_indent_unit(rope, self.config.tab_size);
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
                            let del = Self::soft_tab_backspace_len(
                                rope, c.head, line_start, min_pos, soft_tab_w,
                            );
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
            (_, KeyCode::Char(c)) => {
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
                    crate::autopairs::plan_autotag_close(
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
                        crate::autopairs::plan_char_input(&rope, &cursors, c, &cfg, |char_pos| {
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
            _ => {}
        }
    }

    pub(super) fn insert_text_at_all_cursors(&mut self, text: &str) {
        let changes: Vec<Change> = self
            .active()
            .cursors
            .cursors()
            .iter()
            .map(|c| Change::insert(c.head, text))
            .collect();
        self.apply_tx(Transaction::from_changes(changes), "insert", Assoc::After);
    }

    pub(super) fn handle_replace_key(&mut self, key: KeyEvent) {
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
            let ctx = crate::cmp::CompletionContext {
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
                crate::cmp::collect_completions(&self.config.cmp, &ctx),
                crate::cmp::active_completion_prefix(&buf.rope, line, col),
            )
        };

        if items.is_empty() {
            self.cmp = None;
        } else {
            let mut next = crate::cmp::CmpState::new(items, prefix, line, col);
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
        let word_len = crate::cmp::active_completion_prefix(&self.active().rope, line, col)
            .chars()
            .count();

        if (lsp_enabled || spell_enabled)
            && let Some(path) = self.active().kind.file_path().map(PathBuf::from)
        {
            let mut lsp_clients: Vec<Arc<LspClient>> = Vec::new();
            let mut spell_clients: Vec<Arc<LspClient>> = Vec::new();
            for (sid, client) in self.clients_for_buffer(bid) {
                if sid == "vee-spell" {
                    if spell_enabled && (manual || word_len >= spell_min_kw) {
                        spell_clients.push(client);
                    }
                } else if lsp_enabled {
                    lsp_clients.push(client);
                }
            }
            if !lsp_clients.is_empty() || !spell_clients.is_empty() {
                let (tx, rx) = tokio::sync::oneshot::channel();
                self.cmp_lsp_pending = Some((bid, ver, line, col, manual, rx));
                tokio::spawn(async move {
                    let mut lsp_handles = Vec::with_capacity(lsp_clients.len());
                    for client in lsp_clients {
                        let p = path.clone();
                        lsp_handles.push(tokio::spawn(async move {
                            client.completion(&p, line, col).await.unwrap_or_default()
                        }));
                    }
                    let mut spell_handles = Vec::with_capacity(spell_clients.len());
                    for client in spell_clients {
                        let p = path.clone();
                        spell_handles.push(tokio::spawn(async move {
                            client.completion(&p, line, col).await.unwrap_or_default()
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

    pub(super) fn autopairs_active(&self) -> bool {
        self.config.autopairs.enabled
            && !(self.config.autopairs.disable_in_oil
                && matches!(self.active().kind, BufferKind::Oil(_)))
    }

    /// Returns `true` when `[autotag]` is enabled and applies to the active buffer's language/path.
    pub(super) fn autotag_active(&self) -> bool {
        let buf = self.active();
        if buf.readonly || matches!(buf.kind, BufferKind::Oil(_)) {
            return false;
        }
        self.config
            .autotag
            .applies_to(buf.language.as_deref(), buf.kind.file_path())
    }

    pub(super) fn insert_newline_at_cursors(&mut self, label: &str) {
        if self.autopairs_active() && self.config.autopairs.map_cr {
            let id = self.active_buffer;
            let rope = self.active().rope.clone();
            let cursors: Vec<Cursor> = self.active().cursors.cursors().to_vec();
            let tab_size = self.config.tab_size;
            let check_ts = self.config.autopairs.check_ts;
            let language = self.active().language.clone();
            let plan = crate::autopairs::plan_enter(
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

    pub(super) fn apply_autopair_plan(
        &mut self,
        plan: crate::autopairs::AutopairEditPlan,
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

    pub(super) fn replace_cmp_text(&mut self, replace_len: usize, text: &str) {
        let changes: Vec<Change> = self
            .active()
            .cursors
            .cursors()
            .iter()
            .map(|c| {
                let start = c.head.saturating_sub(replace_len);
                Change::new(start, c.head, text.to_string())
            })
            .collect();
        self.apply_tx(Transaction::from_changes(changes), "complete", Assoc::After);
    }

    pub(super) async fn finish_cmp_confirm(&mut self, item: &crate::cmp::CompletionItem) {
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
                let plan = crate::autopairs::plan_char_input(&rope, &cursors, '(', &cfg, |_| false);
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

    pub(super) fn delete_word_backward_insert(&mut self) {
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

    pub(super) fn delete_word_forward_insert(&mut self) {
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
