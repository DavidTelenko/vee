use super::*;

impl Editor {
    pub(crate) fn surround_current_line_ranges(&self) -> Vec<(usize, usize)> {
        let buf = self.active();
        let len = buf.rope.len_chars();
        buf.cursors
            .cursors()
            .iter()
            .filter_map(|c| {
                let l = buf.rope.char_to_line(c.head.min(len));
                let s = motion::line_first_non_blank(&buf.rope, l);
                let e = motion::line_last_char(&buf.rope, l, true);
                (s <= e).then_some((s, e))
            })
            .collect()
    }

    pub(crate) fn handle_surround_add_motion(&mut self, key: KeyEvent, linewise: bool) {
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
        let count = self.take_count();
        match key.code {
            KeyCode::Esc => {
                self.pending = Pending::None;
            }
            KeyCode::Char('s') if !linewise => {
                let ranges = self.surround_current_line_ranges();
                self.pending = Pending::SurroundAddChar { ranges, linewise };
            }
            KeyCode::Char('S') if linewise => {
                let ranges = self.surround_current_line_ranges();
                self.pending = Pending::SurroundAddChar { ranges, linewise };
            }
            KeyCode::Char('i') => {
                self.pending = Pending::SurroundAddTextObj {
                    inner: true,
                    linewise,
                };
            }
            KeyCode::Char('a') => {
                self.pending = Pending::SurroundAddTextObj {
                    inner: false,
                    linewise,
                };
            }
            other => {
                self.pending = Pending::None;
                let spider = self.config.spider.enabled;
                let spider_opts = self.config.spider.to_options();
                let buf = self.active();
                let len = buf.rope.len_chars();
                let ranges: Vec<(usize, usize)> = buf
                    .cursors
                    .cursors()
                    .iter()
                    .filter_map(|c| {
                        let start = c.head.min(len);
                        let (rs, re) = match other {
                            KeyCode::Char('w') => {
                                let end = if spider {
                                    motion::spider_move_e(&buf.rope, start, count, spider_opts) + 1
                                } else {
                                    // `ysw` surrounds the word without trailing whitespace (like nvim-surround)
                                    let next_w =
                                        motion::move_word_forward(&buf.rope, start, count, false);
                                    let mut e = next_w;
                                    while e > start
                                        && buf.rope.char(e - 1).is_whitespace()
                                        && buf.rope.char(e - 1) != '\n'
                                    {
                                        e -= 1;
                                    }
                                    e
                                };
                                (start, end.min(len))
                            }
                            KeyCode::Char('W') => {
                                let next_w =
                                    motion::move_word_forward(&buf.rope, start, count, true);
                                let mut e = next_w;
                                while e > start
                                    && buf.rope.char(e - 1).is_whitespace()
                                    && buf.rope.char(e - 1) != '\n'
                                {
                                    e -= 1;
                                }
                                (start, e.min(len))
                            }
                            KeyCode::Char('e') => {
                                let e = if spider {
                                    motion::spider_move_e(&buf.rope, start, count, spider_opts)
                                } else {
                                    motion::move_word_end(&buf.rope, start, count, false)
                                };
                                (start, (e + 1).min(len))
                            }
                            KeyCode::Char('E') => {
                                let e = motion::move_word_end(&buf.rope, start, count, true);
                                (start, (e + 1).min(len))
                            }
                            KeyCode::Char('b') => {
                                let s = if spider {
                                    motion::spider_move_b(&buf.rope, start, count, spider_opts)
                                } else {
                                    motion::move_word_backward(&buf.rope, start, count, false)
                                };
                                (s, start)
                            }
                            KeyCode::Char('B') => {
                                let s = motion::move_word_backward(&buf.rope, start, count, true);
                                (s, start)
                            }
                            KeyCode::Char('$') | KeyCode::Char('L') => {
                                let l = buf.rope.char_to_line(start);
                                (start, motion::line_last_char(&buf.rope, l, true))
                            }
                            KeyCode::Char('0') => {
                                let l = buf.rope.char_to_line(start);
                                (motion::line_start_char(&buf.rope, l), start)
                            }
                            KeyCode::Char('^') | KeyCode::Char('H') => {
                                let l = buf.rope.char_to_line(start);
                                let s = motion::line_first_non_blank(&buf.rope, l);
                                if s <= start { (s, start) } else { (start, s) }
                            }
                            KeyCode::Char('l') => {
                                let l = buf.rope.char_to_line(start);
                                let eol = motion::line_last_char(&buf.rope, l, true);
                                (start, (start + count).min(eol))
                            }
                            KeyCode::Char('h') => {
                                let l = buf.rope.char_to_line(start);
                                let sol = motion::line_start_char(&buf.rope, l);
                                (start.saturating_sub(count).max(sol), start)
                            }
                            KeyCode::Char('%') => {
                                let m = self.match_bracket_in_active_buffer(start)?;
                                if m >= start {
                                    (start, (m + 1).min(len))
                                } else {
                                    (m, (start + 1).min(len))
                                }
                            }
                            _ => return None,
                        };
                        (rs <= re).then_some((rs, re))
                    })
                    .collect();
                if !ranges.is_empty() {
                    self.pending = Pending::SurroundAddChar { ranges, linewise };
                }
            }
        }
    }

