use super::*;

impl Editor {
    /// Handles only argument-taking pending states in Normal mode (`"` register, `f`/`F`/`t`/`T`
    /// find char, `sf` hop char, `r` replace char, operator-pending motions/text objects, and
    /// surround motions/delimiters). All Normal-mode keybindings are resolved from `[keys.normal]`
    /// and buffer-local keymaps in config.
    pub(crate) async fn handle_normal_key(&mut self, key: KeyEvent) {
        match self.pending.clone() {
            Pending::None => {}
            Pending::Register => {
                self.pending = Pending::None;
                if let KeyCode::Char(c) = key.code {
                    self.active_register = Some(c);
                } else {
                    self.clear_count();
                }
            }
            Pending::FindChar { forward, till } => {
                self.pending = Pending::None;
                let count = self.take_count();
                if let KeyCode::Char(ch) = key.code {
                    let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                    self.last_find_char = Some((ch, forward, till));
                    self.move_all_cursors(|rope, c| {
                        Self::oil_find_char_on_line(
                            rope, is_oil, c.head, ch, forward, till, count, false,
                        )
                        .unwrap_or(c.head)
                    });
                }
            }
            Pending::HopChar1 { for_visual } => {
                self.pending = Pending::None;
                self.status_message.clear();
                if let KeyCode::Char(ch) = key.code {
                    self.start_hop_char1(ch, for_visual);
                }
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
            }
            Pending::Operator { op, op_count } => {
                self.handle_operator_motion(op, op_count, key);
            }
            Pending::OperatorG(op) => {
                self.pending = Pending::None;
                self.handle_operator_g_motion(op, key);
            }
            Pending::OperatorFindChar { op, forward, till } => {
                self.pending = Pending::None;
                let count = self.take_count();
                if let KeyCode::Char(ch) = key.code {
                    self.last_find_char = Some((ch, forward, till));
                    self.apply_operator_find_char(op, ch, forward, till, count);
                }
            }
            Pending::OperatorTextObj(op, inner) => {
                self.pending = Pending::None;
                if let KeyCode::Char(obj) = key.code {
                    self.apply_operator_text_object(op, inner, obj);
                }
            }
            Pending::SurroundAddMotion { linewise } => {
                self.handle_surround_add_motion(key, linewise);
            }
            Pending::SurroundAddTextObj { inner, linewise } => {
                self.pending = Pending::None;
                if let KeyCode::Char(obj) = key.code {
                    let ranges = self.compute_text_object_ranges(inner, obj);
                    if !ranges.is_empty() {
                        self.pending = Pending::SurroundAddChar { ranges, linewise };
                    }
                }
            }
            Pending::SurroundAddChar { ranges, linewise } => {
                self.pending = Pending::None;
                if let KeyCode::Char(ch) = key.code {
                    self.apply_surround_add(ranges, ch, linewise);
                }
            }
            Pending::SurroundDelete => {
                self.pending = Pending::None;
                if let KeyCode::Char(target) = key.code {
                    self.apply_surround_delete(target);
                }
            }
            Pending::SurroundChangeTarget { linewise } => {
                self.pending = Pending::None;
                if let KeyCode::Char(target) = key.code {
                    let spans = self.find_surround_spans(target);
                    if !spans.is_empty() {
                        self.pending = Pending::SurroundChangeRepl { spans, linewise };
                    }
                }
            }
            Pending::SurroundChangeRepl { spans, linewise } => {
                self.pending = Pending::None;
                if let KeyCode::Char(repl) = key.code {
                    self.apply_surround_change(spans, repl, linewise);
                }
            }
            Pending::SurroundVisual { .. }
            | Pending::SurroundInsert { .. }
            | Pending::VisualTextObj(_) => {
                self.pending = Pending::None;
            }
        }
    }

