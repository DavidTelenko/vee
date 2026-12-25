use super::*;

impl Editor {
    pub(super) async fn handle_visual_key(&mut self, key: KeyEvent) {
        if key.code == KeyCode::F(1) {
            return;
        }

        // Pending multi-key visual sequences (`]s`, `[s`, `]n`, `[n`, `gA`, `<leader>s`, `<leader>rr`, `i`/`a` textobjs)
        match self.pending.clone() {
            Pending::None => {}
            Pending::VisualTextObj(inner) => {
                self.pending = Pending::None;
                if let KeyCode::Char(obj) = key.code {
                    self.select_visual_text_object(inner, obj);
                } else {
                    self.visual_tag_selected = false;
                }
                return;
            }
            Pending::BracketNext => {
                self.pending = Pending::None;
                self.visual_tag_selected = false;
                match key.code {
                    KeyCode::Char('s') => self.multicursor_add_occurrence(true),
                    KeyCode::Char('n') => self.multicursor_skip_occurrence(true),
                    KeyCode::Char('c') => {
                        if !self.jump_git_hunk(true) {
                            self.jump_ts_text_object("class.outer", true, false, true);
                        }
                    }
                    KeyCode::Char('C') => {
                        self.jump_ts_text_object("class.outer", true, true, true);
                    }
                    KeyCode::Char('f') => {
                        self.jump_ts_text_object("function.outer", true, false, true);
                    }
                    KeyCode::Char('F') => {
                        self.jump_ts_text_object("function.outer", true, true, true);
                    }
                    KeyCode::Char('a') => {
                        self.jump_ts_text_object("parameter.outer", true, false, true);
                    }
                    KeyCode::Char('A') => {
                        self.jump_ts_text_object("parameter.outer", true, true, true);
                    }
                    KeyCode::Char('b') => {
                        self.jump_ts_text_object("block.outer", true, false, true);
                    }
                    KeyCode::Char('B') => {
                        self.jump_ts_text_object("block.outer", true, true, true);
                    }
                    KeyCode::Char('t') => self.jump_tag(true, true),
                    KeyCode::Char('d') => self.jump_diagnostic(true, None),
                    KeyCode::Char('e') => {
                        self.jump_diagnostic(true, Some(DiagnosticSeverity::Error))
                    }
                    KeyCode::Char('w') => {
                        self.jump_diagnostic(true, Some(DiagnosticSeverity::Warning))
                    }
                    _ => {}
                }
                return;
            }
            Pending::BracketPrev => {
                self.pending = Pending::None;
                self.visual_tag_selected = false;
                match key.code {
                    KeyCode::Char('s') => self.multicursor_add_occurrence(false),
                    KeyCode::Char('n') => self.multicursor_skip_occurrence(false),
                    KeyCode::Char('c') => {
                        if !self.jump_git_hunk(false) {
                            self.jump_ts_text_object("class.outer", false, false, true);
                        }
                    }
                    KeyCode::Char('C') => {
                        self.jump_ts_text_object("class.outer", false, true, true);
                    }
                    KeyCode::Char('f') => {
                        self.jump_ts_text_object("function.outer", false, false, true);
                    }
                    KeyCode::Char('F') => {
                        self.jump_ts_text_object("function.outer", false, true, true);
                    }
                    KeyCode::Char('a') => {
                        self.jump_ts_text_object("parameter.outer", false, false, true);
                    }
                    KeyCode::Char('A') => {
                        self.jump_ts_text_object("parameter.outer", false, true, true);
                    }
                    KeyCode::Char('b') => {
                        self.jump_ts_text_object("block.outer", false, false, true);
                    }
                    KeyCode::Char('B') => {
                        self.jump_ts_text_object("block.outer", false, true, true);
                    }
                    KeyCode::Char('t') => self.jump_tag(false, true),
                    KeyCode::Char('d') => self.jump_diagnostic(false, None),
                    KeyCode::Char('e') => {
                        self.jump_diagnostic(false, Some(DiagnosticSeverity::Error))
                    }
                    KeyCode::Char('w') => {
                        self.jump_diagnostic(false, Some(DiagnosticSeverity::Warning))
                    }
                    _ => {}
                }
                return;
            }
            Pending::Z => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('z') => self.scroll_cursor_viewport(0),
                    KeyCode::Char('t') => self.scroll_cursor_viewport(-1),
                    KeyCode::Char('b') => self.scroll_cursor_viewport(1),
                    KeyCode::Char('=') => self.spell_suggestions(true).await,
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
                    self.record_visual_marks();
                    self.mode = Mode::Normal;
                    self.active_mut().cursors.collapse_selections();
                    self.open_command_window(Some("'<,'>"));
                }
                return;
            }
            Pending::FindChar { forward, till } => {
                self.pending = Pending::None;
                if let KeyCode::Char(ch) = key.code {
                    let count = self.take_count();
                    self.last_find_char = Some((ch, forward, till));
                    self.move_visual_heads(|rope, c| {
                        motion::find_char_on_line(rope, c.head, ch, forward, till, count)
                            .unwrap_or(c.head)
                    });
                }
                return;
            }
            Pending::HopPrefix => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('d') => self.start_hop_word(true),
                    KeyCode::Char('f') => {
                        self.pending = Pending::HopChar1 { for_visual: true };
                        self.status_message = "Hop char: ".into();
                    }
                    KeyCode::Char('l') => self.start_hop_lines(true),
                    KeyCode::Char('/') => {
                        self.cmd_clear_input();
                        self.mode = Mode::Command(CmdKind::HopPattern { for_visual: true });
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
            Pending::SurroundVisual { linewise } => {
                self.pending = Pending::None;
                if let KeyCode::Char(ch) = key.code {
                    self.apply_surround_visual(ch, linewise);
                }
                return;
            }
            Pending::G => {
                self.pending = Pending::None;
                let count = self.take_count();
                match key.code {
                    KeyCode::Char('S') if self.config.surround.enabled => {
                        self.pending = Pending::SurroundVisual { linewise: true };
                    }
                    KeyCode::Char('a' | 'A') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        self.count = Some(count);
                        self.increment_numbers(1, true);
                    }
                    KeyCode::Char('x' | 'X') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        self.count = Some(count);
                        self.increment_numbers(-1, true);
                    }
                    KeyCode::Char('x') => self.open_target_externally(),
                    KeyCode::Char('A') => self.multicursor_add_all_occurrences(),
                    KeyCode::Char('a') => self.multicursor_add_for_visual_selection(),
                    KeyCode::Char('V') => self.multicursor_restore(),
                    KeyCode::Char('J') => self.visual_join_lines(false),
                    KeyCode::Char('c') => self.apply_visual_comment(),
                    KeyCode::Char('f') => self.open_file_under_cursor().await,
                    KeyCode::Char('m') => {
                        self.move_cursors_to_matching_bracket(true);
                    }
                    KeyCode::Char('g') => {
                        let target_line = count.saturating_sub(1);
                        self.move_visual_heads(|rope, _| {
                            motion::line_first_non_blank(rope, target_line)
                        });
                    }
                    KeyCode::Char('e') => {
                        let spider = self.config.spider.enabled;
                        let opts = self.config.spider.to_options();
                        self.move_visual_heads(|rope, c| {
                            if spider {
                                motion::spider_move_ge(rope, c.head, count, opts)
                            } else {
                                motion::move_word_end_backward(rope, c.head, count, false)
                            }
                        });
                    }
                    KeyCode::Char('E') => {
                        self.move_visual_heads(|rope, c| {
                            motion::move_word_end_backward(rope, c.head, count, true)
                        });
                    }
                    KeyCode::Char('_') => {
                        self.move_visual_heads(|rope, c| {
                            let l = rope.char_to_line(c.head.min(rope.len_chars()));
                            let target = (l + count - 1).min(rope.len_lines().saturating_sub(1));
                            motion::line_last_non_blank(rope, target)
                        });
                    }
                    _ => {}
                }
                return;
            }
            Pending::Leader => {
                self.pending = Pending::None;
                match key.code {
                    // Visual `<leader>s`: live grep with current visual selection (fff.lua)
                    KeyCode::Char('s') => {
                        let sel = self.visual_primary_selection_text();
                        self.mode = Mode::Normal;
                        self.active_mut().cursors.collapse_selections();
                        self.open_finder_with_query(PickerKind::LiveGrep, &sel);
                    }
                    KeyCode::Char('r') => self.pending = Pending::LeaderRefactor,
                    KeyCode::Char('g') => self.pending = Pending::LeaderGit,
                    KeyCode::Char('x') if self.active().cursors.is_multi() => {
                        self.active_mut().cursors.remove_primary();
                    }
                    _ => {}
                }
                return;
            }
            Pending::LeaderRefactor => {
                self.pending = Pending::None;
                if key.code == KeyCode::Char('r') {
                    let sel = self.visual_primary_selection_text();
                    self.mode = Mode::Normal;
                    self.active_mut().cursors.collapse_selections();
                    self.cmd_set_input(format!("%s/{sel}/"));
                    self.mode = Mode::Command(CmdKind::Ex);
                    self.update_substitute_preview();
                }
                return;
            }
            Pending::LeaderGit => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('s') => self.git_stage_current_hunk(),
                    KeyCode::Char('r') => self.git_reset_current_hunk(),
                    _ => {}
                }
                return;
            }
            _ => {
                self.pending = Pending::None;
            }
        }

        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('n') => {
                    self.multicursor_add_next_occurrence();
                    return;
                }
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
        }

        if key.modifiers.contains(KeyModifiers::ALT) {
            match key.code {
                KeyCode::Char('u') => self.half_page_scroll(false, true),
                KeyCode::Char('d') => self.half_page_scroll(true, true),
                KeyCode::Char('o') => self.jump_back(),
                KeyCode::Char('i') => self.jump_forward(),
                KeyCode::Char('c') => {
                    if self.active().cursors.is_multi() {
                        self.active_mut().cursors.collapse_to_primary();
                    } else {
                        self.multicursor_add_occurrence(true);
                    }
                }
                _ => {}
            }
            return;
        }

        // Leader key in visual mode
        if key.code == KeyCode::Char(self.config.leader) && key.modifiers.is_empty() {
            self.pending = Pending::Leader;
            return;
        }

        // Multicursor layer in visual mode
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

        // Numeric count prefix in Visual mode (e.g. `v3w`, `V2j`)
        if key.modifiers.is_empty()
            && let KeyCode::Char(d @ '0'..='9') = key.code
            && (d != '0' || self.count.is_some())
        {
            let digit = (d as u8 - b'0') as usize;
            self.count = Some(
                self.count
                    .unwrap_or(0)
                    .saturating_mul(10)
                    .saturating_add(digit),
            );
            return;
        }

        let has_explicit_count = self.count.is_some();
        let count = self.take_count();

        if !matches!(key.code, KeyCode::Char('i' | 'a')) {
            self.visual_tag_selected = false;
        }

        match key.code {
            KeyCode::Esc => {
                self.record_visual_marks();
                self.mode = Mode::Normal;
                self.active_mut().cursors.collapse_selections();
            }
            KeyCode::Char(':') => {
                self.record_visual_marks();
                self.mode = Mode::Command(CmdKind::Ex);
                self.active_mut().cursors.collapse_selections();
                self.cmd_set_input("'<,'>".to_string());
                self.cmd_history_idx = None;
                self.update_cmdline_suggestions();
            }
            KeyCode::Char('v') => {
                if self.mode == Mode::Visual {
                    self.mode = Mode::Normal;
                    self.active_mut().cursors.collapse_selections();
                } else {
                    self.mode = Mode::Visual;
                }
            }
            KeyCode::Char('V') => {
                if self.mode == Mode::VisualLine {
                    self.mode = Mode::Normal;
                    self.active_mut().cursors.collapse_selections();
                } else {
                    self.mode = Mode::VisualLine;
                }
            }
            // Neovim `v_o` / `v_O`: swap anchor and head of visual selection!
            KeyCode::Char('o') | KeyCode::Char('O') => {
                for c in self.active_mut().cursors.cursors_mut() {
                    std::mem::swap(&mut c.anchor, &mut c.head);
                    c.sticky_col = None;
                }
            }
            KeyCode::PageUp => self.half_page_scroll(false, true),
            KeyCode::PageDown => self.half_page_scroll(true, true),
            KeyCode::Char('h') | KeyCode::Left => {
                self.move_visual_heads(|rope, c| {
                    c.sticky_col = None;
                    motion::move_left(rope, c.head, count)
                });
            }
            KeyCode::Char('l') | KeyCode::Right => {
                self.move_visual_heads(|rope, c| {
                    c.sticky_col = None;
                    motion::move_right(rope, c.head, count, false)
                });
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.move_vertical(true, count, true, false, true);
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.move_vertical(false, count, true, false, true);
            }
            KeyCode::Char('w') => {
                let spider = self.config.spider.enabled;
                let opts = self.config.spider.to_options();
                self.move_visual_heads(|rope, c| {
                    c.sticky_col = None;
                    if spider {
                        motion::spider_move_w(rope, c.head, count, opts)
                    } else {
                        motion::move_word_forward(rope, c.head, count, false)
                    }
                });
            }
            KeyCode::Char('W') => {
                self.move_visual_heads(|rope, c| {
                    c.sticky_col = None;
                    motion::move_word_forward(rope, c.head, count, true)
                });
            }
            KeyCode::Char('b') => {
                let spider = self.config.spider.enabled;
                let opts = self.config.spider.to_options();
                self.move_visual_heads(|rope, c| {
                    c.sticky_col = None;
                    if spider {
                        motion::spider_move_b(rope, c.head, count, opts)
                    } else {
                        motion::move_word_backward(rope, c.head, count, false)
                    }
                });
            }
            KeyCode::Char('B') => {
                self.move_visual_heads(|rope, c| {
                    c.sticky_col = None;
                    motion::move_word_backward(rope, c.head, count, true)
                });
            }
            KeyCode::Char('e') => {
                let spider = self.config.spider.enabled;
                let opts = self.config.spider.to_options();
                self.move_visual_heads(|rope, c| {
                    c.sticky_col = None;
                    if spider {
                        motion::spider_move_e(rope, c.head, count, opts)
                    } else {
                        motion::move_word_end(rope, c.head, count, false)
                    }
                });
            }
            KeyCode::Char('E') => {
                self.move_visual_heads(|rope, c| {
                    c.sticky_col = None;
                    motion::move_word_end(rope, c.head, count, true)
                });
            }
            KeyCode::Char('s') if self.config.surround.enabled => {
                self.pending = Pending::SurroundVisual { linewise: false };
            }
            KeyCode::Char('s') if self.config.hop.enabled => {
                self.pending = Pending::HopPrefix;
            }
            KeyCode::Char('{') => {
                self.move_visual_heads(|rope, c| {
                    c.sticky_col = None;
                    motion::move_paragraph(rope, c.head, false, count)
                });
            }
            KeyCode::Char('}') => {
                self.move_visual_heads(|rope, c| {
                    c.sticky_col = None;
                    motion::move_paragraph(rope, c.head, true, count)
                });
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
                    self.move_visual_heads(|rope, c| {
                        motion::find_char_on_line_ex(rope, c.head, ch, fwd, till, count, true)
                            .unwrap_or(c.head)
                    });
                }
            }
            KeyCode::Char(',') => {
                if let Some((ch, fwd, till)) = self.last_find_char {
                    self.move_visual_heads(|rope, c| {
                        motion::find_char_on_line_ex(rope, c.head, ch, !fwd, till, count, true)
                            .unwrap_or(c.head)
                    });
                }
            }
            KeyCode::Char('L') | KeyCode::Char('$') => {
                self.move_visual_heads(|rope, c| {
                    c.sticky_col = None;
                    let l = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_last_char(rope, l, false)
                });
            }
            KeyCode::Char('H') | KeyCode::Char('^') => {
                self.move_visual_heads(|rope, c| {
                    c.sticky_col = None;
                    let l = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_first_non_blank(rope, l)
                });
            }
            KeyCode::Char('0') => {
                self.move_visual_heads(|rope, c| {
                    c.sticky_col = None;
                    let l = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_start_char(rope, l)
                });
            }
            KeyCode::Char('I') if self.mode != Mode::VisualBlock => {
                self.multicursor_visual_insert(false)
            }
            KeyCode::Char('A') if self.mode != Mode::VisualBlock => {
                self.multicursor_visual_insert(true)
            }
            KeyCode::Char('M') => {
                self.start_multicursor_match();
            }
            KeyCode::Tab => self.buffer_next(),
            KeyCode::Char('G') => {
                let last = self.active().line_count().saturating_sub(1);
                let target = if has_explicit_count {
                    count.saturating_sub(1).min(last)
                } else {
                    last
                };
                self.move_visual_heads(|rope, c| {
                    c.sticky_col = None;
                    motion::line_first_non_blank(rope, target)
                });
            }
            KeyCode::Char('%') => {
                self.move_cursors_to_matching_bracket(true);
            }
            // Visual text objects `i` / `a`
            KeyCode::Char('i') => self.pending = Pending::VisualTextObj(true),
            KeyCode::Char('a') => self.pending = Pending::VisualTextObj(false),
            KeyCode::Char('g') => self.pending = Pending::G,
            KeyCode::Char('z') => self.pending = Pending::Z,
            KeyCode::Char(']') => self.pending = Pending::BracketNext,
            KeyCode::Char('[') => self.pending = Pending::BracketPrev,
            // Visual `p` -> paste WITHOUT overwriting unnamed register (keymaps.lua: `map('v', 'p', 'P')`)
            KeyCode::Char('p') | KeyCode::Char('P') => {
                self.visual_paste_no_yank();
            }
            // Visual-Block simultaneous multi-cursor `I` / `A`!
            KeyCode::Char('I') if self.mode == Mode::VisualBlock => {
                self.spawn_visual_block_cursors(false);
                self.active_mut().begin_undo_group();
                self.mode = Mode::Insert;
            }
            KeyCode::Char('A') if self.mode == Mode::VisualBlock => {
                self.spawn_visual_block_cursors(true);
                self.active_mut().begin_undo_group();
                self.mode = Mode::Insert;
            }
            KeyCode::Char('J') => {
                self.visual_join_lines(true);
            }
            KeyCode::Char('d') | KeyCode::Char('x') => {
                self.apply_visual_operator(Operator::Delete);
            }
            KeyCode::Char('c') => {
                self.apply_visual_operator(Operator::Change);
            }
            KeyCode::Char('y') => {
                self.apply_visual_operator(Operator::Yank);
            }
            KeyCode::Char('>') => {
                self.apply_visual_indent(true, count);
            }
            KeyCode::Char('<') => {
                self.apply_visual_indent(false, count);
            }
            KeyCode::Char('=') => {
                self.apply_visual_operator(Operator::AutoIndent);
            }
            KeyCode::Char('u') => {
                self.apply_visual_case(motion::CaseOp::Lower);
            }
            KeyCode::Char('U') => {
                self.apply_visual_case(motion::CaseOp::Upper);
            }
            KeyCode::Char('~') => {
                self.apply_visual_case(motion::CaseOp::Toggle);
            }
            _ => {}
        }
    }

    pub(super) fn spawn_visual_block_cursors(&mut self, at_right_edge: bool) {
        let buf = self.active();
        let primary = *buf.cursors.primary();
        let (l1, c1) = buf.cursor_line_col(primary.anchor);
        let (l2, c2) = buf.cursor_line_col(primary.head);
        let min_l = l1.min(l2);
        let max_l = l1.max(l2);
        let target_col = if at_right_edge {
            c1.max(c2) + 1
        } else {
            c1.min(c2)
        };

        let mut cursors = Vec::new();
        for line in min_l..=max_l {
            let start = motion::line_start_char(&buf.rope, line);
            let eol = motion::line_last_char(&buf.rope, line, true);
            let pos = (start + target_col).min(eol);
            cursors.push(Cursor::point(pos));
        }
        self.active_mut().cursors = CursorSet::from_cursors(cursors, 0);
    }

    pub(super) fn apply_visual_case(&mut self, case_op: motion::CaseOp) {
        let Some(visual_kind) = VisualKind::from_mode(self.mode) else {
            return;
        };
        let ranges = self.visual_selection_ranges(visual_kind);
        let is_single_block = visual_kind == VisualKind::Block && !self.active().cursors.is_multi();
        self.mode = Mode::Normal;
        if !ranges.is_empty() {
            let cursors = if is_single_block {
                vec![Cursor::point(ranges[0].0)]
            } else {
                ranges.iter().map(|&(s, _)| Cursor::point(s)).collect()
            };
            self.active_mut().cursors = CursorSet::from_cursors(cursors, 0);
        } else {
            self.active_mut().cursors.collapse_selections();
        }
        self.apply_case_ranges(case_op, ranges);
    }

    pub(super) fn apply_case_ranges(
        &mut self,
        case_op: motion::CaseOp,
        ranges: Vec<(usize, usize)>,
    ) {
        if ranges.is_empty() || !self.guard_modifiable() {
            self.clamp_normal_cursors();
            return;
        }
        let changes: Vec<Change> = {
            let rope = &self.active().rope;
            let len = rope.len_chars();
            ranges
                .iter()
                .filter_map(|&(s, e)| {
                    let s = s.min(len);
                    let e = e.min(len);
                    if s >= e {
                        return None;
                    }
                    let orig = rope.slice(s..e).to_string();
                    let transformed = motion::transform_case(&orig, case_op);
                    if transformed != orig {
                        Some(Change::new(s, e, transformed))
                    } else {
                        None
                    }
                })
                .collect()
        };
        if !changes.is_empty() {
            if ranges.len() == self.active().cursors.len() {
                for (cursor, &(s, _)) in self
                    .active_mut()
                    .cursors
                    .cursors_mut()
                    .iter_mut()
                    .zip(&ranges)
                {
                    cursor.anchor = s;
                    cursor.head = s;
                    cursor.sticky_col = None;
                }
            }
            self.apply_tx(
                Transaction::from_changes(changes),
                case_op.label(),
                Assoc::Before,
            );
        }
        self.clamp_normal_cursors();
    }

    pub(super) fn apply_visual_operator(&mut self, op: Operator) {
        if matches!(op, Operator::Indent | Operator::Outdent) {
            self.apply_visual_indent(op == Operator::Indent, 1);
            return;
        }
        if op == Operator::AutoIndent {
            let line_ranges = self.visual_selected_line_ranges();
            self.apply_auto_indent_line_ranges(line_ranges);
            return;
        }
        let is_line = self.mode == Mode::VisualLine;
        let buf = self.active();
        let len = buf.rope.len_chars();
        let mut ranges = Vec::new();
        let mut yanked = String::new();

        for c in buf.cursors.cursors() {
            let (s, e) = c.range();
            let (rs, re) = if is_line {
                let sl = buf.rope.char_to_line(s.min(len));
                let el = buf.rope.char_to_line(e.min(len));
                let start = buf.rope.line_to_char(sl);
                let end = if el + 1 < buf.rope.len_lines() {
                    buf.rope.line_to_char(el + 1)
                } else {
                    len
                };
                (start, end)
            } else {
                (s, (e + 1).min(len))
            };
            yanked.push_str(&buf.rope.slice(rs..re).to_string());
            ranges.push((rs, re));
        }

        let content = if is_line {
            if !yanked.ends_with('\n') {
                yanked.push('\n');
            }
            RegisterContent::linewise(yanked)
        } else {
            RegisterContent::charwise(yanked)
        };
        let reg = self.active_register.take();
        match op {
            Operator::Yank => {
                self.register_write_yank(reg, content);
                self.trigger_yank_highlight(ranges);
                self.mode = Mode::Normal;
                // Neovim `v_y` places cursor at the start of the yanked selection
                for c in self.active_mut().cursors.cursors_mut() {
                    let s = c.range().0;
                    c.head = s;
                    c.anchor = s;
                    c.sticky_col = None;
                }
            }
            Operator::Delete | Operator::Change => {
                self.register_write_delete(reg, content);
                if op == Operator::Change {
                    self.active_mut().begin_undo_group();
                }
                let changes = ranges
                    .into_iter()
                    .map(|(s, e)| Change::delete(s, e))
                    .collect();
                self.apply_tx(
                    Transaction::from_changes(changes),
                    "visual edit",
                    Assoc::Before,
                );
                self.active_mut().cursors.collapse_selections();
                self.mode = if op == Operator::Change {
                    Mode::Insert
                } else {
                    Mode::Normal
                };
                self.clamp_normal_cursors();
            }
            Operator::Indent
            | Operator::Outdent
            | Operator::AutoIndent
            | Operator::Comment
            | Operator::Case(_) => {
                unreachable!()
            }
        }
    }

    pub(super) fn visual_selected_line_ranges(&self) -> Vec<(usize, usize)> {
        let buf = self.active();
        let len = buf.rope.len_chars();
        let max_line = motion::effective_line_count(&buf.rope).saturating_sub(1);
        buf.cursors
            .cursors()
            .iter()
            .map(|c| {
                let (s, e) = c.range();
                let sl = buf.rope.char_to_line(s.min(len)).min(max_line);
                let el = buf.rope.char_to_line(e.min(len)).min(max_line);
                (sl, el.max(sl))
            })
            .collect()
    }

    pub(super) fn apply_visual_indent(&mut self, indent: bool, shifts: usize) {
        let line_ranges = self.visual_selected_line_ranges();
        self.apply_indent_line_ranges(indent, line_ranges, shifts);
    }

    /// Computes the half-open char ranges covered by the current visual selection(s)
    /// for `VisualKind::Char`, `VisualKind::Line`, or `VisualKind::Block`.
    pub(super) fn visual_selection_ranges(&self, visual_kind: VisualKind) -> Vec<(usize, usize)> {
        let buf = self.active();
        let len = buf.rope.len_chars();
        let mut ranges = Vec::new();
        match visual_kind {
            VisualKind::Char => {
                for c in buf.cursors.cursors() {
                    let (s, e) = c.range();
                    ranges.push((s.min(len), (e + 1).min(len)));
                }
            }
            VisualKind::Line => {
                for c in buf.cursors.cursors() {
                    let (s, e) = c.range();
                    let sl = buf.rope.char_to_line(s.min(len));
                    let el = buf.rope.char_to_line(e.min(len));
                    let start = buf.rope.line_to_char(sl);
                    let end = motion::line_last_char(&buf.rope, el, true);
                    ranges.push((start, end));
                }
            }
            VisualKind::Block => {
                for c in buf.cursors.cursors() {
                    let (l1, c1) = buf.cursor_line_col(c.anchor);
                    let (l2, c2) = buf.cursor_line_col(c.head);
                    let min_l = l1.min(l2);
                    let max_l = l1.max(l2);
                    let min_c = c1.min(c2);
                    let max_c = c1.max(c2);
                    for line in min_l..=max_l {
                        let ls = motion::line_start_char(&buf.rope, line);
                        let eol = motion::line_last_char(&buf.rope, line, true);
                        let rs = (ls + min_c).min(eol);
                        let re = (ls + max_c + 1).min(eol);
                        if rs < re {
                            ranges.push((rs, re));
                        }
                    }
                }
            }
        }
        ranges
    }

    pub(super) fn visual_primary_selection_text(&self) -> String {
        let buf = self.active();
        let len = buf.rope.len_chars();
        let (s, e) = buf.cursors.primary().range();
        let end = (e + 1).min(len);
        if s < end {
            buf.rope.slice(s..end).to_string()
        } else {
            String::new()
        }
    }

    /// Visual `p` (keymaps.lua `map('v', 'p', 'P')`): replaces selection with register content
    /// WITHOUT overwriting the unnamed register with the deleted text.
    pub(super) fn visual_paste_no_yank(&mut self) {
        let reg = self.active_register.take();
        let Some(content) = self.register_read(reg) else {
            self.mode = Mode::Normal;
            self.active_mut().cursors.collapse_selections();
            return;
        };
        let is_line = self.mode == Mode::VisualLine;
        let buf = self.active();
        let len = buf.rope.len_chars();
        let changes: Vec<Change> = buf
            .cursors
            .cursors()
            .iter()
            .map(|c| {
                let (s, e) = c.range();
                let (rs, re) = if is_line {
                    let sl = buf.rope.char_to_line(s.min(len));
                    let el = buf.rope.char_to_line(e.min(len));
                    let start = buf.rope.line_to_char(sl);
                    let end = if el + 1 < buf.rope.len_lines() {
                        buf.rope.line_to_char(el + 1)
                    } else {
                        len
                    };
                    (start, end)
                } else {
                    (s, (e + 1).min(len))
                };
                Change::new(rs, re, content.text.clone())
            })
            .collect();
        self.apply_tx(
            Transaction::from_changes(changes),
            "visual paste",
            Assoc::After,
        );
        self.active_mut().cursors.collapse_selections();
        self.mode = Mode::Normal;
    }

    pub(super) fn select_visual_text_object(&mut self, inner: bool, obj: char) {
        let id = self.active_buffer;
        let len = self.buffers[&id].rope.len_chars();
        let cursors: Vec<Cursor> = self.buffers[&id].cursors.cursors().to_vec();
        let mut new_cursors = Vec::new();
        let mut did_select_tag = false;
        let mut collapsed_empty_tag = false;
        for c in cursors {
            let expand_from = if obj == 't' && (c.anchor != c.head || self.visual_tag_selected) {
                let (sel_s, sel_e_incl) = c.range();
                Some((sel_s, (sel_e_incl + 1).min(len)))
            } else {
                None
            };
            let range = self.resolve_text_object_range(id, c.head, inner, obj, expand_from);
            if let Some((s, e)) = range {
                if e > s {
                    new_cursors.push(Cursor::selection(s, e - 1));
                    if obj == 't' {
                        did_select_tag = true;
                    }
                } else if obj == 't' {
                    // Empty paired tag (e.g. `vit` on `<div></div>`): collapse cursor inside and
                    // select nothing (exit Visual mode).
                    new_cursors.push(Cursor::point(s));
                    collapsed_empty_tag = true;
                } else {
                    new_cursors.push(c);
                }
            } else {
                new_cursors.push(c);
            }
        }
        self.visual_tag_selected = did_select_tag && !collapsed_empty_tag;
        if !new_cursors.is_empty() {
            let primary = self.active().cursors.primary_index();
            self.active_mut().cursors = CursorSet::from_cursors(new_cursors, primary);
        }
        if collapsed_empty_tag && !did_select_tag {
            self.mode = Mode::Normal;
            self.clamp_normal_cursors();
        }
    }

    /// Records the inclusive 0-based line range touched by the current visual selection (`'<`, `'>`).
    pub(super) fn record_visual_marks(&mut self) {
        let buf = self.active();
        let len = buf.rope.len_chars();
        let max_line = buf.line_count().saturating_sub(1);
        let mut min_line = max_line;
        let mut max_sel_line = 0usize;
        let mut any = false;
        for c in buf.cursors.cursors() {
            let (s, e) = c.range();
            let sl = buf.rope.char_to_line(s.min(len)).min(max_line);
            let el = buf.rope.char_to_line(e.min(len)).min(max_line);
            min_line = min_line.min(sl);
            max_sel_line = max_sel_line.max(el);
            any = true;
        }
        if any {
            self.last_visual_line_range
                .insert(self.active_buffer, (min_line, max_sel_line));
        }
    }

    pub(super) fn move_visual_heads<F>(&mut self, mut f: F)
    where
        F: FnMut(&ropey::Rope, &mut Cursor) -> usize,
    {
        let buf = self.active_mut();
        for c in buf.cursors.cursors_mut() {
            c.head = f(&buf.rope, c);
            c.sticky_col = None;
        }
    }

    pub(super) fn move_visual_heads_keep_sticky<F>(&mut self, mut f: F)
    where
        F: FnMut(&ropey::Rope, &mut Cursor) -> usize,
    {
        let buf = self.active_mut();
        for c in buf.cursors.cursors_mut() {
            c.head = f(&buf.rope, c);
        }
    }
}