    pub(crate) fn line_indent_at(&self, char_pos: usize) -> String {
        let rope = &self.active().rope;
        let l = rope.char_to_line(char_pos.min(rope.len_chars()));
        let slice = rope.line(l);
        slice
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect()
    }

    pub(crate) fn apply_surround_add(
        &mut self,
        ranges: Vec<(usize, usize)>,
        ch: char,
        linewise: bool,
    ) {
        if ranges.is_empty() {
            return;
        }
        let (left, right) = vee_core::surround::pair_for_add(ch);
        let mut changes = Vec::with_capacity(ranges.len() * 2);
        for (s, e) in ranges {
            if linewise {
                let indent = self.line_indent_at(s);
                changes.push(Change::insert(s, format!("{left}\n{indent}")));
                changes.push(Change::insert(e, format!("\n{indent}{right}")));
            } else {
                changes.push(Change::insert(s, left.clone()));
                changes.push(Change::insert(e, right.clone()));
            }
        }
        self.apply_tx(
            Transaction::from_changes(changes),
            "surround add",
            Assoc::Before,
        );
        self.clamp_normal_cursors();
    }

    pub(crate) fn apply_surround_delete(&mut self, target: char) {
        let aliases = self.config.surround.char_aliases();
        let buf = self.active();
        let mut changes = Vec::new();
        let mut new_heads = Vec::new();
        let mut shift: isize = 0;

        for c in buf.cursors.cursors() {
            if let Some(span) =
                vee_core::surround::find_surrounding_pair(&buf.rope, c.head, target, &aliases)
            {
                let open_len = span.open_end.saturating_sub(span.open_start);
                let close_len = span.close_end.saturating_sub(span.close_start);
                let target_head = (span.open_start as isize + shift).max(0) as usize;
                new_heads.push(target_head);
                shift -= (open_len + close_len) as isize;
                changes.push(Change::delete(span.open_start, span.open_end));
                changes.push(Change::delete(span.close_start, span.close_end));
            }
        }
        if !changes.is_empty() {
            self.apply_tx(
                Transaction::from_changes(changes),
                "surround delete",
                Assoc::Before,
            );
            let buf = self.active_mut();
            let len = buf.rope.len_chars();
            if new_heads.len() == buf.cursors.cursors().len() {
                for (c, pos) in buf.cursors.cursors_mut().iter_mut().zip(new_heads) {
                    let p = pos.min(len.saturating_sub(1));
                    c.head = p;
                    c.anchor = p;
                    c.sticky_col = None;
                }
            }
            self.clamp_normal_cursors();
        }
    }

    pub(crate) fn find_surround_spans(
        &self,
        target: char,
    ) -> Vec<vee_core::surround::SurroundSpan> {
        let aliases = self.config.surround.char_aliases();
        self.active()
            .cursors
            .cursors()
            .iter()
            .filter_map(|c| {
                vee_core::surround::find_surrounding_pair(
                    &self.active().rope,
                    c.head,
                    target,
                    &aliases,
                )
            })
            .collect()
    }

