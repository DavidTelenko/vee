use super::*;

impl Editor {
    /// Simultaneous Multicursor `<C-n>` / `]s` / `[s`: selects word under primary cursor & adds next/prev occurrence.
    pub fn multicursor_add_next_occurrence(&mut self) {
        self.multicursor_add_occurrence(true);
    }

    pub fn multicursor_add_occurrence(&mut self, forward: bool) {
        let buf = self.active();
        let primary = *buf.cursors.primary();
        let (start, end) = if !primary.is_collapsed() {
            let (s, e) = primary.range();
            (s, (e + 1).min(buf.rope.len_chars()))
        } else if let Some(r) = motion::word_range_at(&buf.rope, primary.head, false) {
            r
        } else {
            return;
        };
        let needle = buf.rope.slice(start..end).to_string();
        let matches = motion::find_all_occurrences(&buf.rope, &needle);
        if matches.is_empty() {
            return;
        }
        let existing_starts: Vec<usize> =
            buf.cursors.cursors().iter().map(|c| c.range().0).collect();
        let next = if forward {
            matches
                .iter()
                .find(|&&(ms, _)| ms > start && !existing_starts.contains(&ms))
                .or_else(|| {
                    matches
                        .iter()
                        .find(|&&(ms, _)| !existing_starts.contains(&ms))
                })
        } else {
            matches
                .iter()
                .rev()
                .find(|&&(ms, _)| ms < start && !existing_starts.contains(&ms))
                .or_else(|| {
                    matches
                        .iter()
                        .rev()
                        .find(|&&(ms, _)| !existing_starts.contains(&ms))
                })
        };

        if let Some(&(ns, ne)) = next {
            let new_cursor = if !primary.is_collapsed() && ne > ns {
                Cursor::selection(ns, ne - 1)
            } else {
                Cursor::point(ns)
            };
            self.active_mut().cursors.add_cursor(new_cursor);
            self.status_message = format!("{} cursors active", self.active().cursors.len());
        }
    }

    /// `]n` / `[n` (multicursor.nvim `matchSkipCursor`): moves the primary cursor to the next/prev match without keeping the old one.
    pub fn multicursor_skip_occurrence(&mut self, forward: bool) {
        let buf = self.active();
        let primary = *buf.cursors.primary();
        let (start, end) = if !primary.is_collapsed() {
            let (s, e) = primary.range();
            (s, (e + 1).min(buf.rope.len_chars()))
        } else if let Some(r) = motion::word_range_at(&buf.rope, primary.head, false) {
            r
        } else {
            return;
        };
        let needle = buf.rope.slice(start..end).to_string();
        let matches = motion::find_all_occurrences(&buf.rope, &needle);
        if matches.len() <= 1 {
            return;
        }
        let next = if forward {
            matches
                .iter()
                .find(|&&(ms, _)| ms > start)
                .or_else(|| matches.first())
        } else {
            matches
                .iter()
                .rev()
                .find(|&&(ms, _)| ms < start)
                .or_else(|| matches.last())
        };
        if let Some(&(ns, ne)) = next {
            let p = self.active_mut().cursors.primary_mut();
            if !primary.is_collapsed() && ne > ns {
                p.anchor = ns;
                p.head = ne - 1;
            } else {
                p.anchor = ns;
                p.head = ns;
            }
            p.sticky_col = None;
            let pref = *self.active().cursors.primary();
            self.active_mut().cursors.normalize(pref);
        }
    }

    /// `gA` (multicursor.nvim `matchAllAddCursors`): adds cursors at ALL occurrences of word/selection.
    pub fn multicursor_add_all_occurrences(&mut self) {
        let buf = self.active();
        let primary = *buf.cursors.primary();
        let (start, end) = if !primary.is_collapsed() {
            let (s, e) = primary.range();
            (s, (e + 1).min(buf.rope.len_chars()))
        } else if let Some(r) = motion::word_range_at(&buf.rope, primary.head, false) {
            r
        } else {
            return;
        };
        let needle = buf.rope.slice(start..end).to_string();
        let matches = motion::find_all_occurrences(&buf.rope, &needle);
        if matches.is_empty() {
            return;
        }
        let cursors: Vec<Cursor> = matches
            .iter()
            .map(|&(ms, me)| {
                if !primary.is_collapsed() && me > ms {
                    Cursor::selection(ms, me - 1)
                } else {
                    Cursor::point(ms)
                }
            })
            .collect();
        self.active_mut().cursors = CursorSet::from_cursors(cursors, 0);
        self.status_message = format!("{} cursors active", self.active().cursors.len());
    }

