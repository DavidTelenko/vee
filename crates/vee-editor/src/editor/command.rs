use super::*;

/// Result of applying a single-line navigation or editing keystroke.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LineEditOutcome {
    /// Key was not a recognized single-line navigation/editing key.
    Unhandled,
    /// Cursor moved (or key was consumed as a no-op) without modifying the text.
    Moved,
    /// Text (and possibly cursor) was modified.
    Edited,
    /// `<Backspace>` was pressed while the input was already empty.
    BackspaceOnEmpty,
}

/// Configurable keybinding toggles for [`LineInputMut::handle_key`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct LineEditKeyOptions {
    /// Whether `<C-k>` deletes from cursor to end of line (`true` in cmdline, `false` in finder
    /// where `<C-k>` moves the selection up).
    pub allow_ctrl_k_kill: bool,
    /// Whether `<C-d>` deletes the word after cursor (`true` in cmdline and most pickers,
    /// `false` in TreeSitter/Spell pickers where `<C-d>` uninstalls the selected item).
    pub allow_ctrl_d_delete_word: bool,
}

/// Reusable single-line text + char-cursor editor shared by command entry and the fuzzy finder.
pub(crate) struct LineInputMut<'a> {
    pub text: &'a mut String,
    pub cursor: &'a mut usize,
}

impl LineInputMut<'_> {
    pub(crate) fn char_len(&self) -> usize {
        self.text.chars().count()
    }

    pub(crate) fn byte_pos(&self) -> usize {
        let clamped = (*self.cursor).min(self.char_len());
        self.text
            .char_indices()
            .nth(clamped)
            .map(|(b, _)| b)
            .unwrap_or(self.text.len())
    }

    pub(crate) fn insert_char(&mut self, ch: char) {
        let len = self.char_len();
        *self.cursor = (*self.cursor).min(len);
        let byte_idx = self.byte_pos();
        self.text.insert(byte_idx, ch);
        *self.cursor += 1;
    }

    pub(crate) fn insert_str(&mut self, s: &str) {
        let len = self.char_len();
        *self.cursor = (*self.cursor).min(len);
        let byte_idx = self.byte_pos();
        self.text.insert_str(byte_idx, s);
        *self.cursor += s.chars().count();
    }

    pub(crate) fn backspace(&mut self) -> LineEditOutcome {
        if self.text.is_empty() {
            return LineEditOutcome::BackspaceOnEmpty;
        }
        let len = self.char_len();
        *self.cursor = (*self.cursor).min(len);
        if *self.cursor == 0 {
            return LineEditOutcome::Moved;
        }
        let end_b = self.byte_pos();
        *self.cursor -= 1;
        let start_b = self.byte_pos();
        self.text.drain(start_b..end_b);
        LineEditOutcome::Edited
    }

    pub(crate) fn delete_char(&mut self) -> bool {
        let len = self.char_len();
        if *self.cursor >= len {
            return false;
        }
        let start_b = self.byte_pos();
        let next_b = self.text[start_b..]
            .chars()
            .next()
            .map(|c| start_b + c.len_utf8())
            .unwrap_or(self.text.len());
        self.text.drain(start_b..next_b);
        true
    }

    pub(crate) fn move_left(&mut self) {
        *self.cursor = self.cursor.saturating_sub(1);
    }

    pub(crate) fn move_right(&mut self) {
        *self.cursor = (*self.cursor + 1).min(self.char_len());
    }

    pub(crate) fn move_home(&mut self) {
        *self.cursor = 0;
    }

    pub(crate) fn move_end(&mut self) {
        *self.cursor = self.char_len();
    }

    pub(crate) fn move_word_back(&mut self) {
        let chars: Vec<char> = self.text.chars().collect();
        let mut idx = (*self.cursor).min(chars.len());
        while idx > 0 && (chars[idx - 1].is_whitespace() || chars[idx - 1] == '/') {
            idx -= 1;
        }
        while idx > 0 && !chars[idx - 1].is_whitespace() && chars[idx - 1] != '/' {
            idx -= 1;
        }
        *self.cursor = idx;
    }

    pub(crate) fn move_word_forward(&mut self) {
        let chars: Vec<char> = self.text.chars().collect();
        let len = chars.len();
        let mut idx = (*self.cursor).min(len);
        while idx < len && !chars[idx].is_whitespace() && chars[idx] != '/' {
            idx += 1;
        }
        while idx < len && (chars[idx].is_whitespace() || chars[idx] == '/') {
            idx += 1;
        }
        *self.cursor = idx;
    }

    /// Deletes the previous word (or punctuation run) backward from the cursor,
    /// matching Neovim/readline `<C-w>` / `<C-BS>` / `<C-h>` behavior.
    pub(crate) fn delete_word_back(&mut self) -> bool {
        let chars: Vec<char> = self.text.chars().collect();
        let end_c = (*self.cursor).min(chars.len());
        let mut idx = end_c;
        while idx > 0 && chars[idx - 1].is_whitespace() {
            idx -= 1;
        }
        if idx > 0 {
            let is_word = |c: char| c.is_alphanumeric() || c == '_';
            if is_word(chars[idx - 1]) {
                while idx > 0 && is_word(chars[idx - 1]) {
                    idx -= 1;
                }
            } else {
                while idx > 0 && !chars[idx - 1].is_whitespace() && !is_word(chars[idx - 1]) {
                    idx -= 1;
                }
            }
        }
        if idx < end_c {
            *self.cursor = end_c;
            let end_b = self.byte_pos();
            *self.cursor = idx;
            let start_b = self.byte_pos();
            self.text.drain(start_b..end_b);
            true
        } else {
            false
        }
    }

    pub(crate) fn delete_word_forward(&mut self) -> bool {
        let start_c = (*self.cursor).min(self.char_len());
        *self.cursor = start_c;
        let start_b = self.byte_pos();
        self.move_word_forward();
        if *self.cursor > start_c {
            let end_b = self.byte_pos();
            self.text.drain(start_b..end_b);
            *self.cursor = start_c;
            true
        } else {
            false
        }
    }

    pub(crate) fn delete_to_start(&mut self) -> bool {
        let b = self.byte_pos();
        if b > 0 {
            self.text.drain(..b);
            *self.cursor = 0;
            true
        } else {
            false
        }
    }

    pub(crate) fn delete_to_end(&mut self) -> bool {
        let b = self.byte_pos();
        if b < self.text.len() {
            self.text.truncate(b);
            true
        } else {
            false
        }
    }

    pub(crate) fn handle_key(
        &mut self,
        key: KeyEvent,
        opts: LineEditKeyOptions,
    ) -> LineEditOutcome {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return match key.code {
                KeyCode::Char('h' | 'H' | 'w' | 'W') | KeyCode::Backspace => {
                    if self.delete_word_back() {
                        LineEditOutcome::Edited
                    } else {
                        LineEditOutcome::Moved
                    }
                }
                KeyCode::Char('d' | 'D') if opts.allow_ctrl_d_delete_word => {
                    if self.delete_word_forward() {
                        LineEditOutcome::Edited
                    } else {
                        LineEditOutcome::Moved
                    }
                }
                KeyCode::Char('a' | 'A') => {
                    self.move_home();
                    LineEditOutcome::Moved
                }
                KeyCode::Char('e' | 'E') => {
                    self.move_end();
                    LineEditOutcome::Moved
                }
                KeyCode::Char('u' | 'U') => {
                    if self.delete_to_start() {
                        LineEditOutcome::Edited
                    } else {
                        LineEditOutcome::Moved
                    }
                }
                KeyCode::Char('k' | 'K') if opts.allow_ctrl_k_kill => {
                    if self.delete_to_end() {
                        LineEditOutcome::Edited
                    } else {
                        LineEditOutcome::Moved
                    }
                }
                KeyCode::Left => {
                    self.move_word_back();
                    LineEditOutcome::Moved
                }
                KeyCode::Right => {
                    self.move_word_forward();
                    LineEditOutcome::Moved
                }
                _ => LineEditOutcome::Unhandled,
            };
        }

        if key.modifiers.contains(KeyModifiers::ALT) {
            return match key.code {
                KeyCode::Char('h' | 'H') => {
                    self.move_left();
                    LineEditOutcome::Moved
                }
                KeyCode::Char('l' | 'L') => {
                    self.move_right();
                    LineEditOutcome::Moved
                }
                KeyCode::Char('b' | 'B') | KeyCode::Left => {
                    self.move_word_back();
                    LineEditOutcome::Moved
                }
                KeyCode::Char('w' | 'W') | KeyCode::Right => {
                    self.move_word_forward();
                    LineEditOutcome::Moved
                }
                KeyCode::Backspace => {
                    if self.delete_word_back() {
                        LineEditOutcome::Edited
                    } else {
                        LineEditOutcome::Moved
                    }
                }
                _ => LineEditOutcome::Unhandled,
            };
        }

        match key.code {
            KeyCode::Left => {
                self.move_left();
                LineEditOutcome::Moved
            }
            KeyCode::Right => {
                self.move_right();
                LineEditOutcome::Moved
            }
            KeyCode::Home => {
                self.move_home();
                LineEditOutcome::Moved
            }
            KeyCode::End => {
                self.move_end();
                LineEditOutcome::Moved
            }
            KeyCode::Backspace => self.backspace(),
            KeyCode::Delete => {
                if self.delete_char() {
                    LineEditOutcome::Edited
                } else {
                    LineEditOutcome::Moved
                }
            }
            KeyCode::Char(c) => {
                self.insert_char(c);
                LineEditOutcome::Edited
            }
            _ => LineEditOutcome::Unhandled,
        }
    }
}