    pub(crate) fn action_goto_first_line(&mut self, is_visual: bool) {
        self.record_current_jump();
        let line = self.count.take().unwrap_or(1).saturating_sub(1);
        let max_line = self.active().line_count().saturating_sub(1);
        let target_line = line.min(max_line);
        let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
        if is_visual {
            self.move_visual_heads_keep_sticky(|rope, c| {
                let cur_line = rope.char_to_line(c.head.min(rope.len_chars()));
                let cur_col = c.head - rope.line_to_char(cur_line);
                let col = *c.sticky_col.get_or_insert(cur_col);
                let start = rope.line_to_char(target_line);
                let end = motion::line_last_char(rope, target_line, false);
                (start + col).min(end)
            });
        } else {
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
    }

    pub(crate) fn action_goto_last_line(&mut self, is_visual: bool) {
        self.record_current_jump();
        let explicit = self.count.take();
        let max_line = self.active().line_count().saturating_sub(1);
        let target_line = match explicit {
            Some(n) => n.saturating_sub(1).min(max_line),
            None => max_line,
        };
        let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
        if is_visual {
            self.move_visual_heads_keep_sticky(|rope, c| {
                let cur_line = rope.char_to_line(c.head.min(rope.len_chars()));
                let cur_col = c.head - rope.line_to_char(cur_line);
                let col = *c.sticky_col.get_or_insert(cur_col);
                let start = rope.line_to_char(target_line);
                let end = motion::line_last_char(rope, target_line, false);
                (start + col).min(end)
            });
        } else {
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
    }

    pub(crate) fn action_repeat_find_char(&mut self, reverse: bool, is_visual: bool) {
        let count = self.take_count();
        if let Some((ch, forward, till)) = self.last_find_char {
            let dir = if reverse { !forward } else { forward };
            if is_visual {
                self.move_visual_heads(|rope, c| {
                    motion::find_char_on_line(rope, c.head, ch, dir, till, count).unwrap_or(c.head)
                });
            } else {
                let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                self.move_all_cursors(|rope, c| {
                    Self::oil_find_char_on_line(rope, is_oil, c.head, ch, dir, till, count, true)
                        .unwrap_or(c.head)
                });
            }
        }
    }

    pub(crate) fn action_enter_insert(&mut self, trigger: KeyEvent, pos: InsertEntry) {
        if !self.guard_modifiable() {
            return;
        }
        if matches!(self.active().kind, BufferKind::Linked) {
            let line = self
                .active()
                .cursor_line_col(self.active().cursors.primary().head)
                .0;
            if self.is_linked_header_line(self.active_buffer, line) {
                if matches!(pos, InsertEntry::OpenBelow) {
                    // `o` on a file header opens a new first line inside that file section.
                    let target_line =
                        (line + 1).min(self.active().rope.len_lines().saturating_sub(1));
                    let sol = motion::line_start_char(&self.active().rope, target_line);
                    self.active_mut().cursors = CursorSet::single(Cursor::point(sol));
                    self.start_edit_recording(trigger);
                    self.active_mut().begin_undo_group();
                    self.apply_tx(
                        Transaction::from_changes(vec![Change::insert(sol, "\n")]),
                        "open line at section top",
                        Assoc::Before,
                    );
                    self.active_mut().cursors = CursorSet::single(Cursor::point(sol));
                    self.mode = Mode::Insert;
                    return;
                }
                self.status_message =
                    "Linked: cannot edit file header (<CR> to open, za to fold)".into();
                return;
            }
        }
        self.start_edit_recording(trigger);
        match pos {
            InsertEntry::Here => {}
            InsertEntry::After => {
                self.move_all_cursors(|rope, c| motion::move_right(rope, c.head, 1, true));
            }
            InsertEntry::LineStart => {
                self.move_all_cursors(|rope, c| {
                    let l = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_first_non_blank(rope, l)
                });
            }
            InsertEntry::LineEnd => {
                self.move_all_cursors(|rope, c| {
                    let l = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_last_char(rope, l, true)
                });
            }
            InsertEntry::OpenBelow => {
                let orig_cursors = self.active().cursors.clone();
                let folds = self.active().folded_ranges.clone();
                self.active_mut().begin_undo_group();
                self.move_all_cursors(|rope, c| {
                    let l = rope.char_to_line(c.head.min(rope.len_chars()));
                    let target_l = folds.iter().find(|&&(s, _)| s == l).map_or(l, |&(_, e)| e);
                    motion::line_last_char(rope, target_l, true)
                });
                self.insert_newline_at_cursors("open line below");
                self.active_mut()
                    .set_current_undo_cursors_before(orig_cursors);
                self.mode = Mode::Insert;
                return;
            }
            InsertEntry::OpenAbove => {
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
                return;
            }
        }
        self.active_mut().begin_undo_group();
        self.mode = Mode::Insert;
    }

    pub(crate) fn action_delete_char(&mut self, forward: bool) {
        let count = self.take_count();
        let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
        let mut deleted_all = String::new();
        let changes: Vec<Change> = self
            .active()
            .cursors
            .cursors()
            .iter()
            .filter_map(|c| {
                let rope = &self.active().rope;
                if forward {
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
                } else {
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
                }
            })
            .collect();
        if !changes.is_empty() {
            let reg = self.active_register.take();
            self.registers
                .set_delete(reg, RegisterContent::charwise(deleted_all));
            self.apply_tx(
                Transaction::from_changes(changes),
                if forward {
                    "delete char"
                } else {
                    "delete char before"
                },
                Assoc::Before,
            );
            self.clamp_normal_cursors();
        }
    }

    pub(crate) fn action_toggle_char_case(&mut self) {
        let count = self.take_count();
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

    pub(crate) fn insert_blank_lines(&mut self, below: bool) {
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
                    let target_l = self.active().fold_end_at(line).unwrap_or(line);
                    motion::line_last_char(rope, target_l, true)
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
    pub(crate) fn clamp_normal_cursors(&mut self) {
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

#[derive(Debug, Clone, Copy)]
pub(crate) enum InsertEntry {
    Here,
    After,
    LineStart,
    LineEnd,
    OpenBelow,
    OpenAbove,
}