    /// Simultaneous Multicursor vertical add (`<C-Down>` / `<C-Up>` or `<M-j>` / `<M-k>`).
    pub fn multicursor_add_vertical(&mut self, delta: isize) {
        let buf = self.active();
        let (line, col) = buf.cursor_line_col(buf.cursors.primary().head);
        let target_line =
            (line as isize + delta).clamp(0, buf.line_count().saturating_sub(1) as isize) as usize;
        if target_line == line {
            return;
        }
        let start = motion::line_start_char(&buf.rope, target_line);
        let end = motion::line_last_char(&buf.rope, target_line, false);
        let pos = (start + col).min(end);
        self.active_mut().cursors.add_cursor(Cursor::point(pos));
        self.status_message = format!("{} cursors active", self.active().cursors.len());
    }

    /// Visual `M` (`multicursor.nvim` `matchCursors`): prompts for a regex pattern and creates
    /// a multicursor on every match within the current visual selection(s).
    pub fn start_multicursor_match(&mut self) {
        let Some(visual_kind) = VisualKind::from_mode(self.mode) else {
            return;
        };
        self.cmd_clear_input();
        self.incsearch_matches.clear();
        self.mode = Mode::Command(CmdKind::MulticursorMatch { visual_kind });
    }

    pub(super) fn update_multicursor_match_preview(&mut self, visual_kind: VisualKind) {
        self.incsearch_matches.clear();
        if self.cmd_input.is_empty() {
            return;
        }
        let ranges = self.visual_selection_ranges(visual_kind);
        let opts = self.search_options();
        let len = self.active().rope.len_chars();
        if let Ok(matches) =
            motion::search_rope_in_ranges(&self.active().rope, &ranges, &self.cmd_input, opts)
        {
            self.incsearch_matches = matches
                .into_iter()
                .map(|(s, e)| if e > s { (s, e) } else { (s, (s + 1).min(len)) })
                .collect();
        }
    }

    pub(super) fn execute_multicursor_match(&mut self, pattern: &str, visual_kind: VisualKind) {
        if pattern.is_empty() {
            self.mode = visual_kind.to_mode();
            return;
        }
        let ranges = self.visual_selection_ranges(visual_kind);
        let opts = self.search_options();
        let matches =
            match motion::search_rope_in_ranges(&self.active().rope, &ranges, pattern, opts) {
                Ok(m) => m,
                Err(e) => {
                    self.status_message = format!("Invalid regex: {e}");
                    self.mode = visual_kind.to_mode();
                    return;
                }
            };
        if matches.is_empty() {
            self.status_message = format!("No matches for: {pattern}");
            self.mode = visual_kind.to_mode();
            return;
        }
        let len = self.active().rope.len_chars();
        let cursors: Vec<Cursor> = matches
            .into_iter()
            .map(|(ms, me)| {
                if me > ms {
                    Cursor::selection(ms, me - 1)
                } else {
                    Cursor::point(ms.min(len))
                }
            })
            .collect();
        self.active_mut().cursors = CursorSet::from_cursors(cursors, 0);
        self.mode = Mode::Visual;
        self.status_message = format!("{} cursors active", self.active().cursors.len());
    }

