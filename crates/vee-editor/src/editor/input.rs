use super::*;

impl Editor {
    /// Layout-independent key event entry point (supports Kitty `base_layout_key` + fallback).
    pub async fn handle_key_input(&mut self, input: crate::config::keyboard::KeyInput) {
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
            crate::config::keyboard::resolve_command_key(input)
        } else {
            input.event
        };
        self.handle_key_resolved(key).await;
    }

    /// Main key event dispatcher (strictly Neovim modal philosophy).
    pub async fn handle_key(&mut self, key: KeyEvent) {
        self.handle_key_input(crate::config::keyboard::KeyInput::from(key))
            .await;
    }

    /// Handles terminal bracketed paste (`Event::Paste` / `\x1b[200~...\x1b[201~`)
    /// atomically in a single step instead of character-by-character keystrokes.
    pub fn handle_paste(&mut self, text: String) {
        if text.is_empty() {
            return;
        }
        if self.pending_prompt.is_some() {
            return;
        }
        if self.finder.is_some() {
            self.finder_paste(&text);
            return;
        }
        match self.mode {
            Mode::Command(kind) => {
                let sanitized = crate::features::finder::sanitize_single_line_paste(&text);
                if sanitized.is_empty() {
                    return;
                }
                self.cmd_line_mut().insert_str(&sanitized);
                self.cmd_history_idx = None;
                self.notify_cmd_input_changed(kind);
            }
            Mode::Insert => {
                if !self.guard_modifiable() {
                    return;
                }
                let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
                let changes: Vec<Change> = self
                    .active()
                    .cursors
                    .cursors()
                    .iter()
                    .map(|c| Change::insert(c.head, normalized.clone()))
                    .collect();
                self.apply_tx(Transaction::from_changes(changes), "paste", Assoc::After);
            }
            _ => {}
        }
    }

    pub(crate) async fn handle_key_resolved(&mut self, key: KeyEvent) {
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
                    let (before_text, after_text) = cmp.preview_replacement(next_idx)?;
                    let del_before = cmp.active_before_len;
                    let del_after = cmp.active_after_len;
                    cmp.selected = next_idx;
                    cmp.inserted = true;
                    cmp.active_before_len = before_text.chars().count();
                    cmp.active_after_len = after_text.chars().count();
                    Some((del_before, del_after, before_text, after_text))
                });
                if let Some((del_before, del_after, before_text, after_text)) = step {
                    self.replace_cmp_span(del_before, del_after, &before_text, &after_text);
                }
                return;
            }
            if is_tab_confirm {
                if let Some(cmp) = self.cmp.take()
                    && let Some(item) = cmp.items.get(cmp.selected)
                {
                    if !cmp.inserted {
                        self.replace_cmp_span(
                            item.replace_len,
                            item.replace_after,
                            &item.insert_text,
                            "",
                        );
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
                    self.replace_cmp_span(
                        cmp.active_before_len,
                        cmp.active_after_len,
                        &cmp.original_before,
                        &cmp.original_after,
                    );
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

        // Accumulate numeric count prefix in Normal/Visual mode before keymap lookup
        // (unless mid-sequence like `<leader>7u`, or `0` with no count yet which is `goto_line_start`).
        if self.pending == Pending::None
            && self.pending_custom_keys.is_empty()
            && matches!(
                self.mode,
                Mode::Normal | Mode::Visual | Mode::VisualLine | Mode::VisualBlock
            )
            && !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            && let KeyCode::Char(d @ '0'..='9') = key.code
            && (d != '0' || self.count.is_some())
        {
            let digit = (d as u8 - b'0') as usize;
            let next = self
                .count
                .unwrap_or(0)
                .saturating_mul(10)
                .saturating_add(digit);
            self.count = Some(next);
            return;
        }

        // Resolve keys through layered config keymaps (user buffer-local -> default buffer-local
        // -> user global -> default global) when no argument-taking `Pending` state is active.
        if self.pending == Pending::None && self.has_custom_keymaps_for_current_mode() {
            if !self.pending_custom_keys.is_empty()
                && key.code == KeyCode::Esc
                && key.modifiers.is_empty()
            {
                self.pending_custom_keys.clear();
                self.clear_count();
                self.update_pending_timestamp();
                return;
            }
            // Vim compound-prefix count (e.g. `<C-w>3+`, `<C-w>10>`, `2<C-w>3+`):
            // when inside `<C-w>` prefix and the digit has no trie binding, accumulate
            // it into `pending_prefix_count` instead of aborting the prefix.
            if self.pending_custom_keys.len() == 1
                && self.pending_custom_keys[0].0
                    == KeyCombo::new(KeyCode::Char('w'), KeyModifiers::CONTROL)
                && matches!(
                    self.mode,
                    Mode::Normal | Mode::Visual | Mode::VisualLine | Mode::VisualBlock
                )
                && !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                && let KeyCode::Char(d @ '0'..='9') = key.code
                && (d != '0' || self.pending_prefix_count.is_some())
            {
                let probe = [self.pending_custom_keys[0].0, KeyCombo::from_event(key)];
                if matches!(self.lookup_custom_keymap(&probe), LookupResult::NoMatch) {
                    let digit = (d as u8 - b'0') as usize;
                    let next = self
                        .pending_prefix_count
                        .unwrap_or(0)
                        .saturating_mul(10)
                        .saturating_add(digit);
                    self.pending_prefix_count = Some(next);
                    self.update_pending_timestamp();
                    return;
                }
            }
            let combo = KeyCombo::from_event(key);
            self.pending_custom_keys.push((combo, key));
            let combos: Vec<KeyCombo> = self.pending_custom_keys.iter().map(|(c, _)| *c).collect();
            match self.lookup_custom_keymap(&combos) {
                LookupResult::Matched(action) => {
                    let trigger = self
                        .pending_custom_keys
                        .last()
                        .map(|(_, ev)| *ev)
                        .unwrap_or(key);
                    self.pending_custom_keys.clear();
                    self.run_key_action(action, trigger).await;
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
                    let buffered: Vec<(KeyCombo, KeyEvent)> =
                        std::mem::take(&mut self.pending_custom_keys);
                    let buf_combos: Vec<KeyCombo> = buffered.iter().map(|(c, _)| *c).collect();
                    if let Some((prefix_len, action)) =
                        self.longest_prefix_custom_keymap(&buf_combos)
                    {
                        let trigger = buffered[prefix_len - 1].1;
                        self.run_key_action(action, trigger).await;
                        self.update_pending_timestamp();
                        self.clamp_oil_cursors();
                        for (_, ev) in buffered.into_iter().skip(prefix_len) {
                            Box::pin(self.handle_key_resolved(ev)).await;
                        }
                        self.maybe_auto_dismiss_cursor_popup();
                        return;
                    }
                    // No bound keymap matched: clear any dangling count in Normal/Visual mode
                    // so unbound keys never leak a stale count into future commands.
                    if matches!(
                        self.mode,
                        Mode::Normal | Mode::Visual | Mode::VisualLine | Mode::VisualBlock
                    ) {
                        self.clear_count();
                    }
                    // Only literal text input in Insert/Replace/Command falls through to `dispatch_builtin_key`.
                    for (_, ev) in buffered {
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

    async fn run_key_action(&mut self, action: KeyAction, trigger: KeyEvent) {
        let prev_mode = self.mode;
        self.last_action_trigger = Some(trigger);
        match action.count_policy() {
            CountPolicy::Repeat => {
                let count = self.take_count();
                for _ in 0..count {
                    self.execute_key_action(action.clone()).await;
                }
            }
            CountPolicy::Native => {
                self.finalize_pending_prefix_count();
                self.execute_key_action(action).await;
                if self.pending == Pending::None {
                    self.clear_count();
                }
            }
            CountPolicy::PreserveForPending => {
                self.finalize_pending_prefix_count();
                self.execute_key_action(action).await;
            }
            CountPolicy::Discard => {
                self.clear_count();
                self.execute_key_action(action).await;
            }
        }
        if matches!(self.mode, Mode::Insert | Mode::Replace) && !self.active().is_modifiable() {
            self.mode = Mode::Normal;
            self.status_message = "Cannot make changes, buffer is not modifiable".into();
        }
        if self.mode != prev_mode {
            self.on_mode_changed(prev_mode, self.mode);
        }
    }

    pub(crate) async fn dispatch_builtin_key(&mut self, key: KeyEvent) {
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

    pub(crate) fn update_pending_timestamp(&mut self) {
        let is_pending = self.pending != Pending::None || !self.pending_custom_keys.is_empty();
        if is_pending {
            if self.pending_since.is_none() {
                self.pending_since = Some(std::time::Instant::now());
            }
        } else {
            self.pending_since = None;
        }
    }

    /// Returns the prioritized keymap layers active for the current mode and buffer
    /// (highest priority first: user buffer-local -> default buffer-local -> user global -> default global).
    pub(crate) fn active_keymap_layers(
        &self,
        seq: Option<&[KeyCombo]>,
    ) -> ([Option<&KeyTrie>; 4], usize) {
        let mut layers: [Option<&KeyTrie>; 4] = [None, None, None, None];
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
                        Some(SpecialBufferType::Image) => Some(&self.keymaps.image),
                        Some(SpecialBufferType::UndoTree) => Some(&self.keymaps.undotree),
                        Some(SpecialBufferType::Quickfix) => Some(&self.keymaps.quickfix),
                        Some(SpecialBufferType::Linked) => Some(&self.keymaps.linked),
                        Some(SpecialBufferType::GitOutput) => Some(&self.keymaps.git_output),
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
                if !self.default_keymaps.normal.is_empty() {
                    layers[len] = Some(&self.default_keymaps.normal);
                    len += 1;
                }
            }
            Mode::Insert => {
                if !self.keymaps.insert.is_empty() {
                    layers[len] = Some(&self.keymaps.insert);
                    len += 1;
                }
                if !self.default_keymaps.insert.is_empty() {
                    layers[len] = Some(&self.default_keymaps.insert);
                    len += 1;
                }
            }
            Mode::Visual | Mode::VisualLine | Mode::VisualBlock => {
                if !bypassed {
                    let user_buf = match active.kind.special_type() {
                        Some(SpecialBufferType::GitStatus) => Some(&self.keymaps.fugitive_visual),
                        Some(SpecialBufferType::GitDiff) => {
                            Some(&self.keymaps.fugitive_diff_visual)
                        }
                        _ => None,
                    };
                    if let Some(t) = user_buf
                        && !t.is_empty()
                    {
                        layers[len] = Some(t);
                        len += 1;
                    }
                    if let Some(s) = spec
                        && !s.visual_keymap().is_empty()
                    {
                        layers[len] = Some(s.visual_keymap());
                        len += 1;
                    }
                }
                if !self.keymaps.visual.is_empty() {
                    layers[len] = Some(&self.keymaps.visual);
                    len += 1;
                }
                if !self.default_keymaps.visual.is_empty() {
                    layers[len] = Some(&self.default_keymaps.visual);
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
        let mut refs: [&KeyTrie; 4] = [&self.default_keymaps.normal; 4];
        for i in 0..len {
            refs[i] = layers[i].unwrap();
        }
        KeyTrie::children_layered(&refs[..len], prefix)
    }

    pub(crate) fn exact_custom_keymap_action(&self, seq: &[KeyCombo]) -> Option<KeyAction> {
        let (layers, len) = self.active_keymap_layers(Some(seq));
        for layer in layers.iter().take(len) {
            if let Some(act) = layer.unwrap().exact_action(seq) {
                return Some(act);
            }
        }
        None
    }

    pub(crate) fn has_custom_keymaps_for_current_mode(&self) -> bool {
        let (_, len) = self.active_keymap_layers(None);
        len > 0
    }

    pub(crate) fn longest_prefix_custom_keymap(
        &self,
        seq: &[KeyCombo],
    ) -> Option<(usize, KeyAction)> {
        let (layers, len) = self.active_keymap_layers(Some(seq));
        if len == 0 {
            return None;
        }
        let mut refs: [&KeyTrie; 4] = [&self.default_keymaps.normal; 4];
        for i in 0..len {
            refs[i] = layers[i].unwrap();
        }
        KeyTrie::longest_prefix_action_layered(&refs[..len], seq)
    }

    pub(crate) fn lookup_custom_keymap(&self, seq: &[KeyCombo]) -> LookupResult {
        let (layers, len) = self.active_keymap_layers(Some(seq));
        if len == 0 {
            return LookupResult::NoMatch;
        }
        let mut refs: [&KeyTrie; 4] = [&self.default_keymaps.normal; 4];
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
                start += 1;
                continue;
            }
            return res;
        }
        LookupResult::NoMatch
    }

    pub(crate) fn execute_key_action<'a>(
        &'a mut self,
        action: KeyAction,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + 'a>> {
        Box::pin(async move {
            let is_visual = matches!(
                self.mode,
                Mode::Visual | Mode::VisualLine | Mode::VisualBlock
            );
            let is_insert = self.mode == Mode::Insert;
            if is_visual
                && !matches!(
                    action,
                    KeyAction::VisualTextObjInner | KeyAction::VisualTextObjAround
                )
            {
                self.visual_tag_selected = false;
            }
            let trigger = self
                .last_action_trigger
                .unwrap_or_else(|| KeyEvent::new(KeyCode::Null, KeyModifiers::NONE));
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
                    if is_insert {
                        self.leave_insert_mode();
                    } else if is_visual {
                        self.record_visual_marks();
                        self.mode = Mode::Normal;
                        self.active_mut().cursors.collapse_selections();
                    } else {
                        if self.active().cursors.is_multi() {
                            self.saved_multicursors =
                                Some((self.active_buffer, self.active().cursors.clone()));
                        }
                        self.active_mut().cursors.collapse_to_primary();
                        self.status_message.clear();
                    }
                }
                KeyAction::EnterInsert => {
                    self.action_enter_insert(trigger, crate::editor::normal::InsertEntry::Here);
                }
                KeyAction::EnterInsertLineStart => {
                    self.action_enter_insert(
                        trigger,
                        crate::editor::normal::InsertEntry::LineStart,
                    );
                }
                KeyAction::EnterInsertAfter => {
                    self.action_enter_insert(trigger, crate::editor::normal::InsertEntry::After);
                }
                KeyAction::EnterInsertLineEnd => {
                    self.action_enter_insert(trigger, crate::editor::normal::InsertEntry::LineEnd);
                }
                KeyAction::OpenLineBelow => {
                    self.action_enter_insert(
                        trigger,
                        crate::editor::normal::InsertEntry::OpenBelow,
                    );
                }
                KeyAction::OpenLineAbove => {
                    self.action_enter_insert(
                        trigger,
                        crate::editor::normal::InsertEntry::OpenAbove,
                    );
                }
                KeyAction::EnterReplace => {
                    if self.guard_modifiable() {
                        self.mode = Mode::Replace;
                    }
                }
                KeyAction::EnterVisual => {
                    if self.mode == Mode::Visual {
                        self.record_visual_marks();
                        self.mode = Mode::Normal;
                        self.active_mut().cursors.collapse_selections();
                    } else if is_visual {
                        self.mode = Mode::Visual;
                    } else {
                        self.active_mut().cursors.collapse_selections();
                        self.mode = Mode::Visual;
                    }
                }
                KeyAction::EnterVisualLine => {
                    if self.mode == Mode::VisualLine {
                        self.record_visual_marks();
                        self.mode = Mode::Normal;
                        self.active_mut().cursors.collapse_selections();
                    } else if is_visual {
                        self.mode = Mode::VisualLine;
                    } else {
                        self.active_mut().cursors.collapse_selections();
                        self.mode = Mode::VisualLine;
                    }
                }
                KeyAction::EnterVisualBlock => {
                    if self.mode == Mode::VisualBlock {
                        self.record_visual_marks();
                        self.mode = Mode::Normal;
                        self.active_mut().cursors.collapse_selections();
                    } else if is_visual {
                        self.mode = Mode::VisualBlock;
                    } else {
                        self.active_mut().cursors.collapse_selections();
                        self.mode = Mode::VisualBlock;
                    }
                }
                KeyAction::EnterCommand => {
                    if is_visual {
                        self.record_visual_marks();
                        self.mode = Mode::Normal;
                        self.active_mut().cursors.collapse_selections();
                        self.cmd_set_input("'<,'>".into());
                    } else {
                        self.cmd_clear_input();
                    }
                    self.mode = Mode::Command(CmdKind::Ex);
                }
                KeyAction::OpenCommandWindow => {
                    if is_visual {
                        self.record_visual_marks();
                        self.mode = Mode::Normal;
                        self.active_mut().cursors.collapse_selections();
                        self.open_command_window(Some("'<,'>"));
                    } else {
                        self.open_command_window(None);
                    }
                }
                KeyAction::SaveIfModified => {
                    if self.active().dirty {
                        self.save_active_buffer(None).await;
                    }
                }
                KeyAction::Quit => {
                    if is_insert {
                        self.active_mut().end_undo_group();
                        self.mode = Mode::Normal;
                    }
                    self.execute_ex_command("q").await;
                }
                KeyAction::Undo => {
                    if !self.active_mut().undo() {
                        self.status_message = "Already at oldest change".into();
                    } else {
                        self.resync_after_undo();
                    }
                }
                KeyAction::UndoEarlier => {
                    let count = self.take_count();
                    if !self.active_mut().earlier(count) {
                        self.status_message = "Already at oldest state".into();
                    } else {
                        self.resync_after_undo();
                    }
                }
                KeyAction::UndoLater => {
                    let count = self.take_count();
                    if !self.active_mut().later(count) {
                        self.status_message = "Already at newest state".into();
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
                KeyAction::RepeatLastEdit => {
                    self.replay_dot_repeat().await;
                }
                KeyAction::MoveLeft => {
                    let count = self.take_count();
                    if is_insert {
                        self.active_mut().break_undo_group();
                    }
                    if is_visual {
                        self.move_visual_heads(|rope, c| {
                            c.sticky_col = None;
                            motion::move_left(rope, c.head, count)
                        });
                    } else {
                        self.move_all_cursors(|rope, c| {
                            c.sticky_col = None;
                            motion::move_left(rope, c.head, count)
                        });
                    }
                }
                KeyAction::MoveRight => {
                    let count = self.take_count();
                    if is_insert {
                        self.active_mut().break_undo_group();
                    }
                    if is_visual {
                        self.move_visual_heads(|rope, c| {
                            c.sticky_col = None;
                            motion::move_right(rope, c.head, count, false)
                        });
                    } else {
                        self.move_all_cursors(|rope, c| {
                            c.sticky_col = None;
                            motion::move_right(rope, c.head, count, is_insert)
                        });
                    }
                }
                KeyAction::MoveUp => {
                    let count = self.take_count();
                    if is_insert {
                        self.active_mut().break_undo_group();
                    }
                    self.move_vertical(false, count, is_visual, is_insert && !is_visual, true);
                }
                KeyAction::MoveDown => {
                    let count = self.take_count();
                    if is_insert {
                        self.active_mut().break_undo_group();
                    }
                    self.move_vertical(true, count, is_visual, is_insert && !is_visual, true);
                }
                KeyAction::MoveLeftOrMulticursorPrev => {
                    let count = self.take_count();
                    if self.active().cursors.is_multi() {
                        for _ in 0..count {
                            self.multicursor_cycle_primary(-1);
                        }
                    } else {
                        self.move_all_cursors(|rope, c| {
                            c.sticky_col = None;
                            motion::move_left(rope, c.head, count)
                        });
                    }
                }
                KeyAction::MoveRightOrMulticursorNext => {
                    let count = self.take_count();
                    if self.active().cursors.is_multi() {
                        for _ in 0..count {
                            self.multicursor_cycle_primary(1);
                        }
                    } else {
                        self.move_all_cursors(|rope, c| {
                            c.sticky_col = None;
                            motion::move_right(rope, c.head, count, false)
                        });
                    }
                }
                KeyAction::MoveUpOrMulticursorAbove => {
                    let count = self.take_count();
                    if self.active().cursors.is_multi() {
                        for _ in 0..count {
                            self.multicursor_add_vertical(-1);
                        }
                    } else {
                        self.move_vertical(false, count, false, false, true);
                    }
                }
                KeyAction::MoveDownOrMulticursorBelow => {
                    let count = self.take_count();
                    if self.active().cursors.is_multi() {
                        for _ in 0..count {
                            self.multicursor_add_vertical(1);
                        }
                    } else {
                        self.move_vertical(true, count, false, false, true);
                    }
                }
                KeyAction::MoveWordForward => {
                    let count = self.take_count();
                    if is_insert {
                        self.active_mut().break_undo_group();
                        self.move_all_cursors(|rope, c| {
                            motion::move_word_forward(rope, c.head, count, false)
                        });
                    } else {
                        let spider = self.config.spider.enabled;
                        let opts = self.config.spider.to_options();
                        let f = |rope: &ropey::Rope, c: &mut Cursor| {
                            c.sticky_col = None;
                            if spider {
                                motion::spider_move_w(rope, c.head, count, opts)
                            } else {
                                motion::move_word_forward(rope, c.head, count, false)
                            }
                        };
                        if is_visual {
                            self.move_visual_heads(f);
                        } else {
                            self.move_all_cursors(f);
                        }
                    }
                }
                KeyAction::MoveWordEnd => {
                    let count = self.take_count();
                    let spider = self.config.spider.enabled;
                    let opts = self.config.spider.to_options();
                    let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                    let f = |rope: &ropey::Rope, c: &mut Cursor| {
                        c.sticky_col = None;
                        let target = if spider {
                            motion::spider_move_e(rope, c.head, count, opts)
                        } else {
                            motion::move_word_end(rope, c.head, count, false)
                        };
                        if is_visual {
                            target
                        } else {
                            Self::oil_adjust_word_end_forward(
                                rope,
                                is_oil,
                                target,
                                false,
                                spider.then_some(opts),
                            )
                        }
                    };
                    if is_visual {
                        self.move_visual_heads(f);
                    } else {
                        self.move_all_cursors(f);
                    }
                }
                KeyAction::MoveWordBackward => {
                    let count = self.take_count();
                    if is_insert {
                        self.active_mut().break_undo_group();
                        self.move_all_cursors(|rope, c| {
                            motion::move_word_backward(rope, c.head, count, false)
                        });
                    } else {
                        let spider = self.config.spider.enabled;
                        let opts = self.config.spider.to_options();
                        let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                        let f = |rope: &ropey::Rope, c: &mut Cursor| {
                            c.sticky_col = None;
                            let start = if is_visual {
                                c.head
                            } else {
                                Self::oil_backward_word_start(rope, is_oil, c.head)
                            };
                            if spider {
                                motion::spider_move_b(rope, start, count, opts)
                            } else {
                                motion::move_word_backward(rope, start, count, false)
                            }
                        };
                        if is_visual {
                            self.move_visual_heads(f);
                        } else {
                            self.move_all_cursors(f);
                        }
                    }
                }
                KeyAction::MoveWordEndBackward => {
                    let count = self.take_count();
                    let spider = self.config.spider.enabled;
                    let opts = self.config.spider.to_options();
                    let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                    let f = |rope: &ropey::Rope, c: &mut Cursor| {
                        c.sticky_col = None;
                        let start = if is_visual {
                            c.head
                        } else {
                            Self::oil_backward_word_start(rope, is_oil, c.head)
                        };
                        if spider {
                            motion::spider_move_ge(rope, start, count, opts)
                        } else {
                            motion::move_word_end_backward(rope, start, count, false)
                        }
                    };
                    if is_visual {
                        self.move_visual_heads(f);
                    } else {
                        self.move_all_cursors(f);
                    }
                }
                KeyAction::MoveBigWordForward => {
                    let count = self.take_count();
                    let f = |rope: &ropey::Rope, c: &mut Cursor| {
                        c.sticky_col = None;
                        motion::move_word_forward(rope, c.head, count, true)
                    };
                    if is_visual {
                        self.move_visual_heads(f);
                    } else {
                        self.move_all_cursors(f);
                    }
                }
                KeyAction::MoveBigWordEnd => {
                    let count = self.take_count();
                    let f = |rope: &ropey::Rope, c: &mut Cursor| {
                        c.sticky_col = None;
                        motion::move_word_end(rope, c.head, count, true)
                    };
                    if is_visual {
                        self.move_visual_heads(f);
                    } else {
                        self.move_all_cursors(f);
                    }
                }
                KeyAction::MoveBigWordBackward => {
                    let count = self.take_count();
                    let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                    let f = |rope: &ropey::Rope, c: &mut Cursor| {
                        c.sticky_col = None;
                        let start = if is_visual {
                            c.head
                        } else {
                            Self::oil_backward_word_start(rope, is_oil, c.head)
                        };
                        motion::move_word_backward(rope, start, count, true)
                    };
                    if is_visual {
                        self.move_visual_heads(f);
                    } else {
                        self.move_all_cursors(f);
                    }
                }
                KeyAction::MoveBigWordEndBackward => {
                    let count = self.take_count();
                    let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                    let f = |rope: &ropey::Rope, c: &mut Cursor| {
                        c.sticky_col = None;
                        let start = if is_visual {
                            c.head
                        } else {
                            Self::oil_backward_word_start(rope, is_oil, c.head)
                        };
                        motion::move_word_end_backward(rope, start, count, true)
                    };
                    if is_visual {
                        self.move_visual_heads(f);
                    } else {
                        self.move_all_cursors(f);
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
                KeyAction::HopWord => {
                    if self.config.hop.enabled {
                        self.start_hop_word(is_visual);
                    }
                }
                KeyAction::HopChar1 => {
                    if self.config.hop.enabled {
                        self.pending = Pending::HopChar1 {
                            for_visual: is_visual,
                        };
                        self.status_message = "Hop char: ".into();
                    }
                }
                KeyAction::HopLine => {
                    if self.config.hop.enabled {
                        self.start_hop_lines(is_visual);
                    }
                }
                KeyAction::HopPattern => {
                    if self.config.hop.enabled {
                        self.cmd_clear_input();
                        self.mode = Mode::Command(CmdKind::HopPattern {
                            for_visual: is_visual,
                        });
                    }
                }
                KeyAction::GotoLineStart => {
                    if is_insert {
                        self.active_mut().break_undo_group();
                    }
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
                    let count = self.take_count();
                    if is_insert {
                        self.active_mut().break_undo_group();
                    }
                    let extra_lines = if is_insert {
                        0
                    } else {
                        count.saturating_sub(1)
                    };
                    let f = |rope: &ropey::Rope, c: &mut Cursor| {
                        c.sticky_col = None;
                        let max_line = motion::effective_line_count(rope).saturating_sub(1);
                        let l = (rope.char_to_line(c.head.min(rope.len_chars())) + extra_lines)
                            .min(max_line);
                        motion::line_last_char(rope, l, is_insert)
                    };
                    if is_visual {
                        self.move_visual_heads(f);
                    } else {
                        self.move_all_cursors(f);
                    }
                }
                KeyAction::GotoLastNonBlank => {
                    let f = |rope: &ropey::Rope, c: &mut Cursor| {
                        c.sticky_col = None;
                        let l = rope.char_to_line(c.head.min(rope.len_chars()));
                        motion::line_last_non_blank(rope, l)
                    };
                    if is_visual {
                        self.move_visual_heads(f);
                    } else {
                        self.move_all_cursors(f);
                    }
                }
                KeyAction::GotoFirstLine => self.action_goto_first_line(is_visual),
                KeyAction::GotoLastLine => self.action_goto_last_line(is_visual),
                KeyAction::MatchBracket => {
                    self.move_cursors_to_matching_bracket(is_visual);
                }
                KeyAction::MoveParagraphNext => {
                    let count = self.take_count();
                    let f = |rope: &ropey::Rope, c: &mut Cursor| {
                        c.sticky_col = None;
                        motion::move_paragraph(rope, c.head, true, count)
                    };
                    if is_visual {
                        self.move_visual_heads(f);
                    } else {
                        self.move_all_cursors(f);
                    }
                }
                KeyAction::MoveParagraphPrev => {
                    let count = self.take_count();
                    let f = |rope: &ropey::Rope, c: &mut Cursor| {
                        c.sticky_col = None;
                        motion::move_paragraph(rope, c.head, false, count)
                    };
                    if is_visual {
                        self.move_visual_heads(f);
                    } else {
                        self.move_all_cursors(f);
                    }
                }
                KeyAction::HalfPageUp => {
                    let count = self.take_count();
                    self.half_page_scroll(false, is_visual, count);
                }
                KeyAction::HalfPageDown => {
                    let count = self.take_count();
                    self.half_page_scroll(true, is_visual, count);
                }
                KeyAction::CenterCursor => self.scroll_cursor_viewport(0),
                KeyAction::ScrollCursorTop => self.scroll_cursor_viewport(-1),
                KeyAction::ScrollCursorBottom => self.scroll_cursor_viewport(1),
                KeyAction::FindCharForward => {
                    self.pending = Pending::FindChar {
                        forward: true,
                        till: false,
                    };
                }
                KeyAction::FindCharBackward => {
                    self.pending = Pending::FindChar {
                        forward: false,
                        till: false,
                    };
                }
                KeyAction::TillCharForward => {
                    self.pending = Pending::FindChar {
                        forward: true,
                        till: true,
                    };
                }
                KeyAction::TillCharBackward => {
                    self.pending = Pending::FindChar {
                        forward: false,
                        till: true,
                    };
                }
                KeyAction::RepeatFindChar => self.action_repeat_find_char(false, is_visual),
                KeyAction::RepeatFindCharReverse => self.action_repeat_find_char(true, is_visual),
                KeyAction::JumpBack => self.jump_back(),
                KeyAction::JumpForward => self.jump_forward(),
                KeyAction::BufferPrev => self.buffer_prev(),
                KeyAction::BufferNext => self.buffer_next(),
                KeyAction::OpenFileUnderCursor => self.open_file_under_cursor().await,
                KeyAction::SearchForward => {
                    self.cmd_clear_input();
                    self.begin_incsearch();
                    self.mode = Mode::Command(CmdKind::SearchForward);
                }
                KeyAction::SearchBackward => {
                    self.cmd_clear_input();
                    self.begin_incsearch();
                    self.mode = Mode::Command(CmdKind::SearchBackward);
                }
                KeyAction::SearchNext => {
                    self.search_next(true);
                }
                KeyAction::SearchPrev => {
                    self.search_next(false);
                }
                KeyAction::SearchWordForward => {
                    let count = self.take_count();
                    self.search_word_under_cursor(true, count);
                }
                KeyAction::SearchWordBackward => {
                    let count = self.take_count();
                    self.search_word_under_cursor(false, count);
                }
                KeyAction::FoldToggle => self.toggle_fold_at_cursor(),
                KeyAction::FoldToggleAll => self.toggle_all_folds(),
                KeyAction::FoldClose => self.close_fold_at_cursor(),
                KeyAction::FoldOpen => self.open_fold_at_cursor(),
                KeyAction::FoldCloseAll => self.close_all_folds(),
                KeyAction::FoldOpenAll => self.open_all_folds(),
                KeyAction::DeleteChar => self.action_delete_char(true),
                KeyAction::DeleteCharBackward => self.action_delete_char(false),
                KeyAction::DeleteToEol => {
                    let count = self.take_count();
                    self.apply_operator_to_eol(Operator::Delete, count);
                }
                KeyAction::ChangeToEol => {
                    let count = self.take_count();
                    self.apply_operator_to_eol(Operator::Change, count);
                }
                KeyAction::YankToEol => {
                    let count = self.take_count();
                    self.apply_operator_to_eol(Operator::Yank, count);
                }
                KeyAction::SubstituteLine => {
                    let count = self.take_count();
                    self.apply_linewise_operator(Operator::Change, count);
                }
                KeyAction::ReplaceChar => self.pending = Pending::ReplaceChar,
                KeyAction::PasteAfter => {
                    let count = self.take_count();
                    self.paste(true, count);
                }
                KeyAction::PasteBefore => {
                    let count = self.take_count();
                    self.paste(false, count);
                }
                KeyAction::JoinLines => {
                    if is_visual {
                        self.visual_join_lines(true);
                    } else {
                        let count = self.count.take().unwrap_or(1);
                        self.record_join_dot_repeat(count, true);
                        self.join_lines(count, true);
                    }
                }
                KeyAction::JoinLinesNoSpace => {
                    if is_visual {
                        self.visual_join_lines(false);
                    } else {
                        let count = self.count.take().unwrap_or(1);
                        self.record_join_dot_repeat(count, false);
                        self.join_lines(count, false);
                    }
                }
                KeyAction::ToggleCharCase => self.action_toggle_char_case(),
                KeyAction::IncrementNumber => {
                    self.increment_numbers(1, false);
                }
                KeyAction::DecrementNumber => {
                    self.increment_numbers(-1, false);
                }
                KeyAction::IncrementNumbersSequential => {
                    self.increment_numbers(1, true);
                }
                KeyAction::DecrementNumbersSequential => {
                    self.increment_numbers(-1, true);
                }
                KeyAction::SelectRegister => self.pending = Pending::Register,
                KeyAction::OperatorDelete => {
                    let op_count = self.count.take();
                    self.pending = Pending::Operator {
                        op: Operator::Delete,
                        op_count,
                    };
                }
                KeyAction::OperatorChange => {
                    let op_count = self.count.take();
                    self.pending = Pending::Operator {
                        op: Operator::Change,
                        op_count,
                    };
                }
                KeyAction::OperatorYank => {
                    let op_count = self.count.take();
                    self.pending = Pending::Operator {
                        op: Operator::Yank,
                        op_count,
                    };
                }
                KeyAction::OperatorIndent => {
                    let op_count = self.count.take();
                    self.pending = Pending::Operator {
                        op: Operator::Indent,
                        op_count,
                    };
                }
                KeyAction::OperatorOutdent => {
                    let op_count = self.count.take();
                    self.pending = Pending::Operator {
                        op: Operator::Outdent,
                        op_count,
                    };
                }
                KeyAction::OperatorAutoIndent => {
                    let op_count = self.count.take();
                    self.pending = Pending::Operator {
                        op: Operator::AutoIndent,
                        op_count,
                    };
                }
                KeyAction::OperatorComment => {
                    let op_count = self.count.take();
                    self.pending = Pending::Operator {
                        op: Operator::Comment,
                        op_count,
                    };
                }
                KeyAction::OperatorLowercase => {
                    let op_count = self.count.take();
                    self.pending = Pending::Operator {
                        op: Operator::Case(motion::CaseOp::Lower),
                        op_count,
                    };
                }
                KeyAction::OperatorUppercase => {
                    let op_count = self.count.take();
                    self.pending = Pending::Operator {
                        op: Operator::Case(motion::CaseOp::Upper),
                        op_count,
                    };
                }
                KeyAction::OperatorToggleCase => {
                    let op_count = self.count.take();
                    self.pending = Pending::Operator {
                        op: Operator::Case(motion::CaseOp::Toggle),
                        op_count,
                    };
                }
                KeyAction::VisualSwapAnchor => {
                    for c in self.active_mut().cursors.cursors_mut() {
                        std::mem::swap(&mut c.anchor, &mut c.head);
                    }
                }
                KeyAction::VisualDelete => self.apply_visual_operator(Operator::Delete),
                KeyAction::VisualChange => self.apply_visual_operator(Operator::Change),
                KeyAction::VisualYank => self.apply_visual_operator(Operator::Yank),
                KeyAction::VisualPaste => self.visual_paste_no_yank(),
                KeyAction::VisualIndent => {
                    let count = self.take_count();
                    self.apply_visual_indent(true, count);
                }
                KeyAction::VisualOutdent => {
                    let count = self.take_count();
                    self.apply_visual_indent(false, count);
                }
                KeyAction::VisualAutoIndent => {
                    let ranges = self.visual_selected_line_ranges();
                    self.apply_auto_indent_line_ranges(ranges);
                    self.mode = Mode::Normal;
                    self.active_mut().cursors.collapse_selections();
                }
                KeyAction::VisualComment => self.apply_visual_comment(),
                KeyAction::VisualLowercase => self.apply_visual_case(motion::CaseOp::Lower),
                KeyAction::VisualUppercase => self.apply_visual_case(motion::CaseOp::Upper),
                KeyAction::VisualToggleCase => self.apply_visual_case(motion::CaseOp::Toggle),
                KeyAction::VisualTextObjInner => self.pending = Pending::VisualTextObj(true),
                KeyAction::VisualTextObjAround => self.pending = Pending::VisualTextObj(false),
                KeyAction::VisualInsertStart => {
                    if self.mode == Mode::VisualBlock {
                        self.spawn_visual_block_cursors(false);
                        self.mode = Mode::Insert;
                        self.active_mut().begin_undo_group();
                    } else {
                        self.multicursor_visual_insert(false);
                    }
                }
                KeyAction::VisualInsertEnd => {
                    if self.mode == Mode::VisualBlock {
                        self.spawn_visual_block_cursors(true);
                        self.mode = Mode::Insert;
                        self.active_mut().begin_undo_group();
                    } else {
                        self.multicursor_visual_insert(true);
                    }
                }
                KeyAction::InsertNewline => self.insert_newline_at_cursors("autopair enter"),
                KeyAction::InsertBackspace => self.insert_backspace_at_cursors().await,
                KeyAction::InsertDelete => self.insert_delete_at_cursors().await,
                KeyAction::InsertTab => self.insert_tab_at_cursors(),
                KeyAction::InsertTriggerCompletion => self.trigger_cmp(true).await,
                KeyAction::InsertBreakUndoGroup => self.active_mut().break_undo_group(),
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
                KeyAction::FindZoxide => self.open_finder(PickerKind::Zoxide),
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
                KeyAction::LspSourceAction => {
                    self.lsp_code_actions(Some(&["source"]), is_visual).await
                }
                KeyAction::LspOrganizeImports => {
                    self.lsp_code_actions(Some(&["source.organizeImports"]), is_visual)
                        .await
                }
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
                KeyAction::QuickfixAdd => self.quickfix_add(None),
                KeyAction::QuickfixRemove => self.quickfix_remove(false),
                KeyAction::QuickfixOpenLinked => {
                    self.open_quickfix_as_linked();
                }
                KeyAction::LinkedOpenFile => self.linked_open_section_file().await,
                KeyAction::LinkedNextSection => self.linked_jump_section(true),
                KeyAction::LinkedPrevSection => self.linked_jump_section(false),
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
                KeyAction::WindowHeightIncrease => {
                    self.window_resize(SplitDirection::Horizontal, 0.05);
                }
                KeyAction::WindowHeightDecrease => {
                    self.window_resize(SplitDirection::Horizontal, -0.05);
                }
                KeyAction::WindowWidthIncrease => {
                    self.window_resize(SplitDirection::Vertical, 0.05);
                }
                KeyAction::WindowWidthDecrease => {
                    self.window_resize(SplitDirection::Vertical, -0.05);
                }
                KeyAction::SurroundNormal => {
                    if self.config.surround.enabled {
                        self.pending = Pending::SurroundAddMotion { linewise: false };
                    }
                }
                KeyAction::SurroundNormalCur => {
                    if self.config.surround.enabled {
                        let ranges = self.surround_current_line_ranges();
                        self.pending = Pending::SurroundAddChar {
                            ranges,
                            linewise: false,
                        };
                    }
                }
                KeyAction::SurroundNormalLine => {
                    if self.config.surround.enabled {
                        self.pending = Pending::SurroundAddMotion { linewise: true };
                    }
                }
                KeyAction::SurroundNormalCurLine => {
                    if self.config.surround.enabled {
                        let ranges = self.surround_current_line_ranges();
                        self.pending = Pending::SurroundAddChar {
                            ranges,
                            linewise: true,
                        };
                    }
                }
                KeyAction::SurroundDelete => {
                    if self.config.surround.enabled {
                        self.pending = Pending::SurroundDelete;
                    }
                }
                KeyAction::JumpTextObjectNextStart(cap) => {
                    self.jump_ts_text_object(&cap, true, false, is_visual);
                }
                KeyAction::JumpTextObjectNextEnd(cap) => {
                    self.jump_ts_text_object(&cap, true, true, is_visual);
                }
                KeyAction::JumpTextObjectPrevStart(cap) => {
                    self.jump_ts_text_object(&cap, false, false, is_visual);
                }
                KeyAction::JumpTextObjectPrevEnd(cap) => {
                    self.jump_ts_text_object(&cap, false, true, is_visual);
                }
                KeyAction::NextTag => self.jump_tag(true, is_visual),
                KeyAction::PrevTag => self.jump_tag(false, is_visual),
                KeyAction::NextGitHunkOrClass => {
                    if !self.jump_git_hunk(true) {
                        self.jump_ts_text_object("class.outer", true, false, is_visual);
                    }
                }
                KeyAction::PrevGitHunkOrClass => {
                    if !self.jump_git_hunk(false) {
                        self.jump_ts_text_object("class.outer", false, false, is_visual);
                    }
                }
                KeyAction::SwapTextObjectNext(cap) => {
                    self.swap_ts_text_object(&cap, true);
                }
                KeyAction::SwapTextObjectPrev(cap) => {
                    self.swap_ts_text_object(&cap, false);
                }
                KeyAction::SurroundChange => {
                    if self.config.surround.enabled {
                        self.pending = Pending::SurroundChangeTarget { linewise: false };
                    }
                }
                KeyAction::SurroundChangeLine => {
                    if self.config.surround.enabled {
                        self.pending = Pending::SurroundChangeTarget { linewise: true };
                    }
                }
                KeyAction::SurroundVisual => {
                    if self.config.surround.enabled {
                        self.pending = Pending::SurroundVisual { linewise: false };
                    }
                }
                KeyAction::SurroundVisualLine => {
                    if self.config.surround.enabled {
                        self.pending = Pending::SurroundVisual { linewise: true };
                    }
                }
                KeyAction::SurroundInsert => {
                    if self.config.surround.enabled {
                        self.pending = Pending::SurroundInsert { linewise: false };
                    }
                }
                KeyAction::SurroundInsertLine => {
                    if self.config.surround.enabled {
                        self.pending = Pending::SurroundInsert { linewise: true };
                    }
                }
            }
        })
    }
}