    pub(crate) fn apply_surround_change(
        &mut self,
        spans: Vec<vee_core::surround::SurroundSpan>,
        repl: char,
        linewise: bool,
    ) {
        if spans.is_empty() {
            return;
        }
        let (new_left, new_right) = vee_core::surround::pair_for_add(repl);
        let mut changes = Vec::with_capacity(spans.len() * 2);
        for span in spans {
            if linewise {
                let indent = self.line_indent_at(span.open_start);
                changes.push(Change::new(
                    span.open_start,
                    span.open_end,
                    format!("{new_left}\n{indent}"),
                ));
                changes.push(Change::new(
                    span.close_start,
                    span.close_end,
                    format!("\n{indent}{new_right}"),
                ));
            } else {
                changes.push(Change::new(
                    span.open_start,
                    span.open_end,
                    new_left.clone(),
                ));
                changes.push(Change::new(
                    span.close_start,
                    span.close_end,
                    new_right.clone(),
                ));
            }
        }
        self.apply_tx(
            Transaction::from_changes(changes),
            "surround change",
            Assoc::Before,
        );
        self.clamp_normal_cursors();
    }

    pub(crate) fn apply_surround_visual(&mut self, ch: char, linewise: bool) {
        let was_visual_line = self.mode == Mode::VisualLine;
        let buf = self.active();
        let len = buf.rope.len_chars();
        let ranges: Vec<(usize, usize)> = buf
            .cursors
            .cursors()
            .iter()
            .filter_map(|c| {
                let (s, e) = c.range();
                if was_visual_line {
                    let sl = buf.rope.char_to_line(s.min(len));
                    let el = buf.rope.char_to_line(e.min(len));
                    let rs = motion::line_first_non_blank(&buf.rope, sl);
                    let re = motion::line_last_char(&buf.rope, el, true);
                    (rs <= re).then_some((rs, re))
                } else {
                    let rs = s.min(len);
                    let re = (e + 1).min(len);
                    (rs <= re).then_some((rs, re))
                }
            })
            .collect();

        self.mode = Mode::Normal;
        for c in self.active_mut().cursors.cursors_mut() {
            let s = c.range().0;
            c.head = s;
            c.anchor = s;
            c.sticky_col = None;
        }
        self.apply_surround_add(ranges, ch, linewise || was_visual_line);
    }

    pub(crate) fn apply_surround_insert(&mut self, ch: char, linewise: bool) {
        let (left, right) = vee_core::surround::pair_for_add(ch);
        let positions: Vec<usize> = self
            .active()
            .cursors
            .cursors()
            .iter()
            .map(|c| c.head)
            .collect();
        let mut changes = Vec::with_capacity(positions.len());
        let mut new_heads = Vec::with_capacity(positions.len());
        let mut shift = 0usize;
        for pos in positions {
            let (inserted, cursor_offset) = if linewise {
                let indent = self.line_indent_at(pos);
                let text = format!("{left}\n{indent}\n{indent}{right}");
                let off = left.chars().count() + 1 + indent.chars().count();
                (text, off)
            } else {
                let text = format!("{left}{right}");
                let off = left.chars().count();
                (text, off)
            };
            let ins_len = inserted.chars().count();
            new_heads.push(pos + shift + cursor_offset);
            shift += ins_len;
            changes.push(Change::insert(pos, inserted));
        }
        if !changes.is_empty() {
            self.apply_tx(
                Transaction::from_changes(changes),
                "surround insert",
                Assoc::After,
            );
            let buf = self.active_mut();
            for (c, head) in buf.cursors.cursors_mut().iter_mut().zip(new_heads) {
                c.head = head;
                c.anchor = head;
                c.sticky_col = None;
            }
        }
    }

    pub(crate) fn should_sync_clipboard(&self, reg: Option<char>) -> bool {
        match reg {
            Some('+' | '*') => true,
            Some('_') => false,
            None | Some('"') => self.config.uses_system_clipboard(),
            _ => false,
        }
    }

    pub(crate) fn register_write_yank(&mut self, reg: Option<char>, mut content: RegisterContent) {
        if matches!(self.active().kind, BufferKind::Linked) {
            content.text = strip_linked_header_lines(&content.text);
        }
        let sync = self.should_sync_clipboard(reg);
        if sync {
            self.clipboard.set(&content.text);
            self.registers.set_yank(Some('+'), content.clone());
        }
        self.registers.set_yank(reg, content);
    }