    /// Visual `ga` (multicursor.nvim `addCursorOperator`): places a cursor on every line
    /// spanned by the visual selection and exits to Normal mode with all cursors active.
    pub fn multicursor_add_for_visual_selection(&mut self) {
        let buf = self.active();
        let (s, e) = buf.cursors.primary().range();
        let len = buf.rope.len_chars();
        let start_line = buf.rope.char_to_line(s.min(len));
        let end_line = buf.rope.char_to_line(e.min(len));
        let start_col = s.saturating_sub(buf.rope.line_to_char(start_line));
        let is_vline = self.mode == Mode::VisualLine;

        let mut cursors = Vec::new();
        for line in start_line..=end_line {
            let ls = motion::line_start_char(&buf.rope, line);
            let le = motion::line_last_char(&buf.rope, line, false);
            let pos = if is_vline {
                motion::line_first_non_blank(&buf.rope, line)
            } else {
                (ls + start_col).min(le)
            };
            cursors.push(Cursor::point(pos));
        }
        if !cursors.is_empty() {
            self.active_mut().cursors = CursorSet::from_cursors(cursors, 0);
            self.mode = Mode::Normal;
            self.status_message = format!("{} cursors active", self.active().cursors.len());
        }
    }

    /// Visual `I` / `A` (`mc.insertVisual` / `mc.appendVisual`): enters Insert mode at the
    /// start or end of each visual selection (or each selected line in VisualLine mode).
    pub fn multicursor_visual_insert(&mut self, append: bool) {
        let is_vline = self.mode == Mode::VisualLine;
        let cursors: Vec<Cursor> = {
            let buf = self.active();
            let len = buf.rope.len_chars();
            if is_vline && !buf.cursors.is_multi() {
                let (s, e) = buf.cursors.primary().range();
                let start_line = buf.rope.char_to_line(s.min(len));
                let end_line = buf.rope.char_to_line(e.min(len));
                (start_line..=end_line)
                    .map(|line| {
                        let pos = if append {
                            motion::line_last_char(&buf.rope, line, true)
                        } else {
                            motion::line_first_non_blank(&buf.rope, line)
                        };
                        Cursor::point(pos)
                    })
                    .collect()
            } else {
                buf.cursors
                    .cursors()
                    .iter()
                    .map(|c| {
                        let (s, e) = c.range();
                        let pos = if append { (e + 1).min(len) } else { s.min(len) };
                        Cursor::point(pos)
                    })
                    .collect()
            }
        };
        if !cursors.is_empty() {
            self.active_mut().cursors = CursorSet::from_cursors(cursors, 0);
            self.active_mut().begin_undo_group();
            self.mode = Mode::Insert;
            self.start_edit_recording(KeyEvent::new(
                KeyCode::Char(if append { 'A' } else { 'I' }),
                KeyModifiers::SHIFT,
            ));
        }
    }

    /// `gV` (`mc.restoreCursors`): restores the last cleared multicursor set for this buffer.
    pub fn multicursor_restore(&mut self) {
        if let Some((bid, saved)) = self.saved_multicursors.clone()
            && bid == self.active_buffer
        {
            let max_pos = self.active().rope.len_chars();
            let mut restored = saved;
            restored.clamp_all(max_pos);
            self.active_mut().cursors = restored;
            self.mode = Mode::Normal;
            self.status_message = format!("Restored {} cursors", self.active().cursors.len());
        }
    }

    /// `<Left>` / `<Right>` in multicursor layer (`mc.prevCursor` / `mc.nextCursor`).
    pub fn multicursor_cycle_primary(&mut self, delta: isize) {
        let len = self.active().cursors.len();
        if len <= 1 {
            return;
        }
        let cur = self.active().cursors.primary_index();
        let next = (cur as isize + delta).rem_euclid(len as isize) as usize;
        let all = self.active().cursors.cursors().to_vec();
        self.active_mut().cursors = CursorSet::from_cursors(all, next);
    }

