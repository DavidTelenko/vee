use super::*;

impl Editor {
    /// Handles only argument-taking pending states in Visual mode (`i`/`a` text objects,
    /// `f`/`F`/`t`/`T` find char, `sf` hop char, and `s`/`gS` visual surround delimiter).
    /// All Visual-mode keybindings are resolved from `[keys.visual]` in config.
    pub(crate) async fn handle_visual_key(&mut self, key: KeyEvent) {
        match self.pending.clone() {
            Pending::VisualTextObj(inner) => {
                self.pending = Pending::None;
                self.clear_count();
                if let KeyCode::Char(obj) = key.code {
                    self.select_visual_text_object(inner, obj);
                } else {
                    self.visual_tag_selected = false;
                }
            }
            Pending::FindChar { forward, till } => {
                self.pending = Pending::None;
                self.visual_tag_selected = false;
                let count = self.take_count();
                if let KeyCode::Char(ch) = key.code {
                    self.last_find_char = Some((ch, forward, till));
                    self.move_visual_heads(|rope, c| {
                        motion::find_char_on_line(rope, c.head, ch, forward, till, count)
                            .unwrap_or(c.head)
                    });
                }
            }
            Pending::HopChar1 { for_visual } => {
                self.pending = Pending::None;
                self.status_message.clear();
                self.visual_tag_selected = false;
                if let KeyCode::Char(ch) = key.code {
                    self.start_hop_char1(ch, for_visual);
                }
            }
            Pending::SurroundVisual { linewise } => {
                self.pending = Pending::None;
                self.visual_tag_selected = false;
                if let KeyCode::Char(ch) = key.code {
                    self.apply_surround_visual(ch, linewise);
                }
            }
            _ => {
                self.pending = Pending::None;
            }
        }
    }

    pub(crate) fn spawn_visual_block_cursors(&mut self, at_right_edge: bool) {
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

    pub(crate) fn apply_visual_case(&mut self, case_op: motion::CaseOp) {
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

    pub(crate) fn apply_case_ranges(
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

    pub(crate) fn apply_visual_operator(&mut self, op: Operator) {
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

    pub(crate) fn visual_selected_line_ranges(&self) -> Vec<(usize, usize)> {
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

    pub(crate) fn apply_visual_indent(&mut self, indent: bool, shifts: usize) {
        let line_ranges = self.visual_selected_line_ranges();
        self.apply_indent_line_ranges(indent, line_ranges, shifts);
    }

    /// Computes the half-open char ranges covered by the current visual selection(s)
    /// for `VisualKind::Char`, `VisualKind::Line`, or `VisualKind::Block`.
    pub(crate) fn visual_selection_ranges(&self, visual_kind: VisualKind) -> Vec<(usize, usize)> {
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
                    let (sl, el) = buf.expand_line_range_for_folds(sl, el);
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

    pub(crate) fn visual_primary_selection_text(&self) -> String {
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
    pub(crate) fn visual_paste_no_yank(&mut self) {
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

    pub(crate) fn select_visual_text_object(&mut self, inner: bool, obj: char) {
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

    /// Records the current visual selection & inclusive 0-based line marks (`'<`, `'>`).
    pub(crate) fn record_visual_marks(&mut self) {
        let kind = VisualKind::from_mode(self.mode).unwrap_or(VisualKind::Char);
        let buf = self.active();
        let len = buf.rope.len_chars();
        let max_line = buf.line_count().saturating_sub(1);
        let mut min_line = max_line;
        let mut max_sel_line = 0usize;
        let mut char_ranges = Vec::with_capacity(buf.cursors.len());
        for c in buf.cursors.cursors() {
            let (s, e) = c.range();
            let sl = buf.rope.char_to_line(s.min(len)).min(max_line);
            let el = buf.rope.char_to_line(e.min(len)).min(max_line);
            min_line = min_line.min(sl);
            max_sel_line = max_sel_line.max(el);
            char_ranges.push((s, e));
        }
        if !char_ranges.is_empty() {
            let buf_version = buf.version;
            self.last_visual_selection.insert(
                self.active_buffer,
                LastVisualSelection {
                    kind,
                    line_range: (min_line, max_sel_line),
                    char_ranges,
                    buf_version,
                },
            );
        }
    }

    pub(crate) fn move_visual_heads<F>(&mut self, mut f: F)
    where
        F: FnMut(&ropey::Rope, &mut Cursor) -> usize,
    {
        let buf = self.active_mut();
        for c in buf.cursors.cursors_mut() {
            c.head = f(&buf.rope, c);
            c.sticky_col = None;
        }
    }

    pub(crate) fn move_visual_heads_keep_sticky<F>(&mut self, mut f: F)
    where
        F: FnMut(&ropey::Rope, &mut Cursor) -> usize,
    {
        let buf = self.active_mut();
        for c in buf.cursors.cursors_mut() {
            c.head = f(&buf.rope, c);
        }
    }
}