    pub(crate) fn register_write_delete(
        &mut self,
        reg: Option<char>,
        mut content: RegisterContent,
    ) {
        if matches!(self.active().kind, BufferKind::Linked) {
            content.text = strip_linked_header_lines(&content.text);
        }
        let sync = self.should_sync_clipboard(reg);
        if sync {
            self.clipboard.set(&content.text);
            self.registers.set_delete(Some('+'), content.clone());
        }
        self.registers.set_delete(reg, content);
    }

    pub(crate) fn register_read(&self, reg: Option<char>) -> Option<RegisterContent> {
        if self.should_sync_clipboard(reg)
            && let Some(sys_text) = self.clipboard.get()
            && !sys_text.is_empty()
        {
            if let Some(cached) = self.registers.get(reg)
                && cached.text == sys_text
            {
                return Some(cached.clone());
            }
            if let Some(cached_plus) = self.registers.get(Some('+'))
                && cached_plus.text == sys_text
            {
                return Some(cached_plus.clone());
            }
            return Some(if sys_text.ends_with('\n') {
                RegisterContent::linewise(sys_text)
            } else {
                RegisterContent::charwise(sys_text)
            });
        }
        self.registers.get(reg).cloned()
    }

    pub(crate) fn paste(&mut self, after: bool, count: usize) {
        if !self.guard_modifiable() {
            return;
        }
        let count = count.max(1);
        let reg = self.active_register.take();
        let Some(content) = self.register_read(reg) else {
            return;
        };
        if content.text.is_empty() {
            return;
        }
        let buf = self.active();
        let len = buf.rope.len_chars();
        let total_lines = buf.rope.len_lines();

        if content.linewise {
            let mut single = content.text.clone();
            if !single.ends_with('\n') {
                single.push('\n');
            }
            let normalized = single.repeat(count);
            let mut target_lines = Vec::new();
            let mut line_shift = 0usize;
            let pasted_line_count = normalized.matches('\n').count();
            let changes: Vec<Change> = buf
                .cursors
                .cursors()
                .iter()
                .map(|c| {
                    let l = buf.rope.char_to_line(c.head.min(len));
                    if after {
                        let target_l = buf.fold_end_at(l).unwrap_or(l);
                        target_lines.push(target_l + 1 + line_shift);
                        line_shift += pasted_line_count;
                        if target_l + 1 < total_lines {
                            let pos = buf.rope.line_to_char(target_l + 1);
                            Change::insert(pos, normalized.clone())
                        } else {
                            // Last line without trailing newline: prepend `\n` and strip trailing `\n`
                            let insert_text = format!("\n{}", normalized.trim_end_matches('\n'));
                            Change::insert(len, insert_text)
                        }
                    } else {
                        target_lines.push(l + line_shift);
                        line_shift += pasted_line_count;
                        let pos = buf.rope.line_to_char(l);
                        Change::insert(pos, normalized.clone())
                    }
                })
                .collect();
            self.apply_tx(Transaction::from_changes(changes), "paste", Assoc::Before);
            // Neovim places cursor on first non-blank of the first pasted line
            let buf = self.active_mut();
            let mut updated = Vec::with_capacity(target_lines.len());
            for line_idx in target_lines {
                let pos = motion::line_first_non_blank(&buf.rope, line_idx);
                updated.push(Cursor::point(pos));
            }
            if !updated.is_empty() {
                let primary_idx = buf.cursors.primary_index().min(updated.len() - 1);
                buf.cursors = CursorSet::from_cursors(updated, primary_idx);
            }
        } else {
            let repeated = content.text.repeat(count);
            let paste_chars = repeated.chars().count();
            let mut char_shift = 0usize;
            let mut target_positions = Vec::new();
            let changes: Vec<Change> = buf
                .cursors
                .cursors()
                .iter()
                .map(|c| {
                    let pos = if after {
                        motion::move_right(&buf.rope, c.head, 1, true)
                    } else {
                        c.head.min(len)
                    };
                    // Neovim charwise paste lands on the last pasted character
                    let end_pos = pos + char_shift + paste_chars.saturating_sub(1);
                    target_positions.push(end_pos);
                    char_shift += paste_chars;
                    Change::insert(pos, repeated.clone())
                })
                .collect();
            self.apply_tx(Transaction::from_changes(changes), "paste", Assoc::After);
            let buf = self.active_mut();
            let new_len = buf.rope.len_chars();
            let updated: Vec<Cursor> = target_positions
                .into_iter()
                .map(|p| Cursor::point(p.min(new_len.saturating_sub(1))))
                .collect();
            if !updated.is_empty() {
                let primary_idx = buf.cursors.primary_index().min(updated.len() - 1);
                buf.cursors = CursorSet::from_cursors(updated, primary_idx);
            }
        }
    }

