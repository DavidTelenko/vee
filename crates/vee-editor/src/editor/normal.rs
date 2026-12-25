use super::*;

impl Editor {
    pub(super) async fn handle_normal_key(&mut self, key: KeyEvent) {
        // Unified buffer stack (`Ctrl+o` / `Ctrl+i`) and cross-buffer jump stack (`Alt+o` / `Alt+i`)
        // work identically across ALL buffer types ("Everything is a buffer").
        if matches!(self.pending, Pending::None) {
            if key.modifiers == KeyModifiers::CONTROL {
                match key.code {
                    KeyCode::Char('o') => {
                        self.buffer_prev();
                        return;
                    }
                    KeyCode::Char('i') => {
                        self.buffer_next();
                        return;
                    }
                    _ => {}
                }
            } else if key.modifiers == KeyModifiers::ALT {
                match key.code {
                    KeyCode::Char('o') => {
                        self.jump_back();
                        return;
                    }
                    KeyCode::Char('i') => {
                        self.jump_forward();
                        return;
                    }
                    _ => {}
                }
            }
        }

        // Handle pending multi-key sequences first
        match self.pending.clone() {
            Pending::None => {}
            Pending::Register => {
                self.pending = Pending::None;
                if let KeyCode::Char(c) = key.code {
                    self.active_register = Some(c);
                }
                return;
            }
            Pending::Z => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('z') => self.scroll_cursor_viewport(0),
                    KeyCode::Char('t') => self.scroll_cursor_viewport(-1),
                    KeyCode::Char('b') => self.scroll_cursor_viewport(1),
                    KeyCode::Char('=') => self.spell_suggestions(false).await,
                    KeyCode::Char('a') => self.toggle_fold_at_cursor(),
                    KeyCode::Char('c') => self.close_fold_at_cursor(),
                    KeyCode::Char('o') => self.open_fold_at_cursor(),
                    KeyCode::Char('M') => self.close_all_folds(),
                    KeyCode::Char('R') => self.open_all_folds(),
                    _ => {}
                }
                return;
            }
            Pending::Q => {
                self.pending = Pending::None;
                if key.code == KeyCode::Char(':') {
                    self.open_command_window(None);
                }
                return;
            }
            Pending::FindChar { forward, till } => {
                self.pending = Pending::None;
                if let KeyCode::Char(ch) = key.code {
                    let count = self.take_count();
                    let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                    self.last_find_char = Some((ch, forward, till));
                    self.move_all_cursors(|rope, c| {
                        Self::oil_find_char_on_line(
                            rope, is_oil, c.head, ch, forward, till, count, false,
                        )
                        .unwrap_or(c.head)
                    });
                }
                return;
            }
            Pending::HopPrefix => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('d') => self.start_hop_word(false),
                    KeyCode::Char('f') => {
                        self.pending = Pending::HopChar1 { for_visual: false };
                        self.status_message = "Hop char: ".into();
                    }
                    KeyCode::Char('l') => self.start_hop_lines(false),
                    KeyCode::Char('/') => {
                        self.cmd_clear_input();
                        self.mode = Mode::Command(CmdKind::HopPattern { for_visual: false });
                    }
                    _ => {}
                }
                return;
            }
            Pending::HopChar1 { for_visual } => {
                self.pending = Pending::None;
                self.status_message.clear();
                if let KeyCode::Char(ch) = key.code {
                    self.start_hop_char1(ch, for_visual);
                }
                return;
            }
            Pending::ReplaceChar => {
                self.pending = Pending::None;
                let count = self.take_count();
                if let KeyCode::Char(ch) = key.code {
                    let mut end_positions = Vec::new();
                    let changes: Vec<Change> = self
                        .active()
                        .cursors
                        .cursors()
                        .iter()
                        .filter_map(|c| {
                            let rope = &self.active().rope;
                            let len = rope.len_chars();
                            if c.head < len && rope.char(c.head) != '\n' {
                                let line = rope.char_to_line(c.head);
                                let eol = motion::line_last_char(rope, line, true);
                                if c.head + count <= eol {
                                    let repl: String = std::iter::repeat_n(ch, count).collect();
                                    end_positions.push(c.head + count - 1);
                                    Some(Change::new(c.head, c.head + count, repl))
                                } else {
                                    None
                                }
                            } else {
                                None
                            }
                        })
                        .collect();
                    if !changes.is_empty() {
                        self.apply_tx(
                            Transaction::from_changes(changes),
                            "replace char",
                            Assoc::Before,
                        );
                        if count > 1 && end_positions.len() == self.active().cursors.cursors().len()
                        {
                            for (c, pos) in self
                                .active_mut()
                                .cursors
                                .cursors_mut()
                                .iter_mut()
                                .zip(end_positions)
                            {
                                c.head = pos;
                                c.anchor = pos;
                                c.sticky_col = None;
                            }
                        }
                    }
                }
                return;
            }
            Pending::G => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('g') => {
                        self.record_current_jump();
                        let line = self.count.take().unwrap_or(1).saturating_sub(1);
                        let max_line = self.active().line_count().saturating_sub(1);
                        let target_line = line.min(max_line);
                        let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                        self.move_all_cursors_keep_sticky(|rope, c| {
                            if is_oil {
                                Self::oil_move_to_line(
                                    rope,
                                    c.head,
                                    target_line,
                                    &mut c.sticky_col,
                                    false,
                                )
                            } else {
                                let cur_line = rope.char_to_line(c.head.min(rope.len_chars()));
                                let cur_col = c.head - rope.line_to_char(cur_line);
                                let col = *c.sticky_col.get_or_insert(cur_col);
                                let start = rope.line_to_char(target_line);
                                let end = motion::line_last_char(rope, target_line, false);
                                (start + col).min(end)
                            }
                        });
                    }
                    KeyCode::Char('e') => {
                        let count = self.take_count();
                        let spider = self.config.spider.enabled;
                        let opts = self.config.spider.to_options();
                        let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                        self.move_all_cursors(|rope, c| {
                            c.sticky_col = None;
                            let start = Self::oil_backward_word_start(rope, is_oil, c.head);
                            if spider {
                                motion::spider_move_ge(rope, start, count, opts)
                            } else {
                                motion::move_word_end_backward(rope, start, count, false)
                            }
                        });
                    }
                    KeyCode::Char('E') => {
                        let count = self.take_count();
                        let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                        self.move_all_cursors(|rope, c| {
                            c.sticky_col = None;
                            let start = Self::oil_backward_word_start(rope, is_oil, c.head);
                            motion::move_word_end_backward(rope, start, count, true)
                        });
                    }
                    KeyCode::Char('_') => {
                        let count = self.take_count();
                        self.move_all_cursors(|rope, c| {
                            c.sticky_col = None;
                            let cur_line = rope.char_to_line(c.head.min(rope.len_chars()));
                            let target =
                                (cur_line + count - 1).min(rope.len_lines().saturating_sub(1));
                            motion::line_last_non_blank(rope, target)
                        });
                    }
                    KeyCode::Char('-') => {
                        let count = self.take_count();
                        if !self.active_mut().earlier(count) {
                            self.status_message = "Already at oldest change".into();
                        } else {
                            self.resync_after_undo();
                        }
                    }
                    KeyCode::Char('+') => {
                        let count = self.take_count();
                        if !self.active_mut().later(count) {
                            self.status_message = "Already at newest change".into();
                        } else {
                            self.resync_after_undo();
                        }
                    }
                    KeyCode::Char('J') => {
                        let count = self.take_count();
                        self.record_join_dot_repeat(count, false);
                        self.join_lines(count, false);
                    }
                    // Neovim `gm` -> `%` (matching bracket)
                    KeyCode::Char('m') => {
                        self.move_cursors_to_matching_bracket(false);
                    }
                    // User Neovim window navigation: `gh`/`gj`/`gk`/`gl` -> `<C-w>h/j/k/l`
                    KeyCode::Char('h') => {
                        self.window_focus(FocusDir::Left);
                    }
                    KeyCode::Char('j') => {
                        self.window_focus(FocusDir::Down);
                    }
                    KeyCode::Char('k') => {
                        self.window_focus(FocusDir::Up);
                    }
                    KeyCode::Char('l') => {
                        self.window_focus(FocusDir::Right);
                    }
                    // Neovim `gd` -> Definition, `gR` -> References, `gf` -> open file under cursor
                    KeyCode::Char('d') => self.lsp_goto_definition().await,
                    KeyCode::Char('R') | KeyCode::Char('r') => self.lsp_references().await,
                    KeyCode::Char('f') => self.open_file_under_cursor().await,
                    // Multicursor / Vim sequential increment/decrement (`g<C-a>` / `g<C-x>`)
                    KeyCode::Char('a' | 'A') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        self.increment_numbers(1, true);
                    }
                    KeyCode::Char('x' | 'X') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        self.increment_numbers(-1, true);
                    }
                    KeyCode::Char('x') => self.open_target_externally(),
                    // Neovim multicursor `gA` -> match all occurrences of word under cursor
                    KeyCode::Char('A') => self.multicursor_add_all_occurrences(),
                    // Neovim multicursor `gV` -> restore previously cleared cursors
                    KeyCode::Char('V') => self.multicursor_restore(),
                    KeyCode::Char('q') => {
                        self.format_active_buffer(false).await;
                    }
                    KeyCode::Char('c') => {
                        let op_count = self.count.take();
                        self.pending = Pending::Operator {
                            op: Operator::Comment,
                            op_count,
                        };
                    }
                    KeyCode::Char('u') => {
                        let op_count = self.count.take();
                        self.pending = Pending::Operator {
                            op: Operator::Case(motion::CaseOp::Lower),
                            op_count,
                        };
                    }
                    KeyCode::Char('U') => {
                        let op_count = self.count.take();
                        self.pending = Pending::Operator {
                            op: Operator::Case(motion::CaseOp::Upper),
                            op_count,
                        };
                    }
                    KeyCode::Char('~') => {
                        let op_count = self.count.take();
                        self.pending = Pending::Operator {
                            op: Operator::Case(motion::CaseOp::Toggle),
                            op_count,
                        };
                    }
                    _ => {}
                }
                return;
            }
            Pending::Operator { op, op_count } => {
                self.handle_operator_motion(op, op_count, key);
                return;
            }
            Pending::OperatorG(op) => {
                self.pending = Pending::None;
                self.handle_operator_g_motion(op, key);
                return;
            }
            Pending::OperatorFindChar { op, forward, till } => {
                self.pending = Pending::None;
                if let KeyCode::Char(ch) = key.code {
                    let count = self.take_count();
                    self.last_find_char = Some((ch, forward, till));
                    self.apply_operator_find_char(op, ch, forward, till, count);
                }
                return;
            }
            Pending::OperatorTextObj(op, inner) => {
                self.pending = Pending::None;
                let _ = self.take_count();
                if let KeyCode::Char(obj) = key.code {
                    self.apply_operator_text_object(op, inner, obj);
                }
                return;
            }
            Pending::SurroundAddMotion { linewise } => {
                self.handle_surround_add_motion(key, linewise);
                return;
            }
            Pending::SurroundAddTextObj { inner, linewise } => {
                self.pending = Pending::None;
                if let KeyCode::Char(obj) = key.code {
                    let ranges = self.compute_text_object_ranges(inner, obj);
                    if !ranges.is_empty() {
                        self.pending = Pending::SurroundAddChar { ranges, linewise };
                    }
                }
                return;
            }
            Pending::SurroundAddChar { ranges, linewise } => {
                self.pending = Pending::None;
                if let KeyCode::Char(ch) = key.code {
                    self.apply_surround_add(ranges, ch, linewise);
                }
                return;
            }
            Pending::SurroundDelete => {
                self.pending = Pending::None;
                if let KeyCode::Char(target) = key.code {
                    self.apply_surround_delete(target);
                }
                return;
            }
            Pending::SurroundChangeTarget { linewise } => {
                self.pending = Pending::None;
                if let KeyCode::Char(target) = key.code {
                    let spans = self.find_surround_spans(target);
                    if !spans.is_empty() {
                        self.pending = Pending::SurroundChangeRepl { spans, linewise };
                    }
                }
                return;
            }
            Pending::SurroundChangeRepl { spans, linewise } => {
                self.pending = Pending::None;
                if let KeyCode::Char(repl) = key.code {
                    self.apply_surround_change(spans, repl, linewise);
                }
                return;
            }
            Pending::SurroundVisual { .. }
            | Pending::InsertCtrlG
            | Pending::SurroundInsert { .. } => {
                self.pending = Pending::None;
                return;
            }
            Pending::VisualTextObj(_) => {
                self.pending = Pending::None;
                return;
            }
            Pending::CtrlW => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('s') => {
                        self.window_split(SplitDirection::Horizontal, SplitPlacement::After, None);
                    }
                    KeyCode::Char('v') => {
                        self.window_split(SplitDirection::Vertical, SplitPlacement::After, None);
                    }
                    KeyCode::Char('h') | KeyCode::Left => {
                        self.window_focus(FocusDir::Left);
                    }
                    KeyCode::Char('j') | KeyCode::Down => {
                        self.window_focus(FocusDir::Down);
                    }
                    KeyCode::Char('k') | KeyCode::Up => {
                        self.window_focus(FocusDir::Up);
                    }
                    KeyCode::Char('l') | KeyCode::Right => {
                        self.window_focus(FocusDir::Right);
                    }
                    KeyCode::Char('w') => self.window_focus_next(),
                    KeyCode::Char('W') => self.window_focus_prev(),
                    KeyCode::Char('c') => {
                        self.window_close();
                    }
                    KeyCode::Char('q') => {
                        self.execute_ex_command("q").await;
                    }
                    KeyCode::Char('o') => self.window_only(),
                    KeyCode::Char('=') => self.window_equalize(),
                    KeyCode::Char('+') => self.window_resize(SplitDirection::Horizontal, 0.05),
                    KeyCode::Char('-') => self.window_resize(SplitDirection::Horizontal, -0.05),
                    KeyCode::Char('>') => self.window_resize(SplitDirection::Vertical, 0.05),
                    KeyCode::Char('<') => self.window_resize(SplitDirection::Vertical, -0.05),
                    KeyCode::Char('x') | KeyCode::Char('r') => self.window_swap(),
                    _ => {}
                }
                return;
            }
            Pending::Leader => {
                self.pending = Pending::None;
                match key.code {
                    // Oil: `<leader>o` opens parent directory of current file (or workspace root)
                    KeyCode::Char('o') => self.open_oil_parent_of_active(),
                    // Undotree: `<leader>u` (vertical split on the left)
                    KeyCode::Char('u') => self.toggle_undotree(),
                    // Zen mode: `<leader>z`
                    KeyCode::Char('z') => self.toggle_zen_mode(),
                    // Detailed diagnostic popup: `<leader>e`
                    KeyCode::Char('e') => self.show_diagnostic_float(),
                    // Search prefix: `<leader>s...` (fff + telescope)
                    KeyCode::Char('s') => self.pending = Pending::LeaderSearch,
                    // Git prefix: `<leader>g...` (fugitive + diffview + gitsigns)
                    KeyCode::Char('g') => self.pending = Pending::LeaderGit,
                    // Refactor / format / replace prefix: `<leader>r...`
                    KeyCode::Char('r') => self.pending = Pending::LeaderRefactor,
                    // File / buffer prefix: `<leader>f...`
                    KeyCode::Char('f') => self.pending = Pending::LeaderFile,
                    // Grapple prefix: `<leader>h...` (`<leader>ha` toggle tag)
                    KeyCode::Char('h') => self.pending = Pending::LeaderGrapple,
                    // Oil archive prefix: `<leader>7u` unpack, `<leader>7a` archive (oil.lua)
                    KeyCode::Char('7') if matches!(self.active().kind, BufferKind::Oil(_)) => {
                        self.pending = Pending::LeaderArchive;
                    }
                    // Grapple tags menu: `<leader><leader>`
                    KeyCode::Char(c) if c == self.config.leader => self.grapple_toggle_menu(),
                    // Multicursor delete primary cursor: `<leader>x`
                    KeyCode::Char('x') if self.active().cursors.is_multi() => {
                        self.active_mut().cursors.remove_primary();
                        self.status_message =
                            format!("{} cursors active", self.active().cursors.len());
                    }
                    // Multicursor align cursors: `<leader>a`
                    KeyCode::Char('a') if self.active().cursors.is_multi() => {
                        self.multicursor_align();
                    }
                    // Focus current buffer: `<leader><CR>` (`:only`)
                    KeyCode::Enter => self.window_only(),
                    _ => {}
                }
                return;
            }
            Pending::LeaderSearch => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('f') | KeyCode::Char('o') => {
                        self.open_finder(PickerKind::FindFiles)
                    }
                    KeyCode::Char('g') | KeyCode::Char('G') => {
                        self.open_finder(PickerKind::LiveGrep)
                    }
                    KeyCode::Char('b') => self.open_finder(PickerKind::Buffers),
                    KeyCode::Char('d') => self.open_finder(PickerKind::Diagnostics),
                    KeyCode::Char('e') => self.open_finder(PickerKind::Errors),
                    KeyCode::Char('s') => self.lsp_document_symbols().await,
                    KeyCode::Char('c') => self.open_finder(PickerKind::GitCommits),
                    KeyCode::Char('/') => self.open_finder(PickerKind::CurrentBuffer),
                    _ => {}
                }
                return;
            }
            Pending::LeaderGit => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('g') => self.toggle_git_status(),
                    KeyCode::Char('d') => {
                        if matches!(self.active().kind, BufferKind::GitDiff { .. }) {
                            if let Some(prev) = self.previous_buffer {
                                self.switch_buffer(prev);
                            }
                        } else {
                            self.execute_ex_command("git diff").await;
                        }
                    }
                    KeyCode::Char('p') => self.git_preview_current_hunk(),
                    KeyCode::Char('s') => self.git_stage_current_hunk(),
                    KeyCode::Char('r') => self.git_reset_current_hunk(),
                    KeyCode::Char('b') => self.git_blame_current_line(),
                    KeyCode::Char('B') => self.execute_ex_command("git blame").await,
                    _ => {}
                }
                return;
            }
            Pending::LeaderRefactor => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('f') => {
                        self.format_active_buffer(false).await;
                    }
                    KeyCode::Char('r') => {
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
                    KeyCode::Char('n') => {
                        self.lsp_rename_start().await;
                    }
                    KeyCode::Char('e') => {
                        self.lsp_code_actions(Some(&["refactor.extract"]), false)
                            .await;
                    }
                    KeyCode::Char('i') => {
                        self.lsp_code_actions(Some(&["refactor.inline"]), false)
                            .await;
                    }
                    _ => {}
                }
                return;
            }
            Pending::LeaderFile => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('x') => self.close_all_buffers(),
                    KeyCode::Char('y') => self.yank_relative_path(),
                    _ => {}
                }
                return;
            }
            Pending::LeaderArchive => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('u') => self.oil_unpack_at_cursor(),
                    KeyCode::Char('a') => self.oil_archive_at_cursor(None),
                    _ => {}
                }
                return;
            }
            Pending::LeaderGrapple => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('a') => self.grapple_toggle(),
                    KeyCode::Char('x') => self.grapple_reset(),
                    _ => {}
                }
                return;
            }
            Pending::BracketNext => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('c') => {
                        if !self.jump_git_hunk(true) {
                            self.jump_ts_text_object("class.outer", true, false, false);
                        }
                    }
                    KeyCode::Char('C') => {
                        self.jump_ts_text_object("class.outer", true, true, false);
                    }
                    KeyCode::Char('f') => {
                        self.jump_ts_text_object("function.outer", true, false, false);
                    }
                    KeyCode::Char('F') => {
                        self.jump_ts_text_object("function.outer", true, true, false);
                    }
                    KeyCode::Char('a') => {
                        self.jump_ts_text_object("parameter.outer", true, false, false);
                    }
                    KeyCode::Char('A') => {
                        self.jump_ts_text_object("parameter.outer", true, true, false);
                    }
                    KeyCode::Char('b') => {
                        self.jump_ts_text_object("block.outer", true, false, false);
                    }
                    KeyCode::Char('B') => {
                        self.jump_ts_text_object("block.outer", true, true, false);
                    }
                    KeyCode::Char('d') => self.jump_diagnostic(true, None),
                    KeyCode::Char('e') => {
                        self.jump_diagnostic(true, Some(DiagnosticSeverity::Error))
                    }
                    KeyCode::Char('w') => {
                        self.jump_diagnostic(true, Some(DiagnosticSeverity::Warning))
                    }
                    KeyCode::Char('h') => self.grapple_cycle(true).await,
                    KeyCode::Char('t') => self.jump_tag(true, false),
                    KeyCode::Char('s') => self.multicursor_add_occurrence(true),
                    KeyCode::Char('n') => self.multicursor_skip_occurrence(true),
                    KeyCode::Char(' ') => self.insert_blank_lines(true),
                    _ => {}
                }
                return;
            }
            Pending::BracketPrev => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('c') => {
                        if !self.jump_git_hunk(false) {
                            self.jump_ts_text_object("class.outer", false, false, false);
                        }
                    }
                    KeyCode::Char('C') => {
                        self.jump_ts_text_object("class.outer", false, true, false);
                    }
                    KeyCode::Char('f') => {
                        self.jump_ts_text_object("function.outer", false, false, false);
                    }
                    KeyCode::Char('F') => {
                        self.jump_ts_text_object("function.outer", false, true, false);
                    }
                    KeyCode::Char('a') => {
                        self.jump_ts_text_object("parameter.outer", false, false, false);
                    }
                    KeyCode::Char('A') => {
                        self.jump_ts_text_object("parameter.outer", false, true, false);
                    }
                    KeyCode::Char('b') => {
                        self.jump_ts_text_object("block.outer", false, false, false);
                    }
                    KeyCode::Char('B') => {
                        self.jump_ts_text_object("block.outer", false, true, false);
                    }
                    KeyCode::Char('d') => self.jump_diagnostic(false, None),
                    KeyCode::Char('e') => {
                        self.jump_diagnostic(false, Some(DiagnosticSeverity::Error))
                    }
                    KeyCode::Char('w') => {
                        self.jump_diagnostic(false, Some(DiagnosticSeverity::Warning))
                    }
                    KeyCode::Char('h') => self.grapple_cycle(false).await,
                    KeyCode::Char('t') => self.jump_tag(false, false),
                    KeyCode::Char('s') => self.multicursor_add_occurrence(false),
                    KeyCode::Char('n') => self.multicursor_skip_occurrence(false),
                    KeyCode::Char(' ') => self.insert_blank_lines(false),
                    _ => {}
                }
                return;
            }
        }

        // Numeric count prefix (Neovim: `0` is start-of-line unless count already started)
        if let KeyCode::Char(c @ '0'..='9') = key.code {
            if key.modifiers.is_empty() && (c != '0' || self.count.is_some()) {
                let digit = (c as usize) - ('0' as usize);
                self.count = Some(self.count.unwrap_or(0).saturating_mul(10) + digit);
                return;
            }
        }

        // Unmapped keys from Neovim config (`<F1>` -> NOP)
        if key.code == KeyCode::F(1) {
            return;
        }

        // Control-key shortcuts (follows ~/.configs/configs/nvim/lua/configs/keymaps.lua 1:1)
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            // `<C-S-w>` -> `:q`
            if key.modifiers.contains(KeyModifiers::SHIFT)
                && matches!(key.code, KeyCode::Char('w') | KeyCode::Char('W'))
            {
                self.execute_ex_command("q").await;
                return;
            }
            match key.code {
                // Explicitly unmapped in Neovim config (replaced by <A-u>, <A-d>)
                KeyCode::Char('u') | KeyCode::Char('d') => {}
                KeyCode::Char('o') => self.buffer_prev(),
                KeyCode::Char('i') => self.buffer_next(),
                KeyCode::Char('W') => self.execute_ex_command("q").await,
                KeyCode::Char('w') => self.pending = Pending::CtrlW,
                KeyCode::Char('r') => {
                    let count = self.take_count();
                    let mut did_redo = false;
                    for _ in 0..count {
                        if !self.active_mut().redo() {
                            if !did_redo {
                                self.status_message = "Already at newest change".into();
                            }
                            break;
                        }
                        did_redo = true;
                    }
                    if did_redo {
                        self.resync_after_undo();
                    }
                }
                KeyCode::Char('a') => self.increment_numbers(1, false),
                KeyCode::Char('x') => self.increment_numbers(-1, false),
                KeyCode::Char('n') => self.multicursor_add_next_occurrence(),
                KeyCode::Down => self.multicursor_add_vertical(1),
                KeyCode::Up => self.multicursor_add_vertical(-1),
                KeyCode::Char('v') => {
                    self.mode = Mode::VisualBlock;
                    for c in self.active_mut().cursors.cursors_mut() {
                        c.anchor = c.head;
                    }
                }
                KeyCode::Char('^') => {
                    if let Some(prev) = self.previous_buffer {
                        self.switch_buffer(prev);
                    }
                }
                _ => {}
            }
            return;
        }

        // Alt-key shortcuts (system-wide remapped keys from Neovim keymaps.lua)
        if key.modifiers.contains(KeyModifiers::ALT) {
            match key.code {
                KeyCode::Char('u') => self.half_page_scroll(false, false),
                KeyCode::Char('d') => self.half_page_scroll(true, false),
                KeyCode::Char('o') => self.jump_back(),
                KeyCode::Char('i') => self.jump_forward(),
                KeyCode::Char('r') => {
                    let count = self.take_count();
                    let mut did_redo = false;
                    for _ in 0..count {
                        if !self.active_mut().redo() {
                            if !did_redo {
                                self.status_message = "Already at newest change".into();
                            }
                            break;
                        }
                        did_redo = true;
                    }
                    if did_redo {
                        self.resync_after_undo();
                    }
                }
                KeyCode::Char('s') => {
                    if self.active().dirty {
                        self.save_active_buffer(None).await;
                    } else {
                        self.status_message = "No changes to save".into();
                    }
                }
                KeyCode::Char('c') => {
                    if self.active().cursors.is_multi() {
                        self.active_mut().cursors.collapse_to_primary();
                        self.status_message.clear();
                    } else {
                        self.multicursor_add_occurrence(true);
                    }
                }
                KeyCode::Char('j') => self.multicursor_add_vertical(1),
                KeyCode::Char('k') => self.multicursor_add_vertical(-1),
                _ => {}
            }
            return;
        }

        // Multicursor keymap layer (mirrors multicursor.nvim layer_map when multiple cursors exist)
        if self.active().cursors.is_multi() {
            match key.code {
                KeyCode::Up => {
                    self.multicursor_add_vertical(-1);
                    return;
                }
                KeyCode::Down => {
                    self.multicursor_add_vertical(1);
                    return;
                }
                KeyCode::Left => {
                    self.active_mut().cursors.select_prev_primary();
                    return;
                }
                KeyCode::Right => {
                    self.active_mut().cursors.select_next_primary();
                    return;
                }
                _ => {}
            }
        }

        // Leader key
        if key.code == KeyCode::Char(self.config.leader) && key.modifiers.is_empty() {
            self.pending = Pending::Leader;
            return;
        }

        // Prefix keys that must preserve any typed numeric count (e.g. `2yy`, `2dw`, `4gg`, `2f_`, `2>>`)
        if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT {
            match key.code {
                KeyCode::Char('>') => {
                    let op_count = self.count.take();
                    self.pending = Pending::Operator {
                        op: Operator::Indent,
                        op_count,
                    };
                    return;
                }
                KeyCode::Char('<') => {
                    let op_count = self.count.take();
                    self.pending = Pending::Operator {
                        op: Operator::Outdent,
                        op_count,
                    };
                    return;
                }
                KeyCode::Char('=') => {
                    let op_count = self.count.take();
                    self.pending = Pending::Operator {
                        op: Operator::AutoIndent,
                        op_count,
                    };
                    return;
                }
                _ => {}
            }
        }
        if key.modifiers.is_empty() {
            match key.code {
                KeyCode::Char('d') => {
                    let op_count = self.count.take();
                    self.pending = Pending::Operator {
                        op: Operator::Delete,
                        op_count,
                    };
                    return;
                }
                KeyCode::Char('c') => {
                    let op_count = self.count.take();
                    self.pending = Pending::Operator {
                        op: Operator::Change,
                        op_count,
                    };
                    return;
                }
                KeyCode::Char('y') => {
                    let op_count = self.count.take();
                    self.pending = Pending::Operator {
                        op: Operator::Yank,
                        op_count,
                    };
                    return;
                }
                KeyCode::Char('g') => {
                    self.pending = Pending::G;
                    return;
                }
                KeyCode::Char('f') => {
                    self.pending = Pending::FindChar {
                        forward: true,
                        till: false,
                    };
                    return;
                }
                KeyCode::Char('F') => {
                    self.pending = Pending::FindChar {
                        forward: false,
                        till: false,
                    };
                    return;
                }
                KeyCode::Char('t') => {
                    self.pending = Pending::FindChar {
                        forward: true,
                        till: true,
                    };
                    return;
                }
                KeyCode::Char('T') => {
                    self.pending = Pending::FindChar {
                        forward: false,
                        till: true,
                    };
                    return;
                }
                KeyCode::Char('r') => {
                    self.pending = Pending::ReplaceChar;
                    return;
                }
                KeyCode::Char('"') => {
                    self.pending = Pending::Register;
                    return;
                }
                KeyCode::Char(']') => {
                    self.pending = Pending::BracketNext;
                    return;
                }
                KeyCode::Char('[') => {
                    self.pending = Pending::BracketPrev;
                    return;
                }
                KeyCode::Char('z') => {
                    self.pending = Pending::Z;
                    return;
                }
                KeyCode::Char('q') => {
                    self.pending = Pending::Q;
                    return;
                }
                _ => {}
            }
        }

        let has_explicit_count = self.count.is_some();
        let count = self.take_count();
        match key.code {
            // Collapse multicursors on <Esc> (saving them for `gV` restore)
            KeyCode::Esc => {
                if self.active().cursors.is_multi() {
                    self.saved_multicursors =
                        Some((self.active_buffer, self.active().cursors.clone()));
                }
                self.active_mut().cursors.collapse_to_primary();
                self.status_message.clear();
            }

            // Multicursor keymap layer (multicursors.lua): arrows cycle/add cursors when multiple cursors active
            KeyCode::Left if self.active().cursors.is_multi() => {
                self.multicursor_cycle_primary(-1);
            }
            KeyCode::Right if self.active().cursors.is_multi() => {
                self.multicursor_cycle_primary(1);
            }
            KeyCode::Up if self.active().cursors.is_multi() => {
                self.multicursor_add_vertical(-1);
            }
            KeyCode::Down if self.active().cursors.is_multi() => {
                self.multicursor_add_vertical(1);
            }

            // Basic Neovim motions (applied simultaneously to ALL cursors!)
            KeyCode::Char('h') | KeyCode::Left => {
                self.move_all_cursors(|rope, c| {
                    c.sticky_col = None;
                    motion::move_left(rope, c.head, count)
                });
            }
            KeyCode::Char('l') | KeyCode::Right => {
                self.move_all_cursors(|rope, c| {
                    c.sticky_col = None;
                    motion::move_right(rope, c.head, count, false)
                });
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.move_vertical(true, count, false, false, true);
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.move_vertical(false, count, false, false, true);
            }
            KeyCode::Char('0') => {
                self.move_all_cursors(|rope, c| {
                    c.sticky_col = None;
                    let line = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_start_char(rope, line)
                });
            }
            // PageUp / PageDown -> half-page scroll + center (Neovim keymaps.lua)
            KeyCode::PageUp => self.half_page_scroll(false, false),
            KeyCode::PageDown => self.half_page_scroll(true, false),

            // Neovim `H` -> `_` (first non-blank), `L` -> `$` (end of line)
            KeyCode::Char('H') | KeyCode::Char('^') => {
                self.move_all_cursors(|rope, c| {
                    c.sticky_col = None;
                    let line = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_first_non_blank(rope, line)
                });
            }
            KeyCode::Char('L') | KeyCode::Char('$') => {
                self.move_all_cursors(|rope, c| {
                    c.sticky_col = None;
                    let line = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_last_char(rope, line, false)
                });
            }
            // Neovim `_` -> `-` (move up `count` lines to first non-blank)
            KeyCode::Char('_') => {
                self.move_all_cursors(|rope, c| {
                    c.sticky_col = None;
                    let line = rope.char_to_line(c.head.min(rope.len_chars()));
                    let target = line.saturating_sub(count);
                    motion::line_first_non_blank(rope, target)
                });
            }
            KeyCode::Char('w') => {
                let spider = self.config.spider.enabled;
                let opts = self.config.spider.to_options();
                self.move_all_cursors(|rope, c| {
                    if spider {
                        motion::spider_move_w(rope, c.head, count, opts)
                    } else {
                        motion::move_word_forward(rope, c.head, count, false)
                    }
                });
            }
            KeyCode::Char('W') => {
                self.move_all_cursors(|rope, c| {
                    motion::move_word_forward(rope, c.head, count, true)
                });
            }
            KeyCode::Char('b') => {
                let spider = self.config.spider.enabled;
                let opts = self.config.spider.to_options();
                let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                self.move_all_cursors(|rope, c| {
                    let start = Self::oil_backward_word_start(rope, is_oil, c.head);
                    if spider {
                        motion::spider_move_b(rope, start, count, opts)
                    } else {
                        motion::move_word_backward(rope, start, count, false)
                    }
                });
            }
            KeyCode::Char('B') => {
                let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                self.move_all_cursors(|rope, c| {
                    let start = Self::oil_backward_word_start(rope, is_oil, c.head);
                    motion::move_word_backward(rope, start, count, true)
                });
            }
            KeyCode::Char('e') => {
                let spider = self.config.spider.enabled;
                let opts = self.config.spider.to_options();
                let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                self.move_all_cursors(|rope, c| {
                    let pos = if spider {
                        motion::spider_move_e(rope, c.head, count, opts)
                    } else {
                        motion::move_word_end(rope, c.head, count, false)
                    };
                    Self::oil_adjust_word_end_forward(
                        rope,
                        is_oil,
                        pos,
                        false,
                        spider.then_some(opts),
                    )
                });
            }
            KeyCode::Char('E') => {
                let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                self.move_all_cursors(|rope, c| {
                    let pos = motion::move_word_end(rope, c.head, count, true);
                    Self::oil_adjust_word_end_forward(rope, is_oil, pos, true, None)
                });
            }
            KeyCode::Char('s') if self.config.hop.enabled => {
                self.pending = Pending::HopPrefix;
            }
            KeyCode::Tab => self.buffer_next(),
            KeyCode::Char('G') => {
                self.record_current_jump();
                let last_line = self.active().line_count().saturating_sub(1);
                let target_line = if has_explicit_count {
                    count.saturating_sub(1).min(last_line)
                } else {
                    last_line
                };
                let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                self.move_all_cursors_keep_sticky(|rope, c| {
                    if is_oil {
                        Self::oil_move_to_line(rope, c.head, target_line, &mut c.sticky_col, false)
                    } else {
                        let cur_line = rope.char_to_line(c.head.min(rope.len_chars()));
                        let cur_col = c.head - rope.line_to_char(cur_line);
                        let col = *c.sticky_col.get_or_insert(cur_col);
                        let start = rope.line_to_char(target_line);
                        let end = motion::line_last_char(rope, target_line, false);
                        (start + col).min(end)
                    }
                });
            }
            KeyCode::Char('%') => {
                self.move_cursors_to_matching_bracket(false);
            }
            KeyCode::Char('{') => {
                self.record_current_jump();
                self.move_all_cursors(|rope, c| motion::move_paragraph(rope, c.head, false, count));
            }
            KeyCode::Char('}') => {
                self.record_current_jump();
                self.move_all_cursors(|rope, c| motion::move_paragraph(rope, c.head, true, count));
            }
            KeyCode::Char('f') => {
                self.pending = Pending::FindChar {
                    forward: true,
                    till: false,
                };
            }
            KeyCode::Char('F') => {
                self.pending = Pending::FindChar {
                    forward: false,
                    till: false,
                };
            }
            KeyCode::Char('t') => {
                self.pending = Pending::FindChar {
                    forward: true,
                    till: true,
                };
            }
            KeyCode::Char('T') => {
                self.pending = Pending::FindChar {
                    forward: false,
                    till: true,
                };
            }
            KeyCode::Char(';') => {
                if let Some((ch, fwd, till)) = self.last_find_char {
                    let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                    self.move_all_cursors(|rope, c| {
                        Self::oil_find_char_on_line(
                            rope, is_oil, c.head, ch, fwd, till, count, true,
                        )
                        .unwrap_or(c.head)
                    });
                }
            }
            KeyCode::Char(',') => {
                if let Some((ch, fwd, till)) = self.last_find_char {
                    let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                    self.move_all_cursors(|rope, c| {
                        Self::oil_find_char_on_line(
                            rope, is_oil, c.head, ch, !fwd, till, count, true,
                        )
                        .unwrap_or(c.head)
                    });
                }
            }

            // Insert mode entry (works simultaneously for all cursors!)
            KeyCode::Char('i') => {
                if !self.guard_modifiable() {
                    return;
                }
                self.start_edit_recording(key);
                self.active_mut().begin_undo_group();
                self.mode = Mode::Insert;
            }
            KeyCode::Char('a') => {
                if !self.guard_modifiable() {
                    return;
                }
                self.start_edit_recording(key);
                self.move_all_cursors(|rope, c| motion::move_right(rope, c.head, 1, true));
                self.active_mut().begin_undo_group();
                self.mode = Mode::Insert;
            }
            KeyCode::Char('I') => {
                if !self.guard_modifiable() {
                    return;
                }
                self.start_edit_recording(key);
                self.move_all_cursors(|rope, c| {
                    let l = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_first_non_blank(rope, l)
                });
                self.active_mut().begin_undo_group();
                self.mode = Mode::Insert;
            }
            KeyCode::Char('A') => {
                if !self.guard_modifiable() {
                    return;
                }
                self.start_edit_recording(key);
                self.move_all_cursors(|rope, c| {
                    let l = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_last_char(rope, l, true)
                });
                self.active_mut().begin_undo_group();
                self.mode = Mode::Insert;
            }
            KeyCode::Char('o') => {
                if !self.guard_modifiable() {
                    return;
                }
                self.start_edit_recording(key);
                let orig_cursors = self.active().cursors.clone();
                self.active_mut().begin_undo_group();
                // Move cursors to end of line first, then reuse Insert-mode smart `<CR>` rules
                self.move_all_cursors(|rope, c| {
                    let l = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_last_char(rope, l, true)
                });
                self.insert_newline_at_cursors("open line below");
                self.active_mut()
                    .set_current_undo_cursors_before(orig_cursors);
                self.mode = Mode::Insert;
            }
            KeyCode::Char('O') => {
                if !self.guard_modifiable() {
                    return;
                }
                self.start_edit_recording(key);
                self.active_mut().begin_undo_group();
                let changes: Vec<Change> = self
                    .active()
                    .cursors
                    .cursors()
                    .iter()
                    .map(|c| {
                        let l = self
                            .active()
                            .rope
                            .char_to_line(c.head.min(self.active().rope.len_chars()));
                        let sol = motion::line_start_char(&self.active().rope, l);
                        Change::insert(sol, "\n")
                    })
                    .collect();
                self.move_all_cursors(|rope, c| {
                    let l = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_start_char(rope, l)
                });
                self.apply_tx(
                    Transaction::from_changes(changes),
                    "open line above",
                    Assoc::Before,
                );
                self.mode = Mode::Insert;
            }

            // Edits & Operators
            KeyCode::Char('x') => {
                let mut deleted_all = String::new();
                let changes: Vec<Change> = self
                    .active()
                    .cursors
                    .cursors()
                    .iter()
                    .filter_map(|c| {
                        let rope = &self.active().rope;
                        let len = rope.len_chars();
                        if c.head < len && rope.char(c.head) != '\n' {
                            let line = rope.char_to_line(c.head);
                            let eol = motion::line_last_char(rope, line, true);
                            let end = (c.head + count).min(eol);
                            if end > c.head {
                                deleted_all.push_str(&rope.slice(c.head..end).to_string());
                                Some(Change::delete(c.head, end))
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    })
                    .collect();
                if !changes.is_empty() {
                    let reg = self.active_register.take();
                    self.registers
                        .set_delete(reg, RegisterContent::charwise(deleted_all));
                    self.apply_tx(
                        Transaction::from_changes(changes),
                        "delete char",
                        Assoc::Before,
                    );
                    self.clamp_normal_cursors();
                }
            }
            KeyCode::Char('X') => {
                let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                let mut deleted_all = String::new();
                let changes: Vec<Change> = self
                    .active()
                    .cursors
                    .cursors()
                    .iter()
                    .filter_map(|c| {
                        let rope = &self.active().rope;
                        let line = rope.char_to_line(c.head.min(rope.len_chars()));
                        let sol = rope.line_to_char(line)
                            + if is_oil {
                                Self::oil_line_prefix_len(rope, line)
                            } else {
                                0
                            };
                        if c.head > sol {
                            let start = c.head.saturating_sub(count).max(sol);
                            deleted_all.push_str(&rope.slice(start..c.head).to_string());
                            Some(Change::delete(start, c.head))
                        } else {
                            None
                        }
                    })
                    .collect();
                if !changes.is_empty() {
                    let reg = self.active_register.take();
                    self.registers
                        .set_delete(reg, RegisterContent::charwise(deleted_all));
                    self.apply_tx(
                        Transaction::from_changes(changes),
                        "delete char before",
                        Assoc::Before,
                    );
                    self.clamp_normal_cursors();
                }
            }
            KeyCode::Char('~') => {
                if !self.guard_modifiable() {
                    return;
                }
                let mut changes: Vec<Change> = Vec::new();
                let mut advance_targets: Vec<usize> = Vec::new();
                {
                    let rope = &self.active().rope;
                    let len = rope.len_chars();
                    for c in self.active().cursors.cursors() {
                        if c.head < len && rope.char(c.head) != '\n' {
                            let line = rope.char_to_line(c.head);
                            let eol = motion::line_last_char(rope, line, true);
                            let end = (c.head + count).min(eol);
                            let orig = rope.slice(c.head..end).to_string();
                            let toggled = motion::transform_case(&orig, motion::CaseOp::Toggle);
                            if orig != toggled {
                                changes.push(Change::new(c.head, end, toggled));
                            }
                            advance_targets.push(end);
                        } else {
                            advance_targets.push(c.head);
                        }
                    }
                }
                if !changes.is_empty() {
                    self.apply_tx(
                        Transaction::from_changes(changes),
                        "toggle case",
                        Assoc::After,
                    );
                } else {
                    for (cursor, target) in self
                        .active_mut()
                        .cursors
                        .cursors_mut()
                        .iter_mut()
                        .zip(advance_targets)
                    {
                        cursor.anchor = target;
                        cursor.head = target;
                        cursor.sticky_col = None;
                    }
                }
                self.clamp_normal_cursors();
            }
            KeyCode::Char('r') => self.pending = Pending::ReplaceChar,
            KeyCode::Char('R') => {
                if self.guard_modifiable() {
                    self.mode = Mode::Replace;
                }
            }
            KeyCode::Char('d') => {
                self.pending = Pending::Operator {
                    op: Operator::Delete,
                    op_count: if has_explicit_count {
                        Some(count)
                    } else {
                        None
                    },
                }
            }
            KeyCode::Char('c') => {
                self.pending = Pending::Operator {
                    op: Operator::Change,
                    op_count: if has_explicit_count {
                        Some(count)
                    } else {
                        None
                    },
                }
            }
            KeyCode::Char('y') => {
                self.pending = Pending::Operator {
                    op: Operator::Yank,
                    op_count: if has_explicit_count {
                        Some(count)
                    } else {
                        None
                    },
                }
            }
            KeyCode::Char('D') => {
                self.apply_operator_to_eol(Operator::Delete, count);
            }
            KeyCode::Char('C') => {
                self.apply_operator_to_eol(Operator::Change, count);
            }
            KeyCode::Char('Y') => {
                // Neovim default (`:help Y`): `Y` is mapped to `y$`
                self.apply_operator_to_eol(Operator::Yank, count);
            }
            KeyCode::Char('S') => {
                self.apply_linewise_operator(Operator::Change, count);
            }
            KeyCode::Char('p') => self.paste(true, count),
            KeyCode::Char('P') => self.paste(false, count),
            KeyCode::Char('J') => {
                self.record_join_dot_repeat(count, true);
                self.join_lines(count, true);
            }
            KeyCode::Char('u') => {
                for _ in 0..count {
                    if !self.active_mut().undo() {
                        self.status_message = "Already at oldest change".into();
                        break;
                    }
                }
                self.resync_after_undo();
            }
            KeyCode::Char('.') => {
                for _ in 0..count {
                    self.replay_dot_repeat().await;
                }
            }

            // Visual modes
            KeyCode::Char('v') => {
                self.mode = Mode::Visual;
                for c in self.active_mut().cursors.cursors_mut() {
                    c.anchor = c.head;
                }
            }
            KeyCode::Char('V') => {
                self.mode = Mode::VisualLine;
                for c in self.active_mut().cursors.cursors_mut() {
                    c.anchor = c.head;
                }
            }

            // Prefix keys
            KeyCode::Char('g') => self.pending = Pending::G,
            KeyCode::Char('"') => self.pending = Pending::Register,
            KeyCode::Char(']') => self.pending = Pending::BracketNext,
            KeyCode::Char('[') => self.pending = Pending::BracketPrev,

            // Command & Search
            KeyCode::Char(':') => {
                self.cmd_clear_input();
                self.mode = Mode::Command(CmdKind::Ex);
            }
            KeyCode::Char('/') => {
                self.cmd_clear_input();
                self.begin_incsearch();
                self.mode = Mode::Command(CmdKind::SearchForward);
            }
            KeyCode::Char('?') => {
                self.cmd_clear_input();
                self.begin_incsearch();
                self.mode = Mode::Command(CmdKind::SearchBackward);
            }
            KeyCode::Char('n') => {
                for _ in 0..count {
                    self.search_next(self.last_search_forward);
                }
            }
            KeyCode::Char('N') => {
                for _ in 0..count {
                    self.search_next(!self.last_search_forward);
                }
            }
            KeyCode::Char('*') => {
                for _ in 0..count {
                    self.search_word_under_cursor(true);
                }
            }
            KeyCode::Char('#') => {
                for _ in 0..count {
                    self.search_word_under_cursor(false);
                }
            }

            // `-`: open parent directory in oil (also `<leader>o` in Neovim config)
            KeyCode::Char('-') => self.open_oil_parent_of_active(),

            // LSP Hover `K`
            KeyCode::Char('K') => self.lsp_hover().await,

            _ => {}
        }
    }

    pub(super) fn insert_blank_lines(&mut self, below: bool) {
        if self.active().readonly {
            self.status_message = "Buffer is readonly".into();
            return;
        }
        let count = self.count.take().unwrap_or(1).max(1);
        let newlines = "\n".repeat(count);
        let rope = &self.active().rope;
        let len = rope.len_chars();
        let mut lines: Vec<usize> = self
            .active()
            .cursors
            .cursors()
            .iter()
            .map(|c| rope.char_to_line(c.head.min(len)))
            .collect();
        lines.sort_unstable();
        lines.dedup();

        let changes: Vec<Change> = lines
            .into_iter()
            .map(|line| {
                let pos = if below {
                    motion::line_last_char(rope, line, true)
                } else {
                    motion::line_start_char(rope, line)
                };
                Change::insert(pos, newlines.clone())
            })
            .collect();

        let assoc = if below { Assoc::Before } else { Assoc::After };
        let label = if below {
            "blank line below"
        } else {
            "blank line above"
        };
        self.apply_tx(Transaction::from_changes(changes), label, assoc);
    }

    /// Clamps normal-mode cursors so they never rest on a `\n` or past the last char of a non-empty line.
    pub(super) fn clamp_normal_cursors(&mut self) {
        if self.mode != Mode::Normal {
            return;
        }
        let buf = self.active_mut();
        let len = buf.rope.len_chars();
        let max_line = motion::effective_line_count(&buf.rope).saturating_sub(1);
        let mut changed = false;
        for c in buf.cursors.cursors_mut() {
            let target = if len == 0 {
                0
            } else {
                let pos = c.head.min(len);
                let l = buf.rope.char_to_line(pos).min(max_line);
                let last = motion::line_last_char(&buf.rope, l, false);
                pos.min(last)
            };
            if c.head != target || c.anchor != target {
                c.head = target;
                c.anchor = target;
                c.sticky_col = None;
                changed = true;
            }
        }
        if changed {
            let p = *buf.cursors.primary();
            buf.cursors.normalize(p);
        }
    }
}
