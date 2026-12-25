use super::*;

impl Editor {
    /// Layout-independent key event entry point (supports Kitty `base_layout_key` + fallback).
    pub async fn handle_key_input(&mut self, input: crate::keyboard::KeyInput) {
        let expects_literal_char = self.pending_prompt.is_none()
            && (self.finder.is_some()
                || matches!(
                    self.mode,
                    Mode::Insert
                        | Mode::Replace
                        | Mode::Command(
                            CmdKind::SearchForward
                                | CmdKind::SearchBackward
                                | CmdKind::HopPattern { .. }
                                | CmdKind::MulticursorMatch { .. }
                        )
                )
                || matches!(
                    self.pending,
                    Pending::FindChar { .. } | Pending::ReplaceChar | Pending::HopChar1 { .. }
                ));
        let has_cmd_modifier = input
            .event
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        let key = if !expects_literal_char || has_cmd_modifier {
            crate::keyboard::resolve_command_key(input)
        } else {
            input.event
        };
        self.handle_key_resolved(key).await;
    }

    /// Main key event dispatcher (strictly Neovim modal philosophy).
    pub async fn handle_key(&mut self, key: KeyEvent) {
        self.handle_key_input(crate::keyboard::KeyInput::from(key))
            .await;
    }

    pub(super) async fn handle_key_resolved(&mut self, key: KeyEvent) {
        // 0. Blocking choice prompt (`W12`, write conflict) swallows every key
        if self.handle_prompt_key(key).await {
            return;
        }

        // 0. Active `hop.nvim` jump session intercepts keys first
        if self.hop.is_some() {
            self.handle_hop_key(key);
            return;
        }

        // 1. Oil confirmation modal takes priority
        if let Some((_oil_buf_id, ops)) = self.pending_oil_ops.take() {
            match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                    self.overlay = None;
                    match execute_operations(&ops) {
                        Ok(()) => {
                            self.status_message =
                                format!("oil: applied {} filesystem operation(s)", ops.len());
                            self.update_moved_buffers(&ops);
                            self.remove_deleted_buffers(&ops);
                            self.refresh_all_oil_buffers();
                        }
                        Err(e) => {
                            let msg = format!("oil error: {e}");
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
                        }
                    }
                }
                _ => {
                    self.overlay = None;
                    self.status_message = "oil: cancelled".to_string();
                }
            }
            return;
        }

        // 1b. Oil error modal (no pending_oil_ops): dismiss on any key without executing anything
        if matches!(self.overlay, Some(Overlay::Confirm { .. })) {
            self.overlay = None;
            return;
        }

        // 2. Active Telescope/fff finder modal
        if self.finder.is_some() {
            self.handle_finder_key(key).await;
            return;
        }

        // 2b. Active Grapple quick-list menu
        if self.grapple_menu.is_some() {
            self.handle_grapple_key(key).await;
            return;
        }

        // 2c. Active LSP code-action picker menu
        if self.code_action_menu.is_some() {
            self.handle_code_action_menu_key(key).await;
            return;
        }

        // 3. Active Popup overlay (Esc/q/Alt+o/Ctrl+o dismisses)
        if matches!(self.overlay, Some(Overlay::Popup { .. }))
            && (matches!(key.code, KeyCode::Esc | KeyCode::Char('q'))
                || (key
                    .modifiers
                    .intersects(KeyModifiers::ALT | KeyModifiers::CONTROL)
                    && key.code == KeyCode::Char('o')))
        {
            self.overlay = None;
            return;
        }

        // 3b. Active "on cursor" popup:
        // - LspRename floating buffer input: `<CR>` in Insert/Normal confirms and applies rename
        if self
            .cursor_popup
            .as_ref()
            .is_some_and(|p| p.kind == CursorPopupKind::LspRename && p.focused)
            && matches!(self.mode, Mode::Insert | Mode::Normal)
            && self.pending == Pending::None
            && self.pending_custom_keys.is_empty()
            && key.code == KeyCode::Enter
        {
            self.lsp_rename_confirm().await;
            return;
        }
        // - Esc/q in Normal mode dismisses (both unfocused and focused)
        if self.cursor_popup.is_some()
            && self.mode == Mode::Normal
            && self.pending == Pending::None
            && self.pending_custom_keys.is_empty()
            && matches!(key.code, KeyCode::Esc | KeyCode::Char('q'))
        {
            self.dismiss_cursor_popup();
            return;
        }

        // 4. Inline `nvim-cmp` completion popup in Insert mode
        if self.mode == Mode::Insert && self.cmp.is_some() {
            let is_next = key.code == KeyCode::Down
                || (key.modifiers.contains(KeyModifiers::ALT) && key.code == KeyCode::Char('j'))
                || (key.modifiers.contains(KeyModifiers::CONTROL)
                    && key.code == KeyCode::Char('n'));
            let is_prev = key.code == KeyCode::Up
                || (key.modifiers.contains(KeyModifiers::ALT) && key.code == KeyCode::Char('k'))
                || (key.modifiers.contains(KeyModifiers::CONTROL)
                    && key.code == KeyCode::Char('p'));
            let is_tab_confirm = key.code == KeyCode::Tab
                || (key.modifiers.contains(KeyModifiers::CONTROL)
                    && key.code == KeyCode::Char('y'));
            let is_enter = key.code == KeyCode::Enter;
            let is_abort =
                key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('e');

            if is_next || is_prev {
                let step = self.cmp.as_mut().and_then(|cmp| {
                    let len = cmp.items.len();
                    if len == 0 {
                        return None;
                    }
                    let next_idx = if is_next {
                        (cmp.selected + 1) % len
                    } else if cmp.selected == 0 {
                        len - 1
                    } else {
                        cmp.selected - 1
                    };
                    let replace_len = cmp.active_len;
                    let insert_text = cmp.items[next_idx].insert_text.clone();
                    cmp.selected = next_idx;
                    cmp.inserted = true;
                    cmp.active_len = insert_text.chars().count();
                    Some((replace_len, insert_text))
                });
                if let Some((replace_len, insert_text)) = step {
                    self.replace_cmp_text(replace_len, &insert_text);
                }
                return;
            }
            if is_tab_confirm {
                if let Some(cmp) = self.cmp.take()
                    && let Some(item) = cmp.items.get(cmp.selected)
                {
                    if !cmp.inserted {
                        self.replace_cmp_text(cmp.active_len, &item.insert_text);
                    }
                    self.finish_cmp_confirm(item).await;
                }
                return;
            }
            if is_enter {
                let was_inserted = self.cmp.as_ref().is_some_and(|c| c.inserted);
                if was_inserted {
                    if let Some(cmp) = self.cmp.take()
                        && let Some(item) = cmp.items.get(cmp.selected)
                    {
                        self.finish_cmp_confirm(item).await;
                    }
                    return;
                }
                // Preselected but not yet inserted (`noinsert`): dismiss popup and insert newline normally
                self.cmp = None;
            }
            if is_abort {
                if let Some(cmp) = self.cmp.take()
                    && cmp.inserted
                {
                    self.replace_cmp_text(cmp.active_len, &cmp.prefix);
                }
                return;
            }
            if key.code == KeyCode::Esc {
                self.cmp = None;
            }
        }

        // Record keys for dot-repeat if currently recording an edit
        if self.recording_edit {
            self.current_edit_keys.push(key);
        }

        // Check layered keymap overlays (user buffer-local -> special buffer -> user global)
        // before built-in dispatch. Allow count-prefixed non-digit keys to hit Fugitive overlays
        // (e.g. `2~`, `3)`, `2X`) while digits continue accumulating `self.count`.
        let count_allows_overlay = self.count.is_none()
            || (self.is_fugitive_buffer()
                && !matches!(key.code, KeyCode::Char('0'..='9'))
                && self.pending_custom_keys.is_empty());
        if self.pending == Pending::None
            && count_allows_overlay
            && self.active_register.is_none()
            && self.has_custom_keymaps_for_current_mode()
        {
            if !self.pending_custom_keys.is_empty()
                && key.code == KeyCode::Esc
                && key.modifiers.is_empty()
            {
                self.pending_custom_keys.clear();
                self.update_pending_timestamp();
                return;
            }
            let combo = KeyCombo::from_event(key);
            self.pending_custom_keys.push((combo, key));
            let combos: Vec<KeyCombo> = self.pending_custom_keys.iter().map(|(c, _)| *c).collect();
            match self.lookup_custom_keymap(&combos) {
                LookupResult::Matched(action) => {
                    self.pending_custom_keys.clear();
                    self.execute_key_action(action).await;
                    self.update_pending_timestamp();
                    self.clamp_oil_cursors();
                    self.maybe_auto_dismiss_cursor_popup();
                    return;
                }
                LookupResult::Pending => {
                    self.update_pending_timestamp();
                    return;
                }
                LookupResult::NoMatch => {
                    let buffered: Vec<KeyEvent> = self
                        .pending_custom_keys
                        .drain(..)
                        .map(|(_, ev)| ev)
                        .collect();
                    for ev in buffered {
                        self.dispatch_builtin_key(ev).await;
                        self.clamp_oil_cursors();
                    }
                    self.maybe_auto_dismiss_cursor_popup();
                    return;
                }
            }
        }

        self.dispatch_builtin_key(key).await;
        self.clamp_oil_cursors();
        self.maybe_auto_dismiss_cursor_popup();
    }

    pub(super) async fn dispatch_builtin_key(&mut self, key: KeyEvent) {
        let prev_mode = self.mode;
        match self.mode {
            Mode::Normal => self.handle_normal_key(key).await,
            Mode::Insert => self.handle_insert_key(key).await,
            Mode::Visual | Mode::VisualLine | Mode::VisualBlock => {
                self.handle_visual_key(key).await
            }
            Mode::Replace => self.handle_replace_key(key),
            Mode::Command(kind) => self.handle_command_key(key, kind).await,
        }
        if matches!(self.mode, Mode::Insert | Mode::Replace) && !self.active().is_modifiable() {
            self.mode = Mode::Normal;
            self.status_message = "Cannot make changes, buffer is not modifiable".into();
        }
        if self.mode != prev_mode {
            self.on_mode_changed(prev_mode, self.mode);
        }
        self.update_pending_timestamp();
    }

    pub(super) fn update_pending_timestamp(&mut self) {
        let is_pending = self.pending != Pending::None || !self.pending_custom_keys.is_empty();
        if is_pending {
            if self.pending_since.is_none() {
                self.pending_since = Some(std::time::Instant::now());
            }
        } else {
            self.pending_since = None;
        }
    }

    /// Returns the prioritized keymap overlay layers active for the current mode and buffer
    /// (highest priority first: user buffer-local override -> built-in special buffer overlay
    /// -> user global override).
    pub(super) fn active_keymap_layers(
        &self,
        seq: Option<&[KeyCombo]>,
    ) -> ([Option<&KeyTrie>; 3], usize) {
        let mut layers: [Option<&KeyTrie>; 3] = [None, None, None];
        let mut len = 0;

        let active = self.active();
        let spec = self.special_buffers.for_kind(&active.kind);
        let bypassed = match (spec, seq) {
            (Some(s), Some(combos)) => s.should_bypass_key(combos, active),
            _ => false,
        };

        match self.mode {
            Mode::Normal => {
                if !bypassed {
                    let user_buf = match active.kind.special_type() {
                        Some(SpecialBufferType::Oil) => Some(&self.keymaps.oil),
                        Some(SpecialBufferType::UndoTree) => Some(&self.keymaps.undotree),
                        Some(SpecialBufferType::Quickfix) => Some(&self.keymaps.quickfix),
                        Some(
                            SpecialBufferType::GitStatus
                            | SpecialBufferType::GitDiff
                            | SpecialBufferType::GitBlame
                            | SpecialBufferType::GitLog
                            | SpecialBufferType::GitObject
                            | SpecialBufferType::GitGrep,
                        ) => Some(&self.keymaps.fugitive),
                        _ => None,
                    };
                    if let Some(t) = user_buf
                        && !t.is_empty()
                    {
                        layers[len] = Some(t);
                        len += 1;
                    }
                    if let Some(s) = spec
                        && !s.normal_keymap().is_empty()
                    {
                        layers[len] = Some(s.normal_keymap());
                        len += 1;
                    }
                }
                if !self.keymaps.normal.is_empty() {
                    layers[len] = Some(&self.keymaps.normal);
                    len += 1;
                }
            }
            Mode::Insert => {
                if !self.keymaps.insert.is_empty() {
                    layers[len] = Some(&self.keymaps.insert);
                    len += 1;
                }
            }
            Mode::Visual | Mode::VisualLine | Mode::VisualBlock => {
                if !bypassed
                    && let Some(s) = spec
                    && !s.visual_keymap().is_empty()
                {
                    layers[len] = Some(s.visual_keymap());
                    len += 1;
                }
                if !self.keymaps.visual.is_empty() {
                    layers[len] = Some(&self.keymaps.visual);
                    len += 1;
                }
            }
            _ => {}
        }
        (layers, len)
    }

    pub(crate) fn custom_keymap_children(
        &self,
        prefix: &[KeyCombo],
    ) -> Vec<(KeyCombo, Option<KeyAction>)> {
        let (layers, len) = self.active_keymap_layers(Some(prefix));
        let mut refs: [&KeyTrie; 3] = [&self.keymaps.normal; 3];
        for i in 0..len {
            refs[i] = layers[i].unwrap();
        }
        KeyTrie::children_layered(&refs[..len], prefix)
    }

    pub(super) fn has_custom_keymaps_for_current_mode(&self) -> bool {
        let (_, len) = self.active_keymap_layers(None);
        len > 0
    }

    pub(super) fn lookup_custom_keymap(&self, seq: &[KeyCombo]) -> LookupResult {
        let (layers, len) = self.active_keymap_layers(Some(seq));
        if len == 0 {
            return LookupResult::NoMatch;
        }
        let mut refs: [&KeyTrie; 3] = [&self.keymaps.normal; 3];
        for i in 0..len {
            refs[i] = layers[i].unwrap();
        }
        let mut start = 0;
        while start < len {
            let res = KeyTrie::lookup_layered(&refs[start..len], seq);
            if self.is_fugitive_buffer()
                && start == 0
                && std::ptr::eq(refs[0], &self.keymaps.fugitive)
                && let LookupResult::Matched(
                    KeyAction::CmdlinePrefill(ref tpl) | KeyAction::ExCommand(ref tpl),
                ) = res
                && (tpl.contains('<') || tpl.contains('{'))
                && self.expand_fugitive_template(tpl).is_err()
            {
                // Template doesn't apply on this line (e.g. `<commit>` on a file line):
                // fall through to built-in SpecialBuffer overlay & global layers.
                start += 1;
                continue;
            }
            return res;
        }
        LookupResult::NoMatch
    }

    pub(super) fn execute_key_action<'a>(
        &'a mut self,
        action: KeyAction,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + 'a>> {
        Box::pin(async move {
            let is_visual = matches!(
                self.mode,
                Mode::Visual | Mode::VisualLine | Mode::VisualBlock
            );
            let is_insert = self.mode == Mode::Insert;
            match action {
                KeyAction::NoOp => {}
                KeyAction::ExCommand(cmd) => {
                    if self.is_fugitive_buffer() || cmd.contains('<') || cmd.contains('{') {
                        match self.expand_fugitive_template(&cmd) {
                            Ok(expanded) => self.execute_ex_command(&expanded).await,
                            Err(err) => self.status_message = err,
                        }
                    } else {
                        self.execute_ex_command(&cmd).await;
                    }
                }
                KeyAction::CmdlinePrefill(template) => {
                    match self.expand_fugitive_template(&template) {
                        Ok(expanded) => self.populate_ex_cmdline(&expanded),
                        Err(err) => self.status_message = err,
                    }
                }
                KeyAction::Sequence(actions) => {
                    for act in actions {
                        self.execute_key_action(act).await;
                    }
                }
                KeyAction::Fugitive(act) => self.execute_fugitive_action(act).await,
                KeyAction::NormalMode => {
                    if self.mode == Mode::Insert {
                        self.active_mut().end_undo_group();
                        self.mode = Mode::Normal;
                        self.finish_edit_recording();
                        self.cmp = None;
                        self.overlay = None;
                        self.move_all_cursors(|rope, c| motion::move_left(rope, c.head, 1));
                    } else {
                        self.mode = Mode::Normal;
                        self.active_mut().cursors.collapse_selections();
                    }
                }
                KeyAction::SaveIfModified => {
                    if self.active().dirty {
                        self.save_active_buffer(None).await;
                    }
                }
                KeyAction::Quit => self.execute_ex_command("q").await,
                KeyAction::Undo => {
                    if !self.active_mut().undo() {
                        self.status_message = "Already at oldest change".into();
                    } else {
                        self.resync_after_undo();
                    }
                }
                KeyAction::Redo => {
                    if !self.active_mut().redo() {
                        self.status_message = "Already at newest change".into();
                    } else {
                        self.resync_after_undo();
                    }
                }
                KeyAction::MoveLeft => {
                    if is_visual {
                        self.move_visual_heads(|rope, c| motion::move_left(rope, c.head, 1));
                    } else {
                        self.move_all_cursors(|rope, c| motion::move_left(rope, c.head, 1));
                    }
                }
                KeyAction::MoveRight => {
                    if is_visual {
                        self.move_visual_heads(|rope, c| {
                            motion::move_right(rope, c.head, 1, false)
                        });
                    } else {
                        self.move_all_cursors(|rope, c| {
                            motion::move_right(rope, c.head, 1, is_insert)
                        });
                    }
                }
                KeyAction::MoveUp => {
                    self.move_vertical(false, 1, is_visual, is_insert && !is_visual, true);
                }
                KeyAction::MoveDown => {
                    self.move_vertical(true, 1, is_visual, is_insert && !is_visual, true);
                }
                KeyAction::MoveWordForward => {
                    if is_visual {
                        self.move_visual_heads(|rope, c| {
                            motion::move_word_forward(rope, c.head, 1, false)
                        });
                    } else {
                        self.move_all_cursors(|rope, c| {
                            motion::move_word_forward(rope, c.head, 1, false)
                        });
                    }
                }
                KeyAction::MoveWordBackward => {
                    if is_visual {
                        self.move_visual_heads(|rope, c| {
                            motion::move_word_backward(rope, c.head, 1, false)
                        });
                    } else {
                        self.move_all_cursors(|rope, c| {
                            motion::move_word_backward(rope, c.head, 1, false)
                        });
                    }
                }
                KeyAction::SpiderW => {
                    let opts = self.config.spider.to_options();
                    if is_visual {
                        self.move_visual_heads(|rope, c| {
                            motion::spider_move_w(rope, c.head, 1, opts)
                        });
                    } else {
                        self.move_all_cursors(|rope, c| {
                            motion::spider_move_w(rope, c.head, 1, opts)
                        });
                    }
                }
                KeyAction::SpiderE => {
                    let opts = self.config.spider.to_options();
                    if is_visual {
                        self.move_visual_heads(|rope, c| {
                            motion::spider_move_e(rope, c.head, 1, opts)
                        });
                    } else {
                        self.move_all_cursors(|rope, c| {
                            motion::spider_move_e(rope, c.head, 1, opts)
                        });
                    }
                }
                KeyAction::SpiderB => {
                    let opts = self.config.spider.to_options();
                    if is_visual {
                        self.move_visual_heads(|rope, c| {
                            motion::spider_move_b(rope, c.head, 1, opts)
                        });
                    } else {
                        self.move_all_cursors(|rope, c| {
                            motion::spider_move_b(rope, c.head, 1, opts)
                        });
                    }
                }
                KeyAction::SpiderGe => {
                    let opts = self.config.spider.to_options();
                    if is_visual {
                        self.move_visual_heads(|rope, c| {
                            motion::spider_move_ge(rope, c.head, 1, opts)
                        });
                    } else {
                        self.move_all_cursors(|rope, c| {
                            motion::spider_move_ge(rope, c.head, 1, opts)
                        });
                    }
                }
                KeyAction::HopWord => self.start_hop_word(is_visual),
                KeyAction::HopChar1 => {
                    self.pending = Pending::HopChar1 {
                        for_visual: is_visual,
                    };
                    self.status_message = "Hop char: ".into();
                }
                KeyAction::HopLine => self.start_hop_lines(is_visual),
                KeyAction::HopPattern => {
                    self.cmd_clear_input();
                    self.mode = Mode::Command(CmdKind::HopPattern {
                        for_visual: is_visual,
                    });
                }
                KeyAction::GotoLineStart => {
                    let f = |rope: &ropey::Rope, c: &mut Cursor| {
                        c.sticky_col = None;
                        let l = rope.char_to_line(c.head.min(rope.len_chars()));
                        motion::line_start_char(rope, l)
                    };
                    if is_visual {
                        self.move_visual_heads(f);
                    } else {
                        self.move_all_cursors(f);
                    }
                }
                KeyAction::GotoFirstNonBlank => {
                    let f = |rope: &ropey::Rope, c: &mut Cursor| {
                        c.sticky_col = None;
                        let l = rope.char_to_line(c.head.min(rope.len_chars()));
                        motion::line_first_non_blank(rope, l)
                    };
                    if is_visual {
                        self.move_visual_heads(f);
                    } else {
                        self.move_all_cursors(f);
                    }
                }
                KeyAction::GotoLineEnd => {
                    let f = |rope: &ropey::Rope, c: &mut Cursor| {
                        c.sticky_col = None;
                        let l = rope.char_to_line(c.head.min(rope.len_chars()));
                        motion::line_last_char(rope, l, is_insert)
                    };
                    if is_visual {
                        self.move_visual_heads(f);
                    } else {
                        self.move_all_cursors(f);
                    }
                }
                KeyAction::MatchBracket => {
                    self.move_cursors_to_matching_bracket(is_visual);
                }
                KeyAction::HalfPageUp => self.half_page_scroll(false, is_visual),
                KeyAction::HalfPageDown => self.half_page_scroll(true, is_visual),
                KeyAction::CenterCursor => self.scroll_cursor_viewport(0),
                KeyAction::JumpBack => self.jump_back(),
                KeyAction::JumpForward => self.jump_forward(),
                KeyAction::BufferPrev => self.buffer_prev(),
                KeyAction::BufferNext => self.buffer_next(),
                KeyAction::OpenFileUnderCursor => self.open_file_under_cursor().await,
                KeyAction::DeleteWordBackward => self.delete_word_backward_insert(),
                KeyAction::DeleteWordForward => self.delete_word_forward_insert(),
                KeyAction::VisualPasteNoYank => self.visual_paste_no_yank(),
                KeyAction::OpenOil => self.open_oil_parent_of_active(),
                KeyAction::OilSelect => {
                    self.oil_select_at_cursor(None).await;
                }
                KeyAction::OilSelectVsplit => {
                    self.oil_select_at_cursor(Some(SplitDirection::Vertical))
                        .await;
                }
                KeyAction::OilSelectSplit => {
                    self.oil_select_at_cursor(Some(SplitDirection::Horizontal))
                        .await;
                }
                KeyAction::OilParent => self.open_oil_parent_of_active(),
                KeyAction::OilOpenCwd => {
                    let show = self
                        .oil_views
                        .get(&self.active_buffer)
                        .map(|v| v.show_hidden)
                        .unwrap_or(true);
                    let root = self.workspace_root.clone();
                    let _ = self.open_oil(&root, show);
                }
                KeyAction::OilCd => {
                    if let BufferKind::Oil(dir) = self.active().kind.clone() {
                        self.set_workspace_root(dir);
                    }
                }
                KeyAction::OilUnpack => self.oil_unpack_at_cursor(),
                KeyAction::OilArchive => self.oil_archive_at_cursor(None),
                KeyAction::OilRefresh => {
                    if matches!(self.active().kind, BufferKind::Oil(_)) {
                        let _ = self.refresh_oil_buffer(self.active_buffer);
                        self.clamp_oil_cursors();
                        self.status_message = "oil: refreshed".into();
                    }
                }
                KeyAction::OilClose => {
                    if let Some(prev) = self.previous_buffer {
                        self.switch_buffer(prev);
                    }
                }
                KeyAction::OilToggleHidden => {
                    if let BufferKind::Oil(dir) = self.active().kind.clone() {
                        let show = !self
                            .oil_views
                            .get(&self.active_buffer)
                            .map(|v| v.show_hidden)
                            .unwrap_or(true);
                        let _ = self.open_oil(&dir, show);
                    }
                }
                KeyAction::OilHelp => self.show_oil_help(),
                KeyAction::OpenExternal => self.open_target_externally(),
                KeyAction::ImageZoomIn => self.adjust_active_image_zoom(Some(0.25)),
                KeyAction::ImageZoomOut => self.adjust_active_image_zoom(Some(-0.25)),
                KeyAction::ImageZoomReset => self.adjust_active_image_zoom(None),
                KeyAction::ImageReload => {
                    self.reload_buffer(self.active_buffer, true);
                }
                KeyAction::ImageClose => {
                    if self.windows.window_count() > 1 {
                        self.window_close();
                    } else if let Some(prev) = self.previous_buffer {
                        self.switch_buffer(prev);
                    } else {
                        self.open_oil_parent_of_active();
                    }
                }
                KeyAction::FindFiles => self.open_finder(PickerKind::FindFiles),
                KeyAction::LiveGrep => self.open_finder(PickerKind::LiveGrep),
                KeyAction::LiveGrepSelection => {
                    let sel = self.visual_primary_selection_text();
                    self.mode = Mode::Normal;
                    self.active_mut().cursors.collapse_selections();
                    self.open_finder_with_query(PickerKind::LiveGrep, &sel);
                }
                KeyAction::FindBuffers => self.open_finder(PickerKind::Buffers),
                KeyAction::FindDiagnostics => self.open_finder(PickerKind::Diagnostics),
                KeyAction::FindErrors => self.open_finder(PickerKind::Errors),
                KeyAction::FindDocumentSymbols => self.lsp_document_symbols().await,
                KeyAction::FindGitCommits => self.open_finder(PickerKind::GitCommits),
                KeyAction::FindCurrentBuffer => self.open_finder(PickerKind::CurrentBuffer),
                KeyAction::ToggleGitStatus => self.toggle_git_status(),
                KeyAction::ToggleGitDiff => {
                    if matches!(self.active().kind, BufferKind::GitDiff { .. }) {
                        if let Some(prev) = self.previous_buffer {
                            self.switch_buffer(prev);
                        }
                    } else {
                        self.execute_ex_command("git diff").await;
                    }
                }
                KeyAction::GitPreviewHunk => self.git_preview_current_hunk(),
                KeyAction::GitStageHunk => self.git_stage_current_hunk(),
                KeyAction::GitResetHunk => self.git_reset_current_hunk(),
                KeyAction::GitBlameLine => self.git_blame_current_line(),
                KeyAction::GitBlameFile => self.execute_ex_command("git blame").await,
                KeyAction::NextGitHunk => {
                    self.jump_git_hunk(true);
                }
                KeyAction::PrevGitHunk => {
                    self.jump_git_hunk(false);
                }
                KeyAction::InsertBlankLineBelow => self.insert_blank_lines(true),
                KeyAction::InsertBlankLineAbove => self.insert_blank_lines(false),
                KeyAction::LspGotoDefinition => self.lsp_goto_definition().await,
                KeyAction::LspReferences => self.lsp_references().await,
                KeyAction::LspHover => self.lsp_hover().await,
                KeyAction::LspRename => self.lsp_rename_start().await,
                KeyAction::LspCodeAction => self.lsp_code_actions(None, is_visual).await,
                KeyAction::SpellSuggest => self.spell_suggestions(is_visual).await,
                KeyAction::LspRefactorExtract => {
                    self.lsp_code_actions(Some(&["refactor.extract"]), is_visual)
                        .await
                }
                KeyAction::LspRefactorInline => {
                    self.lsp_code_actions(Some(&["refactor.inline"]), is_visual)
                        .await
                }
                KeyAction::DiagnosticFloat => self.show_diagnostic_float(),
                KeyAction::FormatBuffer => {
                    self.format_active_buffer(false).await;
                }
                KeyAction::GrappleToggle => self.grapple_toggle(),
                KeyAction::GrappleToggleTags => self.grapple_toggle_menu(),
                KeyAction::GrappleCycleNext => self.grapple_cycle(true).await,
                KeyAction::GrappleCyclePrev => self.grapple_cycle(false).await,
                KeyAction::GrappleReset => self.grapple_reset(),
                KeyAction::ReplaceWord => {
                    let word = {
                        let buf = self.active();
                        motion::word_range_at(&buf.rope, buf.cursors.primary().head, false)
                            .map(|(s, e)| buf.rope.slice(s..e).to_string())
                            .unwrap_or_default()
                    };
                    self.cmd_set_input(format!("%s/{word}/"));
                    self.mode = Mode::Command(CmdKind::Ex);
                    self.update_substitute_preview();
                }
                KeyAction::ReplaceSelection => {
                    let sel = self.visual_primary_selection_text();
                    self.mode = Mode::Normal;
                    self.active_mut().cursors.collapse_selections();
                    self.cmd_set_input(format!("%s/{sel}/"));
                    self.mode = Mode::Command(CmdKind::Ex);
                    self.update_substitute_preview();
                }
                KeyAction::NextDiagnostic => self.jump_diagnostic(true, None),
                KeyAction::PrevDiagnostic => self.jump_diagnostic(false, None),
                KeyAction::NextError => self.jump_diagnostic(true, Some(DiagnosticSeverity::Error)),
                KeyAction::PrevError => {
                    self.jump_diagnostic(false, Some(DiagnosticSeverity::Error))
                }
                KeyAction::NextWarning => {
                    self.jump_diagnostic(true, Some(DiagnosticSeverity::Warning))
                }
                KeyAction::PrevWarning => {
                    self.jump_diagnostic(false, Some(DiagnosticSeverity::Warning))
                }
                KeyAction::MulticursorAddNext => self.multicursor_add_occurrence(true),
                KeyAction::MulticursorAddPrev => self.multicursor_add_occurrence(false),
                KeyAction::MulticursorSkipNext => self.multicursor_skip_occurrence(true),
                KeyAction::MulticursorSkipPrev => self.multicursor_skip_occurrence(false),
                KeyAction::MulticursorAddAll => self.multicursor_add_all_occurrences(),
                KeyAction::MulticursorAddVisual => self.multicursor_add_for_visual_selection(),
                KeyAction::MulticursorMatch => self.start_multicursor_match(),
                KeyAction::MulticursorRestore => self.multicursor_restore(),
                KeyAction::MulticursorAlign => self.multicursor_align(),
                KeyAction::MulticursorToggle => {
                    if self.active().cursors.is_multi() {
                        self.active_mut().cursors.collapse_to_primary();
                    } else {
                        self.multicursor_add_occurrence(true);
                    }
                }
                KeyAction::MulticursorAddAbove => self.multicursor_add_vertical(-1),
                KeyAction::MulticursorAddBelow => self.multicursor_add_vertical(1),
                KeyAction::MulticursorPrevPrimary => {
                    self.active_mut().cursors.select_prev_primary()
                }
                KeyAction::MulticursorNextPrimary => {
                    self.active_mut().cursors.select_next_primary()
                }
                KeyAction::MulticursorDeletePrimary => self.active_mut().cursors.remove_primary(),
                KeyAction::OpenUndotree => self.toggle_undotree(),
                KeyAction::UndoTreeJump => self.undotree_jump_at_cursor(),
                KeyAction::UndoTreeClose => self.undotree_close_active(),
                KeyAction::QuickfixToggle => self.toggle_quickfix(),
                KeyAction::QuickfixOpen => {
                    self.open_quickfix();
                }
                KeyAction::QuickfixClose => self.close_quickfix(),
                KeyAction::QuickfixNext => self.quickfix_step(true).await,
                KeyAction::QuickfixPrev => self.quickfix_step(false).await,
                KeyAction::QuickfixSelect => self.quickfix_jump_at_cursor().await,
                KeyAction::QuickfixExport => self.export_quickfix(None),
                KeyAction::QuickfixImport => self.import_quickfix(None),
                KeyAction::FinderSendToQuickfix => self.finder_send_to_quickfix(),
                KeyAction::ToggleZenMode => self.toggle_zen_mode(),
                KeyAction::CloseAllBuffers => self.close_all_buffers(),
                KeyAction::YankRelativePath => self.yank_relative_path(),
                KeyAction::WindowFocusLeft => {
                    self.window_focus(FocusDir::Left);
                }
                KeyAction::WindowFocusDown => {
                    self.window_focus(FocusDir::Down);
                }
                KeyAction::WindowFocusUp => {
                    self.window_focus(FocusDir::Up);
                }
                KeyAction::WindowFocusRight => {
                    self.window_focus(FocusDir::Right);
                }
                KeyAction::WindowSplitHorizontal => {
                    self.window_split(SplitDirection::Horizontal, SplitPlacement::After, None);
                }
                KeyAction::WindowSplitVertical => {
                    self.window_split(SplitDirection::Vertical, SplitPlacement::After, None);
                }
                KeyAction::WindowClose => {
                    self.window_close();
                }
                KeyAction::WindowOnly => self.window_only(),
                KeyAction::WindowNext => self.window_focus_next(),
                KeyAction::WindowPrev => self.window_focus_prev(),
                KeyAction::WindowEqualize => self.window_equalize(),
                KeyAction::WindowSwap => self.window_swap(),
                KeyAction::SurroundNormal => {
                    self.pending = Pending::SurroundAddMotion { linewise: false };
                }
                KeyAction::SurroundNormalCur => {
                    let ranges = self.surround_current_line_ranges();
                    self.pending = Pending::SurroundAddChar {
                        ranges,
                        linewise: false,
                    };
                }
                KeyAction::SurroundNormalLine => {
                    self.pending = Pending::SurroundAddMotion { linewise: true };
                }
                KeyAction::SurroundNormalCurLine => {
                    let ranges = self.surround_current_line_ranges();
                    self.pending = Pending::SurroundAddChar {
                        ranges,
                        linewise: true,
                    };
                }
                KeyAction::SurroundDelete => {
                    self.pending = Pending::SurroundDelete;
                }
                KeyAction::SwapTextObjectNext(cap) => {
                    self.swap_ts_text_object(&cap, true);
                }
                KeyAction::SwapTextObjectPrev(cap) => {
                    self.swap_ts_text_object(&cap, false);
                }
                KeyAction::SurroundChange => {
                    self.pending = Pending::SurroundChangeTarget { linewise: false };
                }
                KeyAction::SurroundChangeLine => {
                    self.pending = Pending::SurroundChangeTarget { linewise: true };
                }
                KeyAction::SurroundVisual => {
                    self.pending = Pending::SurroundVisual { linewise: false };
                }
                KeyAction::SurroundVisualLine => {
                    self.pending = Pending::SurroundVisual { linewise: true };
                }
                KeyAction::SurroundInsert => {
                    self.pending = Pending::SurroundInsert { linewise: false };
                }
                KeyAction::SurroundInsertLine => {
                    self.pending = Pending::SurroundInsert { linewise: true };
                }
            }
        })
    }
}