    pub(crate) fn record_join_dot_repeat(&mut self, count: usize, add_spaces: bool) {
        if self.recording_edit {
            return;
        }
        let mut keys = Vec::new();
        if count > 1 {
            for ch in count.to_string().chars() {
                keys.push(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
            }
        }
        if !add_spaces {
            keys.push(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE));
        }
        keys.push(KeyEvent::new(KeyCode::Char('J'), KeyModifiers::SHIFT));
        self.last_edit_keys = keys;
    }

    /// Computes the index of the last real line in a buffer (ignoring any empty phantom
    /// line after a trailing `\n`).
    pub(crate) fn last_real_line(rope: &ropey::Rope) -> usize {
        let len = rope.len_chars();
        if len > 0 && rope.char(len - 1) == '\n' {
            rope.len_lines().saturating_sub(2)
        } else {
            rope.len_lines().saturating_sub(1)
        }
    }

    /// Builds a single atomic join change for lines `start_line..=end_line` (inclusive)
    /// returning `(change, cursor_offset_within_joined_text)`.
    pub(crate) fn build_line_range_join(
        rope: &ropey::Rope,
        start_line: usize,
        end_line: usize,
        add_spaces: bool,
    ) -> Option<(Change, usize)> {
        if start_line >= end_line {
            return None;
        }
        let range_start = rope.line_to_char(start_line);
        let range_end = motion::line_last_char(rope, end_line, true);

        let first_line_end = motion::line_last_char(rope, start_line, true);
        let mut joined = rope.slice(range_start..first_line_end).to_string();
        let mut last_join_offset = joined.chars().count();

        for line_idx in (start_line + 1)..=end_line {
            let l_start = rope.line_to_char(line_idx);
            let l_end = motion::line_last_char(rope, line_idx, true);
            let raw_next = rope.slice(l_start..l_end).to_string();

            if !add_spaces {
                last_join_offset = joined.chars().count();
                joined.push_str(&raw_next);
            } else {
                let trimmed_next = raw_next.trim_start_matches([' ', '\t']);
                let left_empty = joined.is_empty();
                let left_ends_ws = joined.ends_with([' ', '\t']);
                let right_empty = trimmed_next.is_empty();
                let right_starts_rparen = trimmed_next.starts_with(')');

                last_join_offset = joined.chars().count();
                if !left_empty && !right_empty && !left_ends_ws && !right_starts_rparen {
                    joined.push(' ');
                }
                joined.push_str(trimmed_next);
            }
        }

        Some((
            Change::new(range_start, range_end, joined),
            last_join_offset,
        ))
    }