    /// `<leader>a` in multicursor layer (`mc.alignCursors`): pads spaces so all cursors
    /// align to the rightmost cursor column.
    pub fn multicursor_align(&mut self) {
        if !self.active().cursors.is_multi() {
            return;
        }
        let changes: Vec<Change> = {
            let buf = self.active();
            let cols: Vec<(usize, usize)> = buf
                .cursors
                .cursors()
                .iter()
                .map(|c| {
                    let (_, col) = buf.cursor_line_col(c.head);
                    (c.head, col)
                })
                .collect();
            let max_col = cols.iter().map(|&(_, col)| col).max().unwrap_or(0);
            cols.into_iter()
                .filter_map(|(pos, col)| {
                    if col < max_col {
                        Some(Change::insert(pos, " ".repeat(max_col - col)))
                    } else {
                        None
                    }
                })
                .collect()
        };
        if !changes.is_empty() {
            self.apply_tx(
                Transaction::from_changes(changes),
                "align cursors",
                Assoc::After,
            );
        }
    }

    /// Vim / `multicursor.nvim` number increment/decrement (`<C-a>`, `<C-x>`, `g<C-a>`, `g<C-x>`).
    /// When `sequential` is true (`g<C-a>` / `g<C-x>`), each matched cursor/line increments by
    /// `step * 1`, `step * 2`, `step * 3`, ... in document order.
    pub(super) fn increment_numbers(&mut self, direction: i128, sequential: bool) {
        let count = self.take_count() as i128;
        let step = count * direction;
        let is_visual = matches!(
            self.mode,
            Mode::Visual | Mode::VisualLine | Mode::VisualBlock
        );
        let visual_mode = self.mode;

        let mut changes: Vec<Change> = Vec::new();
        let mut cursor_targets: Vec<(usize, usize)> = Vec::new();
        let mut last_end: usize = 0;
        let mut inc = step;

        {
            let buf = self.active();
            let rope = &buf.rope;
            let len = rope.len_chars();
            let cursors = buf.cursors.cursors();

            if is_visual {
                for c in cursors {
                    let (s, e) = c.range();
                    let s = s.min(len);
                    let e = e.min(len);
                    let (sl, sc) = buf.cursor_line_col(s);
                    let (el, ec) = buf.cursor_line_col(e);
                    let (min_col, max_col) = (sc.min(ec), sc.max(ec));
                    for line in sl..=el {
                        let (start_col, end_col) = match visual_mode {
                            Mode::VisualLine => (0, None),
                            Mode::VisualBlock => (min_col, Some(max_col + 1)),
                            Mode::Visual => {
                                let st = if line == sl { sc } else { 0 };
                                let en = if line == el { Some(ec + 1) } else { None };
                                (st, en)
                            }
                            _ => (0, None),
                        };
                        let delta = if sequential { inc } else { step };
                        if let Some((from, to, formatted)) =
                            find_and_increment_number(rope, line, start_col, end_col, delta)
                        {
                            if from >= last_end {
                                last_end = to;
                                changes.push(Change::new(from, to, formatted));
                                inc += step;
                            }
                        }
                    }
                }
            } else {
                for (ci, c) in cursors.iter().enumerate() {
                    let (line, col) = buf.cursor_line_col(c.head);
                    let delta = if sequential { inc } else { step };
                    if let Some((from, to, formatted)) =
                        find_and_increment_number(rope, line, col, None, delta)
                    {
                        if from >= last_end {
                            last_end = to;
                            let change_idx = changes.len();
                            changes.push(Change::new(from, to, formatted));
                            cursor_targets.push((ci, change_idx));
                            inc += step;
                        }
                    }
                }
            }
        }

        if is_visual {
            self.mode = Mode::Normal;
            self.active_mut().cursors.collapse_selections();
        }

        if changes.is_empty() {
            return;
        }

        let mut new_end_positions: Vec<usize> = Vec::with_capacity(changes.len());
        let mut offset_delta: isize = 0;
        for ch in &changes {
            let new_start = (ch.from as isize + offset_delta) as usize;
            let ins_len = ch.insert_char_len();
            let old_len = ch.to - ch.from;
            new_end_positions.push(new_start + ins_len.saturating_sub(1));
            offset_delta += ins_len as isize - old_len as isize;
        }

        let label = match (direction > 0, sequential) {
            (true, true) => "sequence increment",
            (false, true) => "sequence decrement",
            (true, false) => "increment",
            (false, false) => "decrement",
        };
        self.apply_tx(Transaction::from_changes(changes), label, Assoc::Before);

        if !is_visual {
            let cursors = self.active_mut().cursors.cursors_mut();
            for (ci, change_idx) in cursor_targets {
                if let Some(c) = cursors.get_mut(ci) {
                    let pos = new_end_positions[change_idx];
                    c.head = pos;
                    c.anchor = pos;
                    c.sticky_col = None;
                }
            }
        }
    }
}