impl Editor {
    pub(crate) fn cmd_line_mut(&mut self) -> LineInputMut<'_> {
        LineInputMut {
            text: &mut self.cmd_input,
            cursor: &mut self.cmd_cursor,
        }
    }

    pub(crate) fn cmd_set_input(&mut self, s: String) {
        self.cmd_cursor = s.chars().count();
        self.cmd_input = s;
        self.cmd_history_idx = None;
    }

    pub(crate) fn cmd_clear_input(&mut self) {
        self.cmd_input.clear();
        self.cmd_cursor = 0;
        self.cmd_history_idx = None;
    }

    pub(crate) fn cmd_history_step(&mut self, older: bool) -> bool {
        if self.cmd_history.is_empty() {
            return false;
        }
        if older {
            let next_idx = match self.cmd_history_idx {
                None => {
                    self.cmd_history_draft = self.cmd_input.clone();
                    self.cmd_history.len() - 1
                }
                Some(0) => 0,
                Some(i) => i - 1,
            };
            self.cmd_history_idx = Some(next_idx);
            self.cmd_input = self.cmd_history[next_idx].clone();
            self.cmd_cursor = self.cmd_input.chars().count();
            true
        } else {
            match self.cmd_history_idx {
                None => false,
                Some(i) if i + 1 < self.cmd_history.len() => {
                    let next_idx = i + 1;
                    self.cmd_history_idx = Some(next_idx);
                    self.cmd_input = self.cmd_history[next_idx].clone();
                    self.cmd_cursor = self.cmd_input.chars().count();
                    true
                }
                Some(_) => {
                    self.cmd_history_idx = None;
                    self.cmd_input = std::mem::take(&mut self.cmd_history_draft);
                    self.cmd_cursor = self.cmd_input.chars().count();
                    true
                }
            }
        }
    }

    pub(crate) fn notify_cmd_input_changed(&mut self, kind: CmdKind) {
        match kind {
            CmdKind::Ex => {
                self.update_cmdline_suggestions();
                self.update_substitute_preview();
            }
            CmdKind::SearchForward => self.update_incsearch(true),
            CmdKind::SearchBackward => self.update_incsearch(false),
            CmdKind::MulticursorMatch { visual_kind } => {
                self.update_multicursor_match_preview(visual_kind);
            }
            _ => {}
        }
    }

    pub(crate) async fn handle_command_key(&mut self, key: KeyEvent, kind: CmdKind) {
        // Ex command-line auto-suggestion navigation (`<Tab>`/`<S-Tab>`/`<C-n>`/`<C-p>`/`<C-y>`)
        // `<Up>`/`<Down>` navigate suggestions when the popup is visible, otherwise Ex history.
        if kind == CmdKind::Ex {
            let popup_visible = self.cmdline_suggestions_visible();
            if matches!(key.code, KeyCode::Tab)
                || (popup_visible && key.code == KeyCode::Down)
                || (key.modifiers.contains(KeyModifiers::CONTROL)
                    && matches!(key.code, KeyCode::Char('n') | KeyCode::Char('N')))
            {
                if self.apply_cmdline_suggestion(true) {
                    return;
                }
            } else if matches!(key.code, KeyCode::BackTab)
                || (popup_visible && key.code == KeyCode::Up)
                || (key.modifiers.contains(KeyModifiers::CONTROL)
                    && matches!(key.code, KeyCode::Char('p') | KeyCode::Char('P')))
            {
                if self.apply_cmdline_suggestion(false) {
                    return;
                }
            } else if key.modifiers.contains(KeyModifiers::CONTROL)
                && matches!(key.code, KeyCode::Char('y') | KeyCode::Char('Y'))
            {
                self.update_cmdline_suggestions_inner(true);
                return;
            }
        }

        // `<C-f>` in Ex command mode opens extended command window with current input
        if kind == CmdKind::Ex
            && key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('f' | 'F'))
        {
            let text = std::mem::take(&mut self.cmd_input);
            self.cmd_cursor = 0;
            self.cmd_history_idx = None;
            self.clear_cmdline_suggestions();
            self.clear_search_preview();
            self.mode = Mode::Normal;
            self.open_command_window(Some(&text));
            return;
        }

        // Ex history navigation (`<Up>`/`<Down>`/`<A-k>`/`<A-j>`)
        if kind == CmdKind::Ex {
            if (key.modifiers.contains(KeyModifiers::ALT) && key.code == KeyCode::Char('k'))
                || (!key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    && key.code == KeyCode::Up)
            {
                self.clear_cmdline_suggestions();
                self.cmd_history_step(true);
                self.update_substitute_preview();
                return;
            }
            if (key.modifiers.contains(KeyModifiers::ALT) && key.code == KeyCode::Char('j'))
                || (!key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    && key.code == KeyCode::Down)
            {
                self.clear_cmdline_suggestions();
                self.cmd_history_step(false);
                self.update_substitute_preview();
                return;
            }
        }

        match key.code {
            KeyCode::Esc => {
                self.cmd_clear_input();
                self.clear_cmdline_suggestions();
                let visual_return = self.cancel_incsearch();
                self.mode = match kind {
                    CmdKind::MulticursorMatch { visual_kind } => visual_kind.to_mode(),
                    CmdKind::SearchForward | CmdKind::SearchBackward => {
                        visual_return.map_or(Mode::Normal, VisualKind::to_mode)
                    }
                    _ => Mode::Normal,
                };
                return;
            }
            KeyCode::Enter => {
                let input = std::mem::take(&mut self.cmd_input);
                self.cmd_cursor = 0;
                self.cmd_history_idx = None;
                self.clear_cmdline_suggestions();
                self.mode = Mode::Normal;
                match kind {
                    CmdKind::Ex => {
                        self.clear_search_preview();
                        self.execute_ex_command(&input).await;
                    }
                    CmdKind::SearchForward => {
                        self.confirm_incsearch(input, true);
                    }
                    CmdKind::SearchBackward => {
                        self.confirm_incsearch(input, false);
                    }
                    CmdKind::HopPattern { for_visual } => {
                        if !input.is_empty() {
                            self.start_hop_pattern(&input, for_visual);
                        }
                    }
                    CmdKind::MulticursorMatch { visual_kind } => {
                        self.clear_search_preview();
                        self.execute_multicursor_match(&input, visual_kind);
                    }
                }
                return;
            }
            _ => {}
        }

        let outcome = self.cmd_line_mut().handle_key(
            key,
            LineEditKeyOptions {
                allow_ctrl_k_kill: true,
                allow_ctrl_d_delete_word: true,
            },
        );
        match outcome {
            LineEditOutcome::Edited => {
                self.cmd_history_idx = None;
                self.notify_cmd_input_changed(kind);
            }
            LineEditOutcome::BackspaceOnEmpty => {
                self.clear_cmdline_suggestions();
                let visual_return = self.cancel_incsearch();
                self.mode = match kind {
                    CmdKind::MulticursorMatch { visual_kind } => visual_kind.to_mode(),
                    CmdKind::SearchForward | CmdKind::SearchBackward => {
                        visual_return.map_or(Mode::Normal, VisualKind::to_mode)
                    }
                    _ => Mode::Normal,
                };
            }
            LineEditOutcome::Moved | LineEditOutcome::Unhandled => {}
        }
    }

    /// Executes a shell command via `:!<command>` (or `:!!` to repeat the previous command).
    pub(crate) async fn execute_shell_command(&mut self, raw: &str) {
        let trimmed = raw.trim();
        let cmd_str = if trimmed == "!" {
            match &self.last_shell_cmd {
                Some(prev) => prev.clone(),
                None => {
                    self.status_message = "E34: No previous command".into();
                    return;
                }
            }
        } else if trimmed.is_empty() {
            self.status_message = "Usage: :!<command>".into();
            return;
        } else {
            trimmed.to_string()
        };
        self.last_shell_cmd = Some(cmd_str.clone());

        let (cwd, active_oil_dir, active_file_path) = match &self.active().kind {
            BufferKind::Oil(dir) => (dir.clone(), Some(dir.clone()), Some(dir.clone())),
            BufferKind::File(path) | BufferKind::Image(path) => {
                (self.workspace_root.clone(), None, Some(path.clone()))
            }
            _ => (self.workspace_root.clone(), None, None),
        };

        let expanded = if let Some(ref p) = active_file_path {
            let quoted = shell_quote_path(p);
            cmd_str
                .split_whitespace()
                .map(|tok| if tok == "%" { quoted.as_str() } else { tok })
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            cmd_str.clone()
        };

        #[cfg(windows)]
        let mut shell_cmd = {
            let comspec = std::env::var_os("COMSPEC")
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| std::ffi::OsString::from("cmd.exe"));
            let mut c = tokio::process::Command::new(comspec);
            c.arg("/C").raw_arg(&expanded);
            c
        };
        #[cfg(not(windows))]
        let mut shell_cmd = {
            let mut c = tokio::process::Command::new("sh");
            c.arg("-c").arg(&expanded);
            c
        };

        let output = match shell_cmd
            .current_dir(vee_core::path::to_os_path(&cwd))
            .output()
            .await
        {
            Ok(out) => out,
            Err(e) => {
                self.set_status_error(format!("!{cmd_str} failed to spawn: {e}"));
                return;
            }
        };

        if let Some(oil_dir) = active_oil_dir {
            let show = self
                .oil_views
                .get(&self.active_buffer)
                .map(|v| v.show_hidden)
                .unwrap_or(true);
            let _ = self.open_oil(&oil_dir, show);
        } else {
            self.check_external_modifications(true);
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let mut combined = String::new();
        combined.push_str(&stdout);
        if !stderr.is_empty() {
            if !combined.is_empty() && !combined.ends_with('\n') {
                combined.push('\n');
            }
            combined.push_str(&stderr);
        }
        if combined.contains('\r') {
            combined = combined.replace("\r\n", "\n");
        }

        let code = output.status.code().unwrap_or(-1);
        let success = output.status.success();
        let line_count = combined.lines().count();

        if combined.trim().is_empty() {
            if success {
                self.status_message = format!("!{cmd_str} (exit 0)");
            } else {
                self.status_message = format!("!{cmd_str} exited with status {code}");
            }
        } else if success && line_count <= 2 && combined.trim().len() <= 160 {
            self.status_message = combined.trim().replace('\n', " | ");
        } else {
            let body = if success {
                combined
            } else {
                format!("[exit {code}]\n{combined}")
            };
            let scratch_id = self.create_buffer(BufferKind::Scratch(format!("!{cmd_str}")), &body);
            self.switch_buffer(scratch_id);
            self.status_message = if success {
                format!("!{cmd_str} ({line_count} lines)")
            } else {
                format!("!{cmd_str} exited with status {code}")
            };
        }
    }

    /// Jumps to 1-based line `one_based` (clamped to `1..=line_count`), placing cursors at
    /// first non-blank (or past Oil's concealed prefix) and recording the origin in the jumplist.
    pub(crate) fn goto_line_number(&mut self, one_based: usize) {
        self.record_current_jump();
        let last_line = self.active().line_count().saturating_sub(1);
        let target_line = one_based.saturating_sub(1).min(last_line);
        let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
        self.move_all_cursors(|rope, _| {
            if is_oil {
                rope.line_to_char(target_line) + Self::oil_line_prefix_len(rope, target_line)
            } else {
                motion::line_first_non_blank(rope, target_line)
            }
        });
    }

    /// Executes Neovim Ex commands (`:w`, `:q`, `:oil`, `:undotree`, `:git`, `:format`, `:theme`, etc.).
    pub async fn execute_ex_command(&mut self, raw: &str) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return;
        }
        if self.cmd_history.last().map(String::as_str) != Some(trimmed) {
            self.cmd_history.push(trimmed.to_string());
        }
        // Handle `:!<command>` shell command execution (and `:!!` to repeat last)
        if let Some(shell_raw) = trimmed.strip_prefix('!') {
            self.execute_shell_command(shell_raw).await;
            return;
        }
        // Handle `:s/pat/rep/g`, `:%s/...`, `:'<,'>s/...`, `:3,10s/...` regex substitution
        if let Some(spec) = parse_substitute_cmd(trimmed) {
            self.execute_substitute(&spec);
            return;
        }

        // Preserve `:%bd` shorthand before general range splitting
        if trimmed == "%bd" {
            self.close_all_buffers();
            return;
        }

        // Parse optional Vim Ex line range prefix (`%`, `'<,'>`, `3,10`, `.,$`, `42`, `$`, ...)
        let (ex_range, after_range) = split_ex_range(trimmed);
        if after_range.is_empty() {
            if let Some(range) = ex_range {
                match self.resolve_ex_range(range) {
                    Ok((_, end_line)) => self.goto_line_number(end_line + 1),
                    Err(msg) => self.status_message = msg,
                }
            }
            return;
        }

        let mut parts = after_range.splitn(2, ' ');
        let cmd = parts.next().unwrap_or("");
        let arg = parts.next().unwrap_or("").trim();

        match cmd {
            "w" | "write" | "w!" | "write!" => {
                let force = cmd.ends_with('!');
                self.save_active_buffer_with((!arg.is_empty()).then_some(arg), force)
                    .await
            }
            "wa" | "wall" | "wa!" | "wall!" => {
                let force = cmd.ends_with('!');
                self.save_all_buffers(force).await;
            }
            "wqa" | "wqall" | "wqa!" | "wqall!" | "xa" | "xall" | "xa!" | "xall!" => {
                let force = cmd.ends_with('!');
                let written = self.save_all_buffers(force).await;
                for bid in written {
                    self.flush_pending_format(bid).await;
                }
                if force {
                    self.should_quit = true;
                } else if let Some(dirty_id) = self.first_dirty_buffer() {
                    self.refuse_quit_for_dirty(dirty_id);
                } else {
                    self.should_quit = true;
                }
            }
            "update" => {
                if self.active().dirty {
                    self.save_active_buffer(None).await;
                }
            }
            "q" | "quit" => {
                if self.cursor_popup.as_ref().is_some_and(|p| p.focused) {
                    self.dismiss_cursor_popup();
                } else if matches!(self.active().kind, BufferKind::CommandWindow) {
                    self.close_command_window();
                } else if self.git_editor_sessions.contains_key(&self.active_buffer) {
                    if self.active().dirty {
                        self.refuse_quit_for_dirty(self.active_buffer);
                    } else {
                        let bid = self.active_buffer;
                        self.close_git_editor_buffer(bid, 0);
                    }
                } else if self.windows.window_count() > 1 {
                    self.window_close();
                } else if let Some(dirty_id) = self.first_dirty_buffer() {
                    self.refuse_quit_for_dirty(dirty_id);
                } else {
                    self.should_quit = true;
                }
            }
            "q!" | "quit!" => {
                if self.cursor_popup.as_ref().is_some_and(|p| p.focused) {
                    self.dismiss_cursor_popup();
                } else if matches!(self.active().kind, BufferKind::CommandWindow) {
                    self.close_command_window();
                } else if self.git_editor_sessions.contains_key(&self.active_buffer) {
                    let bid = self.active_buffer;
                    self.close_git_editor_buffer(bid, 0);
                } else if self.windows.window_count() > 1 {
                    self.window_close();
                } else if let Some(dirty_id) = self.first_other_dirty_buffer() {
                    self.refuse_quit_for_dirty(dirty_id);
                } else {
                    self.should_quit = true;
                }
            }
            "cq" | "cquit" | "cq!" | "cquit!" => {
                if self.git_editor_sessions.contains_key(&self.active_buffer) {
                    let bid = self.active_buffer;
                    self.close_git_editor_buffer(bid, 1);
                } else {
                    self.should_quit = true;
                }
            }
            "qa" | "qall" => {
                if let Some(dirty_id) = self.first_dirty_buffer() {
                    self.refuse_quit_for_dirty(dirty_id);
                } else {
                    self.should_quit = true;
                }
            }
            "qa!" | "qall!" => self.should_quit = true,
            "restart" => self.request_restart(false, arg),
            "restart!" => self.request_restart(true, arg),
            "wq" | "x" => {
                let id = self.active_buffer;
                let was_cmdwin = matches!(self.active().kind, BufferKind::CommandWindow);
                self.save_active_buffer(None).await;
                if was_cmdwin {
                    return;
                }
                self.flush_pending_format(id).await;
                if !self.active().dirty {
                    if self.git_editor_sessions.contains_key(&id) {
                        self.close_git_editor_buffer(id, 0);
                    } else if self.windows.window_count() > 1 {
                        self.window_close();
                    } else if let Some(dirty_id) = self.first_dirty_buffer() {
                        self.refuse_quit_for_dirty(dirty_id);
                    } else {
                        self.should_quit = true;
                    }
                }
            }
            "new" | "enew" => {
                if arg.is_empty() {
                    let id = self.create_buffer(BufferKind::Scratch("[No Name]".into()), "");
                    self.switch_buffer(id);
                } else if let Err(e) = self.open_path(arg).await {
                    self.set_status_error(format!("Error opening {arg}: {e}"));
                }
            }
            "vnew" => {
                self.window_split(SplitDirection::Vertical, SplitPlacement::After, None);
                if arg.is_empty() {
                    let id = self.create_buffer(BufferKind::Scratch("[No Name]".into()), "");
                    self.switch_buffer(id);
                } else if let Err(e) = self.open_path(arg).await {
                    self.set_status_error(format!("Error opening {arg}: {e}"));
                }
            }
            "sp" | "split" => {
                self.window_split(SplitDirection::Horizontal, SplitPlacement::After, None);
                if !arg.is_empty()
                    && let Err(e) = self.open_path(arg).await
                {
                    self.set_status_error(format!("Error opening {arg}: {e}"));
                }
            }
            "vs" | "vsp" | "vsplit" => {
                self.window_split(SplitDirection::Vertical, SplitPlacement::After, None);
                if !arg.is_empty()
                    && let Err(e) = self.open_path(arg).await
                {
                    self.set_status_error(format!("Error opening {arg}: {e}"));
                }
            }
            "clo" | "close" => {
                if !self.window_close() {
                    self.status_message = "Cannot close last window".into();
                }
            }
            "e" | "edit" => {
                if arg.is_empty() {
                    self.reload_buffer(self.active_buffer, false);
                } else if let Err(e) = self.open_path(arg).await {
                    self.set_status_error(format!("Error opening {arg}: {e}"));
                }
            }
            "e!" | "edit!" => {
                if arg.is_empty() {
                    self.reload_buffer(self.active_buffer, true);
                } else {
                    match self.open_path(arg).await {
                        Ok(id) => {
                            self.reload_buffer(id, true);
                        }
                        Err(e) => self.set_status_error(format!("Error opening {arg}: {e}")),
                    }
                }
            }
            "cd" | "chdir" => {
                self.execute_cd_command(arg);
            }
            "checktime" => {
                self.check_external_modifications(true);
            }
            "bn" | "bnext" => self.cycle_buffer(1),
            "bp" | "bprev" => self.cycle_buffer(-1),
            "bd" | "bdelete" => self.delete_buffer(arg, false),
            "bd!" | "bdelete!" => self.delete_buffer(arg, true),
            "%bd" => self.close_all_buffers(),
            "only" | "on" => self.window_only(),
            "theme" | "colorscheme" | "colo" => {
                if arg.is_empty() {
                    self.status_message = format!(
                        "theme: {} (built-in: {})",
                        self.theme.name,
                        Theme::builtin_names().join(", ")
                    );
                } else {
                    let dir = crate::config::themes_dir();
                    match Theme::load(arg, dir.as_deref()) {
                        Ok(t) => {
                            self.config.theme = arg.to_string();
                            self.theme = t;
                            self.status_message = format!("theme: {arg}");
                        }
                        Err(e) => self.set_status_error(format!("theme error: {e}")),
                    }
                }
            }
            "reload" => {
                self.reload_config();
            }
            "config" => match arg {
                "reload" => self.reload_config(),
                "" => self.status_message = "Usage: :config reload".into(),
                other => self.status_message = format!("Unknown config subcommand: {other}"),
            },
            "undotree" => {
                self.open_undotree();
            }
            "quickfix" | "qf" => {
                let mut sub_parts = arg.splitn(2, char::is_whitespace);
                let sub = sub_parts.next().unwrap_or("");
                let sub_arg = sub_parts.next().unwrap_or("").trim();
                match sub {
                    "" | "open" => {
                        self.open_quickfix();
                    }
                    "close" => self.close_quickfix(),
                    "toggle" => self.toggle_quickfix(),
                    "next" => self.quickfix_step(true).await,
                    "prev" => self.quickfix_step(false).await,
                    "clear" => self.clear_quickfix(false),
                    "clear!" => self.clear_quickfix(true),
                    "export" => {
                        self.export_quickfix((!sub_arg.is_empty()).then_some(sub_arg));
                    }
                    "import" => {
                        self.import_quickfix((!sub_arg.is_empty()).then_some(sub_arg));
                    }
                    "add" => {
                        self.quickfix_add((!sub_arg.is_empty()).then_some(sub_arg));
                    }
                    "remove" => {
                        self.quickfix_remove(false);
                    }
                    "remove!" => {
                        self.quickfix_remove(true);
                    }
                    "link" | "linked" => {
                        self.open_quickfix_as_linked();
                    }
                    other => {
                        self.status_message = format!("Unknown quickfix subcommand: {other}");
                    }
                }
            }
            "linked" => {
                self.open_quickfix_as_linked();
            }
            "cn" => {
                self.quickfix_step(true).await;
            }
            "cp" => {
                self.quickfix_step(false).await;
            }
            "oil" => {
                let mut sub_parts = arg.splitn(2, char::is_whitespace);
                let sub = sub_parts.next().unwrap_or("");
                let sub_arg = sub_parts.next().unwrap_or("").trim();
                match sub {
                    "unpack" => self.oil_unpack_at_cursor(),
                    "archive" => {
                        self.oil_archive_at_cursor((!sub_arg.is_empty()).then_some(sub_arg));
                    }
                    _ => {
                        let dir = if arg.is_empty() {
                            self.active()
                                .kind
                                .file_path()
                                .and_then(|p| p.parent().map(PathBuf::from))
                                .unwrap_or_else(|| self.workspace_root.clone())
                        } else {
                            PathBuf::from(arg)
                        };
                        if let Err(e) = self.open_oil(&dir, true) {
                            self.status_message = format!("oil error: {e}");
                        }
                    }
                }
            }
            "format" => {
                self.format_active_buffer(false).await;
            }
            "grapple" => {
                self.execute_grapple_ex_command(arg).await;
            }
            "finder" => match arg {
                "files" => self.open_finder(PickerKind::FindFiles),
                "grep" => self.open_finder(PickerKind::LiveGrep),
                "buffers" => self.open_finder(PickerKind::Buffers),
                "zoxide" => self.open_finder(PickerKind::Zoxide),
                "" => self.status_message = "Usage: :finder <files|grep|buffers|zoxide>".into(),
                other => self.status_message = format!("Unknown finder subcommand: {other}"),
            },
            "treesitter" => {
                self.execute_treesitter_ex_command(arg);
            }
            "spell" => {
                self.execute_spell_ex_command(arg);
            }
            "svg" => {
                let mut sub_parts = arg.splitn(2, char::is_whitespace);
                let sub = sub_parts.next().unwrap_or("");
                let sub_arg = sub_parts.next().unwrap_or("").trim();
                match sub {
                    "preview" => {
                        if let Err(e) = self.preview_svg(sub_arg) {
                            self.set_status_error(format!("SVG preview error: {e}"));
                        }
                    }
                    "" => self.status_message = "Usage: :svg preview [path]".into(),
                    other => self.status_message = format!("Unknown svg subcommand: {other}"),
                }
            }
            "lsp" => {
                let mut lsp_parts = arg.split_whitespace();
                let sub = lsp_parts.next().unwrap_or("");
                match sub {
                    "info" => self.show_lsp_info(),
                    "restart" => self.restart_lsp_for_active_buffer(lsp_parts.next()),
                    "stop" => self.stop_lsp_for_active_buffer(lsp_parts.next()),
                    "start" => self.start_lsp_for_active_buffer(lsp_parts.next()),
                    "action" => {
                        let kinds: Vec<&str> = lsp_parts.collect();
                        let only = if kinds.is_empty() {
                            None
                        } else {
                            Some(kinds.as_slice())
                        };
                        self.lsp_code_actions(only, false).await;
                    }
                    "" => {
                        self.status_message =
                            "Usage: :lsp <info|action|restart|stop|start> [arg]".into()
                    }
                    other => self.status_message = format!("Unknown lsp subcommand: {other}"),
                }
            }
            "set" => match arg {
                "nu" | "number" => self.config.show_line_numbers = true,
                "nonu" | "nonumber" => self.config.show_line_numbers = false,
                "nu!" | "number!" => self.config.show_line_numbers = !self.config.show_line_numbers,
                "rnu" | "relativenumber" => self.config.relative_line_numbers = true,
                "nornu" | "norelativenumber" => self.config.relative_line_numbers = false,
                "rnu!" | "relativenumber!" => {
                    self.config.relative_line_numbers = !self.config.relative_line_numbers;
                }
                "lnu" | "linkednumber" => self.config.linked_line_numbers = true,
                "nolnu" | "nolinkednumber" => self.config.linked_line_numbers = false,
                "lnu!" | "linkednumber!" => {
                    self.config.linked_line_numbers = !self.config.linked_line_numbers;
                }
                "lrnu" | "linkedrelativenumber" => self.config.linked_relative_line_numbers = true,
                "nolrnu" | "nolinkedrelativenumber" => {
                    self.config.linked_relative_line_numbers = false;
                }
                "lrnu!" | "linkedrelativenumber!" => {
                    self.config.linked_relative_line_numbers =
                        !self.config.linked_relative_line_numbers;
                }
                "wrap" => {
                    self.config.wrap = true;
                    self.active_mut().scroll_col = 0;
                }
                "nowrap" => self.config.wrap = false,
                "wrap!" => {
                    self.config.wrap = !self.config.wrap;
                    if self.config.wrap {
                        self.active_mut().scroll_col = 0;
                    }
                }
                "list" => self.config.listchars.enabled = true,
                "nolist" => self.config.listchars.enabled = false,
                "list!" => self.config.listchars.enabled = !self.config.listchars.enabled,
                "trim" | "trim_trailing_whitespace" => {
                    self.config.trim_trailing_whitespace = true;
                }
                "notrim" | "notrim_trailing_whitespace" => {
                    self.config.trim_trailing_whitespace = false;
                }
                "hide_cmdline" | "cmdheight=0" => self.config.hide_cmdline = true,
                s if s.starts_with("clipboard=") => {
                    self.config.clipboard = s["clipboard=".len()..].to_string();
                }
                "nohide_cmdline" | "cmdheight=1" => self.config.hide_cmdline = false,
                "undofile" => self.config.undofile = true,
                "noundofile" => self.config.undofile = false,
                "undofile!" => self.config.undofile = !self.config.undofile,
                "format_on_save" | "fos" => self.config.format.on_save = true,
                "noformat_on_save" | "nofos" => self.config.format.on_save = false,
                "format_on_save!" | "fos!" => {
                    self.config.format.on_save = !self.config.format.on_save;
                }
                "ic" | "ignorecase" => self.config.ignorecase = true,
                "noic" | "noignorecase" => self.config.ignorecase = false,
                "ic!" | "ignorecase!" => self.config.ignorecase = !self.config.ignorecase,
                "scs" | "smartcase" => self.config.smartcase = true,
                "noscs" | "nosmartcase" => self.config.smartcase = false,
                "scs!" | "smartcase!" => self.config.smartcase = !self.config.smartcase,
                "hls" | "hlsearch" => self.config.hlsearch = true,
                "nohls" | "nohlsearch" => self.config.hlsearch = false,
                "hls!" | "hlsearch!" => self.config.hlsearch = !self.config.hlsearch,
                "autotag" => {
                    self.config.autotag.enabled = true;
                    self.status_message = "autotag = on".into();
                }
                "noautotag" => {
                    self.config.autotag.enabled = false;
                    self.status_message = "autotag = off".into();
                }
                "autotag!" => {
                    self.config.autotag.enabled = !self.config.autotag.enabled;
                    self.status_message = format!(
                        "autotag = {}",
                        if self.config.autotag.enabled {
                            "on"
                        } else {
                            "off"
                        }
                    );
                }
                "autosave" => {
                    self.config.auto_save.mode = crate::config::AutoSaveMode::OnModeChange;
                    self.status_message = "auto_save = on_mode_change".into();
                }
                "noautosave" => {
                    self.config.auto_save.mode = crate::config::AutoSaveMode::Off;
                    self.status_message = "auto_save = off".into();
                }
                s if s.starts_with("autosave=") => {
                    let val = &s["autosave=".len()..];
                    if let Some(mode) = crate::config::AutoSaveMode::parse(val) {
                        self.config.auto_save.mode = mode;
                        self.status_message = format!("auto_save = {}", mode.as_str());
                    } else {
                        self.status_message = format!(
                            "Invalid auto_save mode '{val}' (off|on_focus_lost|on_insert_leave|on_mode_change|on_buffer_switch|after_delay)"
                        );
                    }
                }
                "ft?" | "filetype?" => {
                    let cur = self.active().language.as_deref().unwrap_or("");
                    self.status_message = format!("  filetype={cur}");
                }
                s if s.starts_with("ft=") => {
                    self.set_active_filetype(&s["ft=".len()..]);
                }
                s if s.starts_with("filetype=") => {
                    self.set_active_filetype(&s["filetype=".len()..]);
                }
                _ => self.status_message = format!("Unknown option: {arg}"),
            },
            "setlocal" | "setl" => match arg {
                "ft?" | "filetype?" => {
                    let cur = self.active().language.as_deref().unwrap_or("");
                    self.status_message = format!("  filetype={cur}");
                }
                s if s.starts_with("ft=") => {
                    self.set_active_filetype(&s["ft=".len()..]);
                }
                s if s.starts_with("filetype=") => {
                    self.set_active_filetype(&s["filetype=".len()..]);
                }
                _ => self.status_message = format!("Unknown local option: {arg}"),
            },
            "setf" | "setfiletype" => {
                self.set_active_filetype(arg);
            }
            "nohl" | "nohighlight" | "noh" | "nohlsearch" => {
                self.clear_search_and_pop_jumps();
            }
            "trim" => {
                let removed = self.trim_trailing_whitespace_in_active_buffer();
                self.status_message = format!("Trimmed trailing whitespace on {removed} line(s)");
            }
            "sort" | "sort!" => {
                let reverse = cmd.ends_with('!');
                match parse_sort_flags(arg, reverse) {
                    Ok(opts) => {
                        let bounds = match ex_range {
                            Some(range) => self.resolve_ex_range(range),
                            None => Ok((0, self.active().line_count().saturating_sub(1))),
                        };
                        match bounds {
                            Ok((s_line, e_line)) => self.execute_sort_lines(s_line, e_line, opts),
                            Err(msg) => self.status_message = msg,
                        }
                    }
                    Err(msg) => self.status_message = msg,
                }
            }
            _ => {
                if !self.execute_fugitive_ex_command(cmd, arg).await {
                    let msg = format!("Not an editor command: {cmd}");
                    self.status_message = msg.clone();
                    self.upsert_notification(
                        Some("ex:unknown-command".into()),
                        "Command",
                        msg,
                        NotificationLevel::Error,
                        Some(std::time::Duration::from_secs(4)),
                    );
                }
            }
        }
    }

    /// Executes `:cd [path]` / `:chdir [path]`:
    /// - empty arg: change to `$HOME`
    /// - `-`: swap to `previous_workspace_root`
    /// - `%:h` / `%:p:h`: change to the active buffer's directory
    /// - otherwise: unquote/unescape, expand `~` & env vars, resolve relative to `workspace_root`
    pub(crate) fn execute_cd_command(&mut self, arg: &str) {
        let trimmed = arg.trim();
        let target = if trimmed.is_empty() {
            let Some(home) = crate::config::home_dir() else {
                let msg = "Could not determine home directory".to_string();
                self.status_message = msg.clone();
                self.upsert_notification(
                    Some("cwd".to_string()),
                    "Directory",
                    msg,
                    NotificationLevel::Error,
                    Some(std::time::Duration::from_secs(4)),
                );
                return;
            };
            home
        } else if trimmed == "-" {
            let Some(prev) = self.previous_workspace_root.clone() else {
                let msg = "E186: No previous directory".to_string();
                self.status_message = msg.clone();
                self.upsert_notification(
                    Some("cwd".to_string()),
                    "Directory",
                    msg,
                    NotificationLevel::Error,
                    Some(std::time::Duration::from_secs(4)),
                );
                return;
            };
            prev
        } else if matches!(trimmed, "%:h" | "%:p:h") {
            let cur_dir = match &self.active().kind {
                BufferKind::File(p) | BufferKind::Image(p) => p.parent().map(PathBuf::from),
                BufferKind::Oil(d) => Some(d.clone()),
                _ => None,
            };
            let Some(dir) = cur_dir else {
                let msg = "No file path for current buffer".to_string();
                self.status_message = msg.clone();
                self.upsert_notification(
                    Some("cwd".to_string()),
                    "Directory",
                    msg,
                    NotificationLevel::Error,
                    Some(std::time::Duration::from_secs(4)),
                );
                return;
            };
            dir
        } else {
            let unquoted = unquote_cd_arg(trimmed);
            let expanded = crate::config::expand_path_vars(Path::new(&unquoted));
            if expanded.is_absolute() {
                expanded
            } else {
                self.workspace_root.join(expanded)
            }
        };

        self.change_working_directory(target);
    }

    /// Sorts inclusive 0-based lines `start_line..=end_line` in the active buffer using `opts`
    /// as a single undoable transaction, preserving line endings and trailing newline.
    pub(crate) fn execute_sort_lines(
        &mut self,
        start_line: usize,
        end_line: usize,
        opts: motion::SortOptions,
    ) {
        if self.active().readonly {
            self.status_message = "Buffer is read-only".into();
            return;
        }
        let total = self.active().line_count();
        if total == 0 {
            return;
        }
        let s_line = start_line.min(end_line).min(total.saturating_sub(1));
        let e_line = start_line.max(end_line).min(total.saturating_sub(1));

        let (range_start_char, range_end_char, replacement, before_count, after_count, unchanged) = {
            let buf = self.active();
            let range_start_char = buf.rope.line_to_char(s_line);
            let range_end_char = if e_line + 1 < buf.rope.len_lines() {
                buf.rope.line_to_char(e_line + 1)
            } else {
                buf.rope.len_chars()
            };

            let mut owned_lines: Vec<String> = Vec::with_capacity(e_line - s_line + 1);
            let mut has_crlf = false;
            let mut last_had_newline = false;
            for l in s_line..=e_line {
                let slice = buf.rope.line(l).to_string();
                let line_crlf = slice.ends_with("\r\n");
                let line_nl = slice.ends_with('\n');
                if line_crlf {
                    has_crlf = true;
                }
                if l == e_line {
                    last_had_newline = line_nl;
                }
                let stripped = if line_crlf {
                    &slice[..slice.len() - 2]
                } else if line_nl {
                    &slice[..slice.len() - 1]
                } else {
                    slice.as_str()
                };
                owned_lines.push(stripped.to_string());
            }

            let refs: Vec<&str> = owned_lines.iter().map(String::as_str).collect();
            let sorted = motion::sort_lines(&refs, opts);
            let eol = if has_crlf { "\r\n" } else { "\n" };
            let mut replacement = sorted.join(eol);
            if last_had_newline {
                replacement.push_str(eol);
            }
            let unchanged = buf.rope.slice(range_start_char..range_end_char) == replacement;
            (
                range_start_char,
                range_end_char,
                replacement,
                owned_lines.len(),
                sorted.len(),
                unchanged,
            )
        };

        if !unchanged {
            let tx = Transaction::from_changes(vec![Change::new(
                range_start_char,
                range_end_char,
                replacement,
            )]);
            self.apply_tx(tx, "sort", Assoc::Before);
            let buf = self.active_mut();
            let target_line = s_line.min(buf.line_count().saturating_sub(1));
            let pos = motion::line_first_non_blank(&buf.rope, target_line);
            buf.cursors = CursorSet::single(Cursor::point(pos));
            self.clamp_normal_cursors();
        }
        self.status_message = if after_count < before_count {
            format!("Sorted {before_count} -> {after_count} unique line(s)")
        } else {
            format!("Sorted {after_count} line(s)")
        };
    }

    /// `:w` / `:w!`: without `force`, refuses (with a `(y/n)` prompt) to clobber a file that
    /// changed on disk since it was read.
    /// Opens the extended command-line split buffer (`q:` or `<C-f>` in Ex mode).
    pub(crate) fn open_command_window(&mut self, initial: Option<&str>) {
        if matches!(self.active().kind, BufferKind::CommandWindow) {
            self.status_message = "Already in command-line window".into();
            return;
        }
        let origin_win = self.windows.active;
        let origin_buf = self.active_buffer;
        self.cmdwin_origin = Some((origin_win, origin_buf));

        let mut lines = self.cmd_history.clone();
        lines.push(initial.unwrap_or("").to_string());
        let text = lines.join("\n");
        let last_line_idx = lines.len().saturating_sub(1);

        let buf_id = self.create_buffer(BufferKind::CommandWindow, &text);
        if let Some(buf) = self.buffers.get_mut(&buf_id) {
            let line_start = buf.rope.line_to_char(last_line_idx);
            let line_end = motion::line_last_char(&buf.rope, last_line_idx, true);
            let pos = if initial.is_some_and(|s| !s.is_empty()) {
                line_end
            } else {
                line_start
            };
            buf.cursors = CursorSet::single(Cursor::point(pos));
        }

        self.windows.split_root(
            SplitDirection::Horizontal,
            SplitPlacement::After,
            buf_id,
            0.25,
        );
        self.sync_active_buffer_from_window();
        self.mode = Mode::Normal;
        self.status_message = "Extended command mode (:w to run current line, :q to close)".into();
    }

    /// Closes the extended command-line split buffer, restores the originating window/buffer,
    /// and returns the trimmed command text from the cursor's line.
    pub(crate) fn close_command_window(&mut self) -> Option<String> {
        if !matches!(self.active().kind, BufferKind::CommandWindow) {
            return None;
        }
        let cmdwin_id = self.active_buffer;
        let cmd_text = {
            let buf = self.active();
            let (line, _) = buf.cursor_line_col(buf.cursors.primary().head);
            buf.rope.line(line).to_string().trim().to_string()
        };

        self.windows.close_active();
        self.purge_buffer_metadata(cmdwin_id);

        if let Some((origin_win, origin_buf)) = self.cmdwin_origin.take() {
            if self.windows.windows.contains_key(&origin_win) {
                self.windows.active = origin_win;
            }
            if self.buffers.contains_key(&origin_buf) {
                self.active_buffer = origin_buf;
                if let Some(w) = self.windows.windows.get_mut(&self.windows.active) {
                    w.buffer = origin_buf;
                }
            }
        }
        self.sync_active_buffer_from_window();
        Some(cmd_text)
    }

    pub(crate) fn substitute_search_options(&self, flags: &str) -> motion::SearchOptions {
        let mut opts = self.search_options();
        for ch in flags.chars() {
            match ch {
                'i' => {
                    opts.ignore_case = true;
                    opts.smart_case = false;
                }
                'I' => {
                    opts.ignore_case = false;
                    opts.smart_case = false;
                }
                _ => {}
            }
        }
        opts
    }

    /// Resolves an `ExRangeSpec` into an inclusive 0-based `(start_line, end_line)` pair in the active buffer.
    pub(crate) fn resolve_ex_range(&self, range: ExRangeSpec) -> Result<(usize, usize), String> {
        let buf = self.active();
        let last_line = buf.line_count().saturating_sub(1);
        let cur_line = buf
            .rope
            .char_to_line(buf.cursors.primary().head.min(buf.rope.len_chars()))
            .min(last_line);
        let marks = self
            .last_visual_selection
            .get(&self.active_buffer)
            .map(|sel| sel.line_range);

        let resolve_addr = |addr: ExLineAddrSpec| -> Result<usize, String> {
            let base = match addr.base {
                ExLineBase::Number(n) => n.saturating_sub(1).min(last_line),
                ExLineBase::Current => cur_line,
                ExLineBase::Last => last_line,
                ExLineBase::VisualStart => marks
                    .map(|(s, _)| s.min(last_line))
                    .ok_or_else(|| "E20: Mark not set".to_string())?,
                ExLineBase::VisualEnd => marks
                    .map(|(_, e)| e.min(last_line))
                    .ok_or_else(|| "E20: Mark not set".to_string())?,
            };
            let shifted = (base as isize).saturating_add(addr.offset);
            Ok(shifted.clamp(0, last_line as isize) as usize)
        };

        match range {
            ExRangeSpec::WholeBuffer => Ok((0, last_line)),
            ExRangeSpec::Single(addr) => {
                let l = resolve_addr(addr)?;
                Ok((l, l))
            }
            ExRangeSpec::Span(a, b) => {
                let la = resolve_addr(a)?;
                let lb = resolve_addr(b)?;
                Ok((la.min(lb), la.max(lb)))
            }
        }
    }

    /// Returns `(is_visual_line, selection_ranges)` to keep highlighted while in Ex command mode
    /// whenever `cmd_input` begins with a visual-mark range (`'<,'>`, `'<+1,'>-1`, `'<`, etc.).
    pub(crate) fn ex_cmdline_visual_highlight(&self) -> Option<(bool, Vec<(usize, usize)>)> {
        if self.mode != Mode::Command(CmdKind::Ex) {
            return None;
        }
        let (Some(range), after_range) = split_ex_range(&self.cmd_input) else {
            return None;
        };
        // Avoid mis-highlighting while the second address is half-deleted (e.g. `'<,'`).
        if !range.uses_visual_marks() || after_range.starts_with([',', ';']) {
            return None;
        }
        let buf = self.active();
        let sel = self.last_visual_selection.get(&self.active_buffer)?;
        if range.is_exact_visual_span() && sel.buf_version == buf.version {
            return Some((sel.kind == VisualKind::Line, sel.char_ranges.clone()));
        }
        let (sl, el) = self.resolve_ex_range(range).ok()?;
        let start_char = buf.rope.line_to_char(sl);
        let end_char = buf.rope.line_to_char(el);
        Some((true, vec![(start_char, end_char)]))
    }

    pub(crate) fn clear_search_preview(&mut self) {
        self.incsearch_matches.clear();
        self.substitute_previews.clear();
    }

    pub(crate) fn update_substitute_preview(&mut self) {
        let trimmed = self.cmd_input.trim_start();
        let Some(spec) = parse_substitute_cmd(trimmed) else {
            self.clear_search_preview();
            return;
        };
        if spec.pattern.is_empty() {
            self.clear_search_preview();
            return;
        }
        let (s_line, e_line) = match spec.range {
            Some(range) => match self.resolve_ex_range(range) {
                Ok(bounds) => bounds,
                Err(_) => {
                    self.clear_search_preview();
                    return;
                }
            },
            None => {
                let buf = self.active();
                let cur_line = buf
                    .rope
                    .char_to_line(buf.cursors.primary().head.min(buf.rope.len_chars()))
                    .min(buf.line_count().saturating_sub(1));
                (cur_line, cur_line)
            }
        };
        let opts = self.substitute_search_options(&spec.flags);
        let (start_char, slice_text) = {
            let buf = self.active();
            let sc = buf.rope.line_to_char(s_line);
            let ec = if e_line + 1 < buf.rope.len_lines() {
                buf.rope.line_to_char(e_line + 1)
            } else {
                buf.rope.len_chars()
            };
            (sc, buf.rope.slice(sc..ec).to_string())
        };

        // Preview inline replacements whenever replacement text is non-empty, or when the
        // user explicitly typed the closing delimiter (`:%s/pat//`) to preview deletion.
        // Keeping `:%s/pat/` (like `<leader>rr` prefill) as match-only highlight avoids
        // making matched words vanish before the user starts typing a replacement.
        let active_replacement = spec
            .replacement
            .as_deref()
            .filter(|rep| !rep.is_empty() || spec.has_flags_delim);

        if let Some(rep) = active_replacement {
            let spans = match motion::substitute_preview_spans(
                &slice_text,
                start_char,
                &spec.pattern,
                rep,
                opts,
            ) {
                Ok(s) => s,
                Err(_) => {
                    self.clear_search_preview();
                    return;
                }
            };
            self.incsearch_matches = spans.iter().map(|&(s, e, _)| (s, e)).collect();
            self.substitute_previews = spans
                .into_iter()
                .map(|(start_char, end_char, replacement)| SubstitutePreview {
                    start_char,
                    end_char,
                    replacement,
                })
                .collect();
        } else {
            self.substitute_previews.clear();
            let matches = match motion::search_rope(&self.active().rope, &spec.pattern, opts) {
                Ok(m) => m,
                Err(_) => {
                    self.incsearch_matches.clear();
                    return;
                }
            };
            let buf = self.active();
            let end_char = if e_line + 1 < buf.rope.len_lines() {
                buf.rope.line_to_char(e_line + 1)
            } else {
                buf.rope.len_chars()
            };
            self.incsearch_matches = matches
                .into_iter()
                .filter(|&(s, e)| s >= start_char && e <= end_char)
                .collect();
        }
    }

    pub(crate) fn execute_substitute(&mut self, spec: &SubstituteSpec) {
        let Some(rep) = spec.replacement.as_deref() else {
            self.status_message = "Usage: :%s/pattern/replacement/g".into();
            return;
        };
        if spec.pattern.is_empty() {
            return;
        }
        let (s_line, e_line) = match spec.range {
            Some(range) => match self.resolve_ex_range(range) {
                Ok(bounds) => bounds,
                Err(msg) => {
                    self.status_message = msg;
                    return;
                }
            },
            None => {
                let buf = self.active();
                let cur_line = buf
                    .rope
                    .char_to_line(buf.cursors.primary().head.min(buf.rope.len_chars()))
                    .min(buf.line_count().saturating_sub(1));
                (cur_line, cur_line)
            }
        };
        let opts = self.substitute_search_options(&spec.flags);
        let orig = self.active().text();
        let (start_byte, end_byte) = {
            let buf = self.active();
            let sb = buf.rope.line_to_byte(s_line);
            let eb = if e_line + 1 < buf.rope.len_lines() {
                buf.rope.line_to_byte(e_line + 1)
            } else {
                buf.rope.len_bytes()
            };
            (sb, eb)
        };
        let slice = &orig[start_byte..end_byte];
        let (replaced, count) = match motion::substitute_regex(slice, &spec.pattern, rep, opts) {
            Ok((new_slice, cnt)) => {
                let mut out = String::with_capacity(orig.len());
                out.push_str(&orig[..start_byte]);
                out.push_str(&new_slice);
                out.push_str(&orig[end_byte..]);
                (out, cnt)
            }
            Err(e) => {
                self.status_message = format!("Invalid regex: {e}");
                return;
            }
        };
        if count == 0 || replaced == orig {
            self.status_message = format!("Pattern not found: {}", spec.pattern);
            return;
        }
        let tx = diff_to_transaction(&orig, &replaced);
        self.apply_tx(tx, "substitute", Assoc::Before);
        self.clamp_normal_cursors();
        self.status_message = format!(
            "Replaced {count} occurrence(s): '{}' -> '{rep}'",
            spec.pattern
        );
    }

    pub(crate) fn begin_incsearch(&mut self) {
        let visual_kind = VisualKind::from_mode(self.mode);
        let count = self.take_count();
        let id = self.active_buffer;
        let buf = self.active();
        self.search_origin = Some(SearchOrigin {
            buffer: id,
            cursors: buf.cursors.clone(),
            scroll_line: buf.scroll_line,
            scroll_sub_row: buf.scroll_sub_row,
            scroll_col: buf.scroll_col,
            folded_ranges: buf.folded_ranges.clone(),
            visual_kind,
            count,
        });
        self.clear_search_preview();
    }

    pub(crate) fn restore_search_origin(&mut self, origin: &SearchOrigin) {
        if let Some(buf) = self.buffers.get_mut(&origin.buffer) {
            buf.cursors = origin.cursors.clone();
            buf.scroll_line = origin.scroll_line;
            buf.scroll_sub_row = origin.scroll_sub_row;
            buf.scroll_col = origin.scroll_col;
            buf.folded_ranges = origin.folded_ranges.clone();
        }
    }

    pub(crate) fn cancel_incsearch(&mut self) -> Option<VisualKind> {
        self.clear_search_preview();
        if let Some(origin) = self.search_origin.take() {
            let vk = origin.visual_kind;
            self.restore_search_origin(&origin);
            vk
        } else {
            None
        }
    }

    pub(crate) fn search_options(&self) -> motion::SearchOptions {
        motion::SearchOptions {
            ignore_case: self.config.ignorecase,
            smart_case: self.config.smartcase,
            regex: true,
        }
    }

    pub(crate) fn clear_search_and_pop_jumps(&mut self) {
        self.search_active = false;
        self.last_search.clear();
        self.active_search_cache = None;
        self.clear_search_preview();
        self.pop_search_jumps();
    }

    pub(crate) fn search_matches_for_pattern(
        &self,
        buf_id: BufferId,
        pattern: &str,
    ) -> Result<Vec<(usize, usize)>, String> {
        let Some(buf) = self.buffers.get(&buf_id) else {
            return Ok(Vec::new());
        };
        let mut matches = motion::search_rope(&buf.rope, pattern, self.search_options())?;
        if matches!(buf.kind, BufferKind::Linked) {
            let len = buf.rope.len_chars();
            matches.retain(|&(s, _)| {
                let l = buf.rope.char_to_line(s.min(len));
                !self.is_linked_header_line(buf_id, l)
            });
        }
        Ok(matches)
    }

    pub(crate) fn ensure_active_search_matches(&mut self) -> Result<&[(usize, usize)], String> {
        let buf_id = self.active_buffer;
        let buf_version = self.active().version;
        let ignorecase = self.config.ignorecase;
        let smartcase = self.config.smartcase;
        let hit = self.active_search_cache.as_ref().is_some_and(|c| {
            c.buffer_id == buf_id
                && c.buffer_version == buf_version
                && c.pattern == self.last_search
                && c.ignorecase == ignorecase
                && c.smartcase == smartcase
        });
        if !hit {
            let matches = self.search_matches_for_pattern(buf_id, &self.last_search)?;
            self.active_search_cache = Some(ActiveSearchCache {
                buffer_id: buf_id,
                buffer_version: buf_version,
                pattern: self.last_search.clone(),
                ignorecase,
                smartcase,
                matches,
            });
        }
        Ok(self
            .active_search_cache
            .as_ref()
            .map_or(&[], |c| c.matches.as_slice()))
    }

    pub(crate) fn active_search_count(&mut self) -> Option<(usize, usize)> {
        if !self.search_active
            || self.last_search.is_empty()
            || matches!(
                self.mode,
                Mode::Command(
                    CmdKind::SearchForward
                        | CmdKind::SearchBackward
                        | CmdKind::MulticursorMatch { .. }
                )
            )
        {
            return None;
        }
        let cur_pos = self.active().cursors.primary().head;
        let matches = self.ensure_active_search_matches().ok()?;
        let total = matches.len();
        if total == 0 {
            return None;
        }
        let curr = matches.partition_point(|&(s, _)| s <= cur_pos);
        Some((curr, total))
    }

    pub(crate) fn update_incsearch(&mut self, forward: bool) {
        self.incsearch_matches.clear();
        if self.cmd_input.is_empty() {
            if let Some(origin) = self.search_origin.clone() {
                self.restore_search_origin(&origin);
            }
            return;
        }

        let matches = match self.search_matches_for_pattern(self.active_buffer, &self.cmd_input) {
            Ok(m) => m,
            Err(_) => {
                if let Some(origin) = self.search_origin.clone() {
                    self.restore_search_origin(&origin);
                }
                return;
            }
        };

        let origin = self
            .search_origin
            .as_ref()
            .filter(|o| o.buffer == self.active_buffer)
            .cloned();

        if matches.is_empty() {
            if let Some(ref origin) = origin {
                self.restore_search_origin(origin);
            }
            return;
        }

        if let Some(ref origin) = origin {
            self.active_mut().folded_ranges = origin.folded_ranges.clone();
        }

        if let Some(ref origin) = origin
            && origin.visual_kind.is_some()
        {
            let mut cursors = origin.cursors.clone();
            let mut unfold_positions = Vec::with_capacity(cursors.len());
            for c in cursors.cursors_mut() {
                if let Some(s) = pick_search_match(&matches, c.head, forward, true) {
                    c.head = s;
                    c.sticky_col = None;
                    unfold_positions.push(s);
                }
            }
            let buf = self.active_mut();
            buf.cursors = cursors;
            let len = buf.rope.len_chars();
            for s in unfold_positions {
                let line = buf.rope.char_to_line(s.min(len));
                if buf.is_line_hidden_by_fold(line) {
                    buf.unfold_line(line);
                }
            }
        } else {
            let origin_pos = origin
                .as_ref()
                .map(|o| o.cursors.primary().head)
                .unwrap_or_else(|| self.active().cursors.primary().head);
            if let Some(s) = pick_search_match(&matches, origin_pos, forward, true) {
                let buf = self.active_mut();
                buf.cursors = CursorSet::single(Cursor::point(s));
                let line = buf.rope.char_to_line(s.min(buf.rope.len_chars()));
                if buf.is_line_hidden_by_fold(line) {
                    buf.unfold_line(line);
                }
            } else if let Some(ref origin) = origin {
                self.restore_search_origin(origin);
            }
        }

        self.incsearch_matches = matches;
    }

    pub(crate) fn confirm_incsearch(&mut self, input: String, forward: bool) {
        let origin = self.search_origin.take();
        let visual_kind = origin.as_ref().and_then(|o| o.visual_kind);
        let count = origin.as_ref().map_or(1, |o| o.count.max(1));
        self.clear_search_preview();
        if let Some(origin) = origin {
            self.restore_search_origin(&origin);
        }
        self.mode = visual_kind.map_or(Mode::Normal, VisualKind::to_mode);
        if input.is_empty() {
            return;
        }
        self.last_search = input;
        self.last_search_forward = forward;
        self.active_search_cache = None;
        for _ in 0..count {
            self.search_next(forward);
        }
    }

    pub(crate) fn search_next(&mut self, forward: bool) {
        if self.last_search.is_empty() {
            return;
        }
        let matches_len = match self.ensure_active_search_matches() {
            Ok(m) => m.len(),
            Err(err) => {
                self.search_active = false;
                self.active_search_cache = None;
                self.status_message = format!("Invalid regex: {err}");
                return;
            }
        };
        if matches_len == 0 {
            self.search_active = false;
            self.active_search_cache = None;
            self.status_message = format!("Pattern not found: {}", self.last_search);
            return;
        }
        self.search_active = true;
        self.record_current_search_jump();
        if VisualKind::from_mode(self.mode).is_some() {
            let targets: Vec<Option<usize>> = {
                let matches = self
                    .active_search_cache
                    .as_ref()
                    .map_or(&[][..], |c| c.matches.as_slice());
                self.active()
                    .cursors
                    .cursors()
                    .iter()
                    .map(|c| pick_search_match(matches, c.head, forward, false))
                    .collect()
            };
            let buf = self.active_mut();
            let mut unfold_positions = Vec::with_capacity(targets.len());
            for (c, target) in buf.cursors.cursors_mut().iter_mut().zip(targets) {
                if let Some(s) = target {
                    c.head = s;
                    c.sticky_col = None;
                    unfold_positions.push(s);
                }
            }
            let len = buf.rope.len_chars();
            for s in unfold_positions {
                let line = buf.rope.char_to_line(s.min(len));
                if buf.is_line_hidden_by_fold(line) {
                    buf.unfold_line(line);
                }
            }
        } else {
            let cur = self.active().cursors.primary().head;
            let target = self
                .active_search_cache
                .as_ref()
                .and_then(|c| pick_search_match(&c.matches, cur, forward, false));
            if let Some(s) = target {
                let buf = self.active_mut();
                buf.cursors = CursorSet::single(Cursor::point(s));
                let line = buf.rope.char_to_line(s.min(buf.rope.len_chars()));
                if buf.is_line_hidden_by_fold(line) {
                    buf.unfold_line(line);
                }
            }
        }
    }

    pub(crate) fn search_word_under_cursor(&mut self, forward: bool, count: usize) {
        let buf = self.active();
        if let Some((s, e)) = motion::word_range_at(&buf.rope, buf.cursors.primary().head, false) {
            let word = buf.rope.slice(s..e).to_string();
            self.last_search = format!(r"\<{}\>", motion::escape_regex(&word));
            self.last_search_forward = forward;
            self.active_search_cache = None;
            for _ in 0..count.max(1) {
                self.search_next(forward);
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExLineBase {
    Number(usize),
    Current,
    Last,
    VisualStart,
    VisualEnd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ExLineAddrSpec {
    base: ExLineBase,
    offset: isize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExRangeSpec {
    WholeBuffer,
    Single(ExLineAddrSpec),
    Span(ExLineAddrSpec, ExLineAddrSpec),
}

impl ExRangeSpec {
    /// Returns `true` when the range references a visual mark (`'<` or `'>`).
    pub(crate) fn uses_visual_marks(self) -> bool {
        let is_vis =
            |a: ExLineAddrSpec| matches!(a.base, ExLineBase::VisualStart | ExLineBase::VisualEnd);
        match self {
            Self::WholeBuffer => false,
            Self::Single(a) => is_vis(a),
            Self::Span(a, b) => is_vis(a) || is_vis(b),
        }
    }

    /// Returns `true` for an unmodified `'<,'>` (or `'>, '<`) visual span.
    pub(crate) fn is_exact_visual_span(self) -> bool {
        match self {
            Self::Span(a, b) if a.offset == 0 && b.offset == 0 => matches!(
                (a.base, b.base),
                (ExLineBase::VisualStart, ExLineBase::VisualEnd)
                    | (ExLineBase::VisualEnd, ExLineBase::VisualStart)
            ),
            _ => false,
        }
    }
}

pub(crate) fn parse_ex_line_addr(input: &str) -> Option<(ExLineAddrSpec, &str)> {
    let s = input.trim_start();
    let (base, mut rest) = if let Some(r) = s.strip_prefix("'<") {
        (ExLineBase::VisualStart, r)
    } else if let Some(r) = s.strip_prefix("'>") {
        (ExLineBase::VisualEnd, r)
    } else if let Some(r) = s.strip_prefix('.') {
        (ExLineBase::Current, r)
    } else if let Some(r) = s.strip_prefix('$') {
        (ExLineBase::Last, r)
    } else if s.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        let len = s.bytes().take_while(u8::is_ascii_digit).count();
        let num = s[..len].parse::<usize>().unwrap_or(usize::MAX);
        (ExLineBase::Number(num), &s[len..])
    } else if s.starts_with('+') || s.starts_with('-') {
        (ExLineBase::Current, s)
    } else {
        return None;
    };

    let mut offset: isize = 0;
    loop {
        let trimmed = rest.trim_start();
        let sign = if trimmed.starts_with('+') {
            1isize
        } else if trimmed.starts_with('-') {
            -1isize
        } else {
            break;
        };
        let after_sign = &trimmed[1..];
        let digits_len = after_sign.bytes().take_while(u8::is_ascii_digit).count();
        let delta = if digits_len == 0 {
            1isize
        } else {
            after_sign[..digits_len]
                .parse::<isize>()
                .unwrap_or(isize::MAX)
        };
        offset = offset.saturating_add(sign.saturating_mul(delta));
        rest = &after_sign[digits_len..];
    }

    Some((ExLineAddrSpec { base, offset }, rest))
}

/// Splits an optional Vim Ex line range (`%`, `'<,'>`, `3,10`, `.,$`, `42`, `$`, etc.)
/// from the start of `input`, returning `(Some(range), rest_trimmed)` or `(None, input)`.
pub(crate) fn split_ex_range(input: &str) -> (Option<ExRangeSpec>, &str) {
    let s = input.trim_start();
    if let Some(rest) = s.strip_prefix('%') {
        return (Some(ExRangeSpec::WholeBuffer), rest.trim_start());
    }
    let Some((first, after_first)) = parse_ex_line_addr(s) else {
        return (None, s);
    };
    let after_ws = after_first.trim_start();
    if let Some(after_sep) = after_ws
        .strip_prefix(',')
        .or_else(|| after_ws.strip_prefix(';'))
        && let Some((second, after_second)) = parse_ex_line_addr(after_sep)
    {
        return (
            Some(ExRangeSpec::Span(first, second)),
            after_second.trim_start(),
        );
    }
    (Some(ExRangeSpec::Single(first)), after_ws)
}

pub(crate) struct SubstituteSpec {
    range: Option<ExRangeSpec>,
    pattern: String,
    replacement: Option<String>,
    flags: String,
    has_flags_delim: bool,
}

pub(crate) fn parse_substitute_cmd(input: &str) -> Option<SubstituteSpec> {
    let (range, after_range) = split_ex_range(input);
    let rest = after_range.strip_prefix('s')?;
    let mut chars = rest.chars();
    let delim = chars.next()?;
    if delim.is_alphanumeric() || delim.is_whitespace() || delim == '\\' || delim == '"' {
        return None;
    }

    let mut segments: Vec<String> = Vec::with_capacity(3);
    let mut current = String::new();
    let mut escaped = false;
    for ch in chars {
        if escaped {
            if ch == delim {
                current.push(delim);
            } else {
                current.push('\\');
                current.push(ch);
            }
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == delim && segments.len() < 2 {
            segments.push(std::mem::take(&mut current));
        } else {
            current.push(ch);
        }
    }
    if escaped {
        current.push('\\');
    }
    segments.push(current);

    let pattern = segments.first().cloned().unwrap_or_default();
    let replacement = segments.get(1).cloned();
    let flags = segments.get(2).cloned().unwrap_or_default();
    let has_flags_delim = segments.len() >= 3;
    Some(SubstituteSpec {
        range,
        pattern,
        replacement,
        flags,
        has_flags_delim,
    })
}

pub(crate) fn parse_sort_flags(flags: &str, reverse: bool) -> Result<motion::SortOptions, String> {
    let mut opts = motion::SortOptions {
        reverse,
        ..Default::default()
    };
    for ch in flags.chars() {
        if ch.is_whitespace() {
            continue;
        }
        match ch {
            '!' => opts.reverse = true,
            'i' => opts.ignore_case = true,
            'n' => opts.numeric = true,
            'u' => opts.unique = true,
            other => {
                return Err(format!(
                    "Invalid sort flag '{other}' (supported: !, i, n, u)"
                ));
            }
        }
    }
    Ok(opts)
}

pub(crate) fn normalize_filetype(raw: &str) -> String {
    vee_core::normalize_language_id(raw).into_owned()
}

fn pick_search_match(
    matches: &[(usize, usize)],
    pos: usize,
    forward: bool,
    inclusive: bool,
) -> Option<usize> {
    if forward {
        matches
            .iter()
            .find(|&&(s, _)| if inclusive { s >= pos } else { s > pos })
            .or_else(|| matches.first())
            .map(|&(s, _)| s)
    } else {
        matches
            .iter()
            .rev()
            .find(|&&(s, _)| s < pos)
            .or_else(|| matches.last())
            .map(|&(s, _)| s)
    }
}

fn unquote_cd_arg(raw: &str) -> String {
    if raw.len() >= 2
        && ((raw.starts_with('"') && raw.ends_with('"'))
            || (raw.starts_with('\'') && raw.ends_with('\'')))
    {
        return raw[1..raw.len() - 1].to_string();
    }
    #[cfg(not(windows))]
    if raw.contains("\\ ") {
        return raw.replace("\\ ", " ");
    }
    raw.to_string()
}

pub(crate) fn shell_quote_path(path: &Path) -> String {
    let s = vee_core::path::to_os_path_string(path);
    #[cfg(windows)]
    {
        format!("\"{}\"", s.replace('"', "\\\""))
    }
    #[cfg(not(windows))]
    {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}