    pub(crate) fn join_lines(&mut self, count: usize, add_spaces: bool) {
        let joins = count.saturating_sub(1).max(1);
        let buf = self.active();
        let last_real = Self::last_real_line(&buf.rope);

        // Deduplicate overlapping line ranges across cursors (sorted ascending)
        let mut ranges: Vec<(usize, usize)> = buf
            .cursors
            .cursors()
            .iter()
            .filter_map(|c| {
                let start = buf.rope.char_to_line(c.head.min(buf.rope.len_chars()));
                let end = (start + joins).min(last_real);
                (start < end).then_some((start, end))
            })
            .collect();
        ranges.sort_by_key(|r| r.0);
        let mut merged: Vec<(usize, usize)> = Vec::new();
        for (s, e) in ranges {
            if let Some(prev) = merged.last_mut()
                && s <= prev.1
            {
                prev.1 = prev.1.max(e);
            } else {
                merged.push((s, e));
            }
        }

        let mut changes = Vec::new();
        let mut target_positions = Vec::new();
        let mut shift: isize = 0;

        for (start, end) in merged {
            if let Some((chg, join_off)) =
                Self::build_line_range_join(&buf.rope, start, end, add_spaces)
            {
                let old_len = (chg.to - chg.from) as isize;
                let new_len = chg.insert_char_len() as isize;
                let base_pos = (chg.from as isize + shift).max(0) as usize;
                target_positions.push(base_pos + join_off);
                shift += new_len - old_len;
                changes.push(chg);
            }
        }

        if changes.is_empty() {
            return;
        }
        let label = if add_spaces {
            "join lines"
        } else {
            "join lines (gJ)"
        };
        self.apply_tx(Transaction::from_changes(changes), label, Assoc::Before);

        let buf = self.active_mut();
        let len = buf.rope.len_chars();
        let updated: Vec<Cursor> = target_positions
            .into_iter()
            .map(|p| {
                let clamped = p.min(len.saturating_sub(1));
                let l = buf.rope.char_to_line(clamped);
                let line_max = motion::line_last_char(&buf.rope, l, false);
                Cursor::point(clamped.min(line_max))
            })
            .collect();
        if !updated.is_empty() {
            let primary_idx = buf.cursors.primary_index().min(updated.len() - 1);
            buf.cursors = CursorSet::from_cursors(updated, primary_idx);
        }
    }

    pub(crate) fn visual_join_lines(&mut self, add_spaces: bool) {
        let buf = self.active();
        let last_real = Self::last_real_line(&buf.rope);
        let len = buf.rope.len_chars();

        let mut ranges: Vec<(usize, usize)> = buf
            .cursors
            .cursors()
            .iter()
            .filter_map(|c| {
                let (s_ch, e_ch) = c.range();
                let start = buf.rope.char_to_line(s_ch.min(len));
                let mut end = buf.rope.char_to_line(e_ch.min(len)).min(last_real);
                if end == start {
                    end = (start + 1).min(last_real);
                }
                (start < end).then_some((start, end))
            })
            .collect();
        ranges.sort_by_key(|r| r.0);
        let mut merged: Vec<(usize, usize)> = Vec::new();
        for (s, e) in ranges {
            if let Some(prev) = merged.last_mut()
                && s <= prev.1
            {
                prev.1 = prev.1.max(e);
            } else {
                merged.push((s, e));
            }
        }

        let mut changes = Vec::new();
        let mut target_positions = Vec::new();
        let mut shift: isize = 0;

        for (start, end) in merged {
            if let Some((chg, join_off)) =
                Self::build_line_range_join(&buf.rope, start, end, add_spaces)
            {
                let old_len = (chg.to - chg.from) as isize;
                let new_len = chg.insert_char_len() as isize;
                let base_pos = (chg.from as isize + shift).max(0) as usize;
                target_positions.push(base_pos + join_off);
                shift += new_len - old_len;
                changes.push(chg);
            }
        }

        self.mode = Mode::Normal;
        if changes.is_empty() {
            for c in self.active_mut().cursors.cursors_mut() {
                c.anchor = c.head;
            }
            return;
        }
        let label = if add_spaces {
            "visual join lines"
        } else {
            "visual join lines (gJ)"
        };
        self.apply_tx(Transaction::from_changes(changes), label, Assoc::Before);

        let buf = self.active_mut();
        let len = buf.rope.len_chars();
        let updated: Vec<Cursor> = target_positions
            .into_iter()
            .map(|p| {
                let clamped = p.min(len.saturating_sub(1));
                let l = buf.rope.char_to_line(clamped);
                let line_max = motion::line_last_char(&buf.rope, l, false);
                Cursor::point(clamped.min(line_max))
            })
            .collect();
        if !updated.is_empty() {
            let primary_idx = buf.cursors.primary_index().min(updated.len() - 1);
            buf.cursors = CursorSet::from_cursors(updated, primary_idx);
        }
    }
}