/// Locates the first signed decimal (or `0x`/`0X` hex) integer at or after `start_col`
/// (up to optional `end_col`) on `line` and returns `(from_char, to_char, incremented_text)`.
pub(super) fn find_and_increment_number(
    rope: &ropey::Rope,
    line: usize,
    start_col: usize,
    end_col: Option<usize>,
    delta: i128,
) -> Option<(usize, usize, String)> {
    if line >= rope.len_lines() {
        return None;
    }
    let line_start = rope.line_to_char(line);
    let chars: Vec<char> = rope
        .line(line)
        .chars()
        .take_while(|&c| c != '\n' && c != '\r')
        .collect();
    let limit = end_col.unwrap_or(chars.len()).min(chars.len());
    if start_col >= limit {
        return None;
    }

    // Find the first digit at or after `start_col` (within `limit`)
    let mut digit_pos = start_col;
    if chars[digit_pos] == '-' && digit_pos + 1 < limit && chars[digit_pos + 1].is_ascii_digit() {
        digit_pos += 1;
    } else if !chars[digit_pos].is_ascii_digit() {
        while digit_pos < limit && !chars[digit_pos].is_ascii_digit() {
            digit_pos += 1;
        }
        if digit_pos >= limit {
            return None;
        }
    }

    // Check for `0x` / `0X` hex literal
    let mut num_start = digit_pos;
    if num_start > 0 && chars[num_start - 1].is_ascii_digit() {
        while num_start > 0 && chars[num_start - 1].is_ascii_digit() {
            num_start -= 1;
        }
    }
    if num_start + 2 < chars.len()
        && chars[num_start] == '0'
        && matches!(chars[num_start + 1], 'x' | 'X')
        && chars[num_start + 2].is_ascii_hexdigit()
    {
        let prefix = chars[num_start + 1];
        let hex_start = num_start + 2;
        let mut hex_end = hex_start;
        while hex_end < chars.len() && chars[hex_end].is_ascii_hexdigit() {
            hex_end += 1;
        }
        let hex_str: String = chars[hex_start..hex_end].iter().collect();
        if let Ok(val) = i128::from_str_radix(&hex_str, 16) {
            let new_val = (val + delta).max(0) as u128;
            let width = hex_end - hex_start;
            let formatted = if prefix == 'X' {
                format!("0X{new_val:0width$X}")
            } else {
                format!("0x{new_val:0width$x}")
            };
            return Some((line_start + num_start, line_start + hex_end, formatted));
        }
    }

    // Decimal (possibly signed with leading `-`)
    let mut dec_end = digit_pos;
    while dec_end < chars.len() && chars[dec_end].is_ascii_digit() {
        dec_end += 1;
    }
    let has_minus = num_start > 0
        && chars[num_start - 1] == '-'
        && (num_start == 1 || !chars[num_start - 2].is_ascii_alphanumeric());
    let full_start = if has_minus { num_start - 1 } else { num_start };
    let digits_str: String = chars[num_start..dec_end].iter().collect();
    let full_str: String = chars[full_start..dec_end].iter().collect();
    let val: i128 = full_str.parse().ok()?;
    let new_val = val.saturating_add(delta);

    let zero_pad = digits_str.len() > 1 && digits_str.starts_with('0');
    let formatted = if zero_pad {
        let width = digits_str.len();
        if new_val < 0 {
            format!("-{:0width$}", new_val.unsigned_abs())
        } else {
            format!("{new_val:0width$}")
        }
    } else {
        new_val.to_string()
    };

    Some((line_start + full_start, line_start + dec_end, formatted))
}
