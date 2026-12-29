use super::*;

impl Editor {
    pub(crate) fn handle_operator_motion(
        &mut self,
        op: Operator,
        op_count: Option<usize>,
        key: KeyEvent,
    ) {
        // Support counts typed after the operator (e.g. `d2w`, `y3j`, `2d3w` -> 6dw)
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

        let motion_count = self.count.take();
        let has_explicit_count = op_count.is_some() || motion_count.is_some();
        let count = op_count
            .unwrap_or(1)
            .max(1)
            .saturating_mul(motion_count.unwrap_or(1).max(1));
        match key.code {
            // Built-in `nvim-surround` triggers (`ys`, `yS`, `ds`, `cs`, `cS`)
            KeyCode::Char('s')
                if self.config.surround.enabled
                    && matches!(op, Operator::Yank | Operator::Delete | Operator::Change) =>
            {
                match op {
                    Operator::Yank => {
                        self.pending = Pending::SurroundAddMotion { linewise: false };
                    }
                    Operator::Delete => {
                        self.pending = Pending::SurroundDelete;
                    }
                    Operator::Change => {
                        self.pending = Pending::SurroundChangeTarget { linewise: false };
                    }
                    Operator::Indent
                    | Operator::Outdent
                    | Operator::AutoIndent
                    | Operator::Comment
                    | Operator::Case(_) => unreachable!(),
                }
                return;
            }
            KeyCode::Char('S')
                if self.config.surround.enabled
                    && matches!(op, Operator::Yank | Operator::Change) =>
            {
                match op {
                    Operator::Yank => {
                        self.pending = Pending::SurroundAddMotion { linewise: true };
                    }
                    Operator::Change => {
                        self.pending = Pending::SurroundChangeTarget { linewise: true };
                    }
                    Operator::Delete
                    | Operator::Indent
                    | Operator::Outdent
                    | Operator::AutoIndent
                    | Operator::Comment
                    | Operator::Case(_) => {
                        unreachable!()
                    }
                }
                return;
            }
            KeyCode::Char('i') => {
                self.pending = Pending::OperatorTextObj(op, true);
                return;
            }
            KeyCode::Char('a') => {
                self.pending = Pending::OperatorTextObj(op, false);
                return;
            }
            KeyCode::Char('g') => {
                if has_explicit_count {
                    self.count = Some(count);
                }
                self.pending = Pending::OperatorG(op);
                return;
            }
            KeyCode::Char('f') => {
                if has_explicit_count {
                    self.count = Some(count);
                }
                self.pending = Pending::OperatorFindChar {
                    op,
                    forward: true,
                    till: false,
                };
                return;
            }
            KeyCode::Char('F') => {
                if has_explicit_count {
                    self.count = Some(count);
                }
                self.pending = Pending::OperatorFindChar {
                    op,
                    forward: false,
                    till: false,
                };
                return;
            }
            KeyCode::Char('t') => {
                if has_explicit_count {
                    self.count = Some(count);
                }
                self.pending = Pending::OperatorFindChar {
                    op,
                    forward: true,
                    till: true,
                };
                return;
            }
            KeyCode::Char('T') => {
                if has_explicit_count {
                    self.count = Some(count);
                }
                self.pending = Pending::OperatorFindChar {
                    op,
                    forward: false,
                    till: true,
                };
                return;
            }
            KeyCode::Char('d') if op == Operator::Delete => {
                self.pending = Pending::None;
                self.apply_linewise_operator(Operator::Delete, count);
                return;
            }
            KeyCode::Char('c') if op == Operator::Change => {
                self.pending = Pending::None;
                self.apply_linewise_operator(Operator::Change, count);
                return;
            }
            KeyCode::Char('c') if op == Operator::Comment => {
                self.pending = Pending::None;
                self.apply_linewise_operator(Operator::Comment, count);
                return;
            }
            KeyCode::Char('y') if op == Operator::Yank => {
                self.pending = Pending::None;
                self.apply_linewise_operator(Operator::Yank, count);
                return;
            }
            KeyCode::Char('>') if op == Operator::Indent => {
                self.pending = Pending::None;
                self.apply_linewise_operator(Operator::Indent, count);
                return;
            }
            KeyCode::Char('<') if op == Operator::Outdent => {
                self.pending = Pending::None;
                self.apply_linewise_operator(Operator::Outdent, count);
                return;
            }
            KeyCode::Char('=') if op == Operator::AutoIndent => {
                self.pending = Pending::None;
                self.apply_linewise_operator(Operator::AutoIndent, count);
                return;
            }
            KeyCode::Char('u') if op == Operator::Case(motion::CaseOp::Lower) => {
                self.pending = Pending::None;
                self.apply_linewise_operator(op, count);
                return;
            }
            KeyCode::Char('U') if op == Operator::Case(motion::CaseOp::Upper) => {
                self.pending = Pending::None;
                self.apply_linewise_operator(op, count);
                return;
            }
            KeyCode::Char('~') if op == Operator::Case(motion::CaseOp::Toggle) => {
                self.pending = Pending::None;
                self.apply_linewise_operator(op, count);
                return;
            }
            // Linewise vertical motions: j, k, G, _, {, }
            KeyCode::Char('j') | KeyCode::Down => {
                self.pending = Pending::None;
                self.apply_linewise_operator(op, count + 1);
                return;
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.pending = Pending::None;
                let buf = self.active();
                let total_lines = buf.rope.len_lines();
                let len = buf.rope.len_chars();
                let line_ranges: Vec<(usize, usize)> = buf
                    .cursors
                    .cursors()
                    .iter()
                    .map(|c| {
                        let cur = buf.rope.char_to_line(c.head.min(len));
                        let sl = motion::step_visible_lines_up(&buf.folded_ranges, cur, count);
                        buf.expand_line_range_for_folds(sl, cur.min(total_lines.saturating_sub(1)))
                    })
                    .collect();
                self.apply_linewise_line_ranges(op, line_ranges);
                return;
            }
            KeyCode::Tab => self.buffer_next(),
            KeyCode::Char('G') => {
                self.pending = Pending::None;
                let buf = self.active();
                let last_line = buf.rope.len_lines().saturating_sub(1);
                let target = if has_explicit_count {
                    count.saturating_sub(1).min(last_line)
                } else {
                    last_line
                };
                let len = buf.rope.len_chars();
                let line_ranges: Vec<(usize, usize)> = buf
                    .cursors
                    .cursors()
                    .iter()
                    .map(|c| {
                        let cur = buf.rope.char_to_line(c.head.min(len));
                        (cur.min(target), cur.max(target))
                    })
                    .collect();
                self.apply_linewise_line_ranges(op, line_ranges);
                return;
            }
            KeyCode::Char('_') => {
                self.pending = Pending::None;
                self.apply_linewise_operator(op, count);
                return;
            }
            _ => {
                self.pending = Pending::None;
            }
        }

        let buf = self.active();
        let len = buf.rope.len_chars();
        let is_change = op == Operator::Change;
        let mut ranges = Vec::new();
        for c in buf.cursors.cursors() {
            let start = c.head.min(len);
            let (rs, re) = match key.code {
                KeyCode::Char('h') | KeyCode::Left => {
                    let target = motion::move_left(&buf.rope, start, count);
                    (target, start)
                }
                KeyCode::Char('l') | KeyCode::Right => {
                    let l = buf.rope.char_to_line(start);
                    let eol = motion::line_last_char(&buf.rope, l, true);
                    (start, (start + count).min(eol))
                }
                KeyCode::Char('w') => {
                    let end = if self.config.spider.enabled {
                        motion::spider_operator_w_end(
                            &buf.rope,
                            start,
                            count,
                            is_change,
                            self.config.spider.to_options(),
                        )
                    } else {
                        motion::move_word_forward_operator(
                            &buf.rope, start, count, false, is_change,
                        )
                    };
                    (start, end)
                }
                KeyCode::Char('W') => {
                    let end = motion::move_word_forward_operator(
                        &buf.rope, start, count, true, is_change,
                    );
                    (start, end)
                }
                KeyCode::Char('e') => {
                    let end = if self.config.spider.enabled {
                        (motion::spider_move_e(
                            &buf.rope,
                            start,
                            count,
                            self.config.spider.to_options(),
                        ) + 1)
                            .min(len)
                    } else {
                        (motion::move_word_end(&buf.rope, start, count, false) + 1).min(len)
                    };
                    (start, end)
                }
                KeyCode::Char('E') => {
                    let end = (motion::move_word_end(&buf.rope, start, count, true) + 1).min(len);
                    (start, end)
                }
                KeyCode::Char('b') => {
                    let target = if self.config.spider.enabled {
                        motion::spider_move_b(
                            &buf.rope,
                            start,
                            count,
                            self.config.spider.to_options(),
                        )
                    } else {
                        motion::move_word_backward(&buf.rope, start, count, false)
                    };
                    (target, start)
                }
                KeyCode::Char('B') => {
                    let target = motion::move_word_backward(&buf.rope, start, count, true);
                    (target, start)
                }
                KeyCode::Char('L') | KeyCode::Char('$') => {
                    let l = buf.rope.char_to_line(start);
                    let eol = motion::line_last_char(&buf.rope, l, true);
                    (start, eol)
                }
                KeyCode::Char('H') | KeyCode::Char('^') => {
                    let l = buf.rope.char_to_line(start);
                    let target = motion::line_first_non_blank(&buf.rope, l);
                    if start <= target {
                        (start, target)
                    } else {
                        (target, start)
                    }
                }
                KeyCode::Char('0') => {
                    let l = buf.rope.char_to_line(start);
                    let target = motion::line_start_char(&buf.rope, l);
                    (target, start)
                }
                KeyCode::Char('{') => {
                    let target = motion::move_paragraph(&buf.rope, start, false, count);
                    (target, start)
                }
                KeyCode::Char('}') => {
                    let target = motion::move_paragraph(&buf.rope, start, true, count);
                    (start, target)
                }
                KeyCode::Char('%') => match self.match_bracket_in_active_buffer(start) {
                    Some(p) if p >= start => (start, (p + 1).min(len)),
                    Some(p) => (p, (start + 1).min(len)),
                    None => (start, start),
                },
                _ => (start, start),
            };
            if rs < re {
                ranges.push((rs, re));
            }
        }
        self.apply_operator_ranges(op, ranges, false);
    }

    pub(crate) fn handle_operator_g_motion(&mut self, op: Operator, key: KeyEvent) {
        let count = self.take_count();
        let buf = self.active();
        let len = buf.rope.len_chars();
        match key.code {
            KeyCode::Char('g') => {
                let last_line = buf.rope.len_lines().saturating_sub(1);
                let target = count.saturating_sub(1).min(last_line);
                let line_ranges: Vec<(usize, usize)> = buf
                    .cursors
                    .cursors()
                    .iter()
                    .map(|c| {
                        let cur = buf.rope.char_to_line(c.head.min(len));
                        (cur.min(target), cur.max(target))
                    })
                    .collect();
                self.apply_linewise_line_ranges(op, line_ranges);
            }
            KeyCode::Char('e') => {
                let spider = self.config.spider.enabled;
                let opts = self.config.spider.to_options();
                let ranges = buf
                    .cursors
                    .cursors()
                    .iter()
                    .filter_map(|c| {
                        let start = c.head.min(len);
                        let target = if spider {
                            motion::spider_move_ge(&buf.rope, start, count, opts)
                        } else {
                            motion::move_word_end_backward(&buf.rope, start, count, false)
                        };
                        if target <= start {
                            Some((target, (start + 1).min(len)))
                        } else {
                            None
                        }
                    })
                    .collect();
                self.apply_operator_ranges(op, ranges, false);
            }
            KeyCode::Char('E') => {
                let ranges = buf
                    .cursors
                    .cursors()
                    .iter()
                    .filter_map(|c| {
                        let start = c.head.min(len);
                        let target = motion::move_word_end_backward(&buf.rope, start, count, true);
                        if target <= start {
                            Some((target, (start + 1).min(len)))
                        } else {
                            None
                        }
                    })
                    .collect();
                self.apply_operator_ranges(op, ranges, false);
            }
            KeyCode::Char('m') => {
                let ranges = buf
                    .cursors
                    .cursors()
                    .iter()
                    .filter_map(|c| {
                        let start = c.head.min(len);
                        let target = self.match_bracket_in_active_buffer(start)?;
                        let (rs, re) = if target >= start {
                            (start, (target + 1).min(len))
                        } else {
                            (target, (start + 1).min(len))
                        };
                        (rs < re).then_some((rs, re))
                    })
                    .collect();
                self.apply_operator_ranges(op, ranges, false);
            }
            KeyCode::Char('_') => {
                let ranges = buf
                    .cursors
                    .cursors()
                    .iter()
                    .filter_map(|c| {
                        let start = c.head.min(len);
                        let l = buf.rope.char_to_line(start);
                        let target = motion::line_last_non_blank(&buf.rope, l);
                        let (rs, re) = if start <= target {
                            (start, (target + 1).min(len))
                        } else {
                            (target, (start + 1).min(len))
                        };
                        (rs < re).then_some((rs, re))
                    })
                    .collect();
                self.apply_operator_ranges(op, ranges, false);
            }
            _ => {}
        }
    }

    pub(crate) fn apply_operator_find_char(
        &mut self,
        op: Operator,
        target: char,
        forward: bool,
        till: bool,
        count: usize,
    ) {
        let buf = self.active();
        let len = buf.rope.len_chars();
        let ranges = buf
            .cursors
            .cursors()
            .iter()
            .filter_map(|c| {
                let start = c.head.min(len);
                let found =
                    motion::find_char_on_line(&buf.rope, start, target, forward, till, count)?;
                let (rs, re) = if forward {
                    (start, (found + 1).min(len))
                } else {
                    (found, start)
                };
                (rs < re).then_some((rs, re))
            })
            .collect();
        self.apply_operator_ranges(op, ranges, false);
    }

    /// Resolves a text object (`iw`, `i"`, `af`, `it`/`at`, etc.) into a char-offset range.
    /// Tag text objects (`'t'`) are strictly Tree-sitter AST based.
    pub(crate) fn resolve_text_object_range(
        &mut self,
        id: BufferId,
        head: usize,
        inner: bool,
        obj: char,
        expand_from: Option<(usize, usize)>,
    ) -> Option<(usize, usize)> {
        let buf = self.buffers.get(&id)?;
        let len = buf.rope.len_chars();
        if obj == 't' {
            let st = self.syntax_states.get(&id)?;
            let byte_pos = buf.rope.char_to_byte(head.min(len));
            let byte_expand = expand_from.map(|(s, e)| {
                (
                    buf.rope.char_to_byte(s.min(len)),
                    buf.rope.char_to_byte(e.min(len)),
                )
            });
            let (sb, eb) = st.tag_text_object_at(&buf.rope, byte_pos, inner, byte_expand)?;
            return Some((buf.rope.byte_to_char(sb), buf.rope.byte_to_char(eb)));
        }

        // Tree-sitter text objects: `af`/`if` (function), `ac`/`ic` (class/struct),
        // `aa`/`ia` (parameter), `ab`/`ib` (block, with paren fallback when no TS block).
        let ts_capture = match (obj, inner) {
            ('f', false) => Some("function.outer"),
            ('f', true) => Some("function.inner"),
            ('c', false) => Some("class.outer"),
            ('c', true) => Some("class.inner"),
            ('a', false) => Some("parameter.outer"),
            ('a', true) => Some("parameter.inner"),
            ('b', false) => Some("block.outer"),
            ('b', true) => Some("block.inner"),
            _ => None,
        };

        if let Some(cap) = ts_capture {
            let byte_pos = buf.rope.char_to_byte(head.min(len));
            let byte_expand = expand_from.map(|(s, e)| {
                (
                    buf.rope.char_to_byte(s.min(len)),
                    buf.rope.char_to_byte(e.min(len)),
                )
            });
            if let Some(st) = self.syntax_states.get_mut(&id)
                && let Some((sb, eb)) =
                    st.text_object_at(&buf.rope, &self.syntax_registry, byte_pos, cap, byte_expand)
            {
                let buf = self.buffers.get(&id)?;
                return Some((buf.rope.byte_to_char(sb), buf.rope.byte_to_char(eb)));
            }
            if obj == 'b' {
                let buf = self.buffers.get(&id)?;
                return motion::text_object_range(&buf.rope, head, inner, obj);
            }
            None
        } else {
            motion::text_object_range(&buf.rope, head, inner, obj)
        }
    }

    /// Jumps to the next/previous start or end of a Tree-sitter text object (`]f`/`[f`/`]F`/`[F`,
    /// `]c`/`[c`/`]C`/`[C`, `]a`/`[a`/`]A`/`[A`, `]b`/`[b`/`]B`/`[B`), recording a jump.
    pub(crate) fn jump_ts_text_object(
        &mut self,
        capture: &str,
        forward: bool,
        goto_end: bool,
        visual: bool,
    ) {
        let id = self.active_buffer;
        let targets: Vec<Option<usize>> = {
            let Some(buf) = self.buffers.get(&id) else {
                return;
            };
            let Some(st) = self.syntax_states.get_mut(&id) else {
                return;
            };
            let len = buf.rope.len_chars();
            buf.cursors
                .cursors()
                .iter()
                .map(|c| {
                    let byte_pos = buf.rope.char_to_byte(c.head.min(len));
                    st.text_object_jump_target(
                        &buf.rope,
                        &self.syntax_registry,
                        byte_pos,
                        capture,
                        forward,
                        goto_end,
                    )
                    .map(|b| buf.rope.byte_to_char(b))
                })
                .collect()
        };
        if targets.iter().all(Option::is_none) {
            return;
        }
        if !visual {
            let origin = self.active().cursors.primary().head;
            self.record_jump(id, origin);
        }
        let buf = self.active_mut();
        for (c, target) in buf.cursors.cursors_mut().iter_mut().zip(targets) {
            if let Some(pos) = target {
                c.head = pos;
                if !visual {
                    c.anchor = pos;
                }
                c.sticky_col = None;
            }
        }
    }

    /// Swaps the Tree-sitter text object under the cursor with its next (`forward = true`)
    /// or previous (`forward = false`) sibling (`<leader>S{a,f,c,b}` / `<leader>S{A,F,C,B}`).
    pub(crate) fn swap_ts_text_object(&mut self, capture: &str, forward: bool) {
        let id = self.active_buffer;
        let pair = {
            let Some(buf) = self.buffers.get(&id) else {
                return;
            };
            let Some(st) = self.syntax_states.get_mut(&id) else {
                return;
            };
            let len = buf.rope.len_chars();
            let head = buf.cursors.primary().head.min(len);
            let byte_pos = buf.rope.char_to_byte(head);
            st.text_object_swap_pair(&buf.rope, &self.syntax_registry, byte_pos, capture, forward)
                .map(|((a_s, a_e), (b_s, b_e))| {
                    (
                        (buf.rope.byte_to_char(a_s), buf.rope.byte_to_char(a_e)),
                        (buf.rope.byte_to_char(b_s), buf.rope.byte_to_char(b_e)),
                    )
                })
        };
        let Some(((a_s, a_e), (b_s, b_e))) = pair else {
            return;
        };
        if a_e > b_s {
            return;
        }
        let (a_text, b_text) = {
            let buf = self.active();
            (
                buf.rope.slice(a_s..a_e).to_string(),
                buf.rope.slice(b_s..b_e).to_string(),
            )
        };
        let new_head = if forward {
            b_s + b_text.chars().count() - a_text.chars().count()
        } else {
            a_s
        };
        let tx = Transaction::from_changes(vec![
            Change::new(a_s, a_e, b_text),
            Change::new(b_s, b_e, a_text),
        ]);
        self.apply_tx(tx, "swap textobject", Assoc::Before);
        let len = self.active().rope.len_chars();
        let p = new_head.min(len.saturating_sub(1));
        self.active_mut().cursors.primary_mut().head = p;
        self.active_mut().cursors.primary_mut().anchor = p;
        self.active_mut().cursors.primary_mut().sticky_col = None;
    }

    /// Jumps to the end (`]t`, `forward = true`) or start (`[t`, `forward = false`) of the
    /// enclosing or adjacent Tree-sitter tag element.
    pub(crate) fn jump_tag(&mut self, forward: bool, visual: bool) {
        let id = self.active_buffer;
        let targets: Vec<Option<usize>> = {
            let Some(buf) = self.buffers.get(&id) else {
                return;
            };
            let Some(st) = self.syntax_states.get(&id) else {
                return;
            };
            let len = buf.rope.len_chars();
            buf.cursors
                .cursors()
                .iter()
                .map(|c| {
                    let byte_pos = buf.rope.char_to_byte(c.head.min(len));
                    st.tag_jump_target(&buf.rope, byte_pos, forward)
                        .map(|b| buf.rope.byte_to_char(b))
                })
                .collect()
        };
        if targets.iter().all(Option::is_none) {
            return;
        }
        if !visual {
            let origin = self.active().cursors.primary().head;
            self.record_jump(id, origin);
        }
        let buf = self.active_mut();
        for (c, target) in buf.cursors.cursors_mut().iter_mut().zip(targets) {
            if let Some(pos) = target {
                c.head = pos;
                if !visual {
                    c.anchor = pos;
                }
                c.sticky_col = None;
            }
        }
        if !visual {
            let p = *buf.cursors.primary();
            buf.cursors.normalize(p);
        }
    }

    pub(crate) fn apply_operator_text_object(&mut self, op: Operator, inner: bool, obj: char) {
        if obj == 'p' {
            let buf = self.active();
            let line_ranges: Vec<(usize, usize)> = buf
                .cursors
                .cursors()
                .iter()
                .filter_map(|c| motion::paragraph_line_range(&buf.rope, c.head, inner))
                .collect();
            self.apply_linewise_line_ranges(op, line_ranges);
            return;
        }

        let id = self.active_buffer;
        let heads: Vec<usize> = self.buffers[&id]
            .cursors
            .cursors()
            .iter()
            .map(|c| c.head)
            .collect();
        let mut ranges = Vec::new();
        let mut empty_positions = Vec::new();

        for head in heads {
            if let Some((s, e)) = self.resolve_text_object_range(id, head, inner, obj, None) {
                if s < e {
                    ranges.push((s, e));
                } else {
                    empty_positions.push(s);
                }
            }
        }

        if !ranges.is_empty() {
            self.apply_operator_ranges(op, ranges, false);
        } else if op == Operator::Change && !empty_positions.is_empty() {
            // Empty paired tag (e.g. `cit` on `<div></div>`): move cursor inside and enter Insert mode.
            let cursors = empty_positions.into_iter().map(Cursor::point).collect();
            let buf = self.active_mut();
            buf.cursors = CursorSet::from_cursors(cursors, 0);
            buf.begin_undo_group();
            self.mode = Mode::Insert;
        }
    }

    pub(crate) fn apply_operator_to_eol(&mut self, op: Operator, count: usize) {
        let buf = self.active();
        let max_line = buf.line_count().saturating_sub(1);
        let ranges = buf
            .cursors
            .cursors()
            .iter()
            .filter_map(|c| {
                let l = buf.rope.char_to_line(c.head.min(buf.rope.len_chars()));
                let target_line = (l + count.saturating_sub(1)).min(max_line);
                let eol = motion::line_last_char(&buf.rope, target_line, true);
                if c.head < eol {
                    Some((c.head, eol))
                } else {
                    None
                }
            })
            .collect();
        self.apply_operator_ranges(op, ranges, false);
    }

    // ========================================================================
    // `nvim-surround` operations (`ys`/`yss`/`yS`/`ySS`, `ds`, `cs`/`cS`, visual `s`/`gS`, insert `<C-g>s`/`<C-g>S`)
    // ========================================================================

    pub(crate) fn compute_text_object_ranges(
        &mut self,
        inner: bool,
        obj: char,
    ) -> Vec<(usize, usize)> {
        let id = self.active_buffer;
        let heads: Vec<usize> = self.buffers[&id]
            .cursors
            .cursors()
            .iter()
            .map(|c| c.head)
            .collect();
        let mut ranges = Vec::new();
        for head in heads {
            if let Some((s, e)) = self.resolve_text_object_range(id, head, inner, obj, None)
                && s < e
            {
                ranges.push((s, e));
            }
        }
        ranges
    }

    pub(crate) fn apply_linewise_operator(&mut self, op: Operator, count: usize) {
        let buf = self.active();
        let max_line = buf.line_count().saturating_sub(1);
        let len = buf.rope.len_chars();
        let line_ranges: Vec<(usize, usize)> = buf
            .cursors
            .cursors()
            .iter()
            .map(|c| {
                let cur = buf.rope.char_to_line(c.head.min(len));
                let sl = buf.fold_containing(cur).map_or(cur, |(s, _)| s);
                let end_vis = motion::step_visible_lines_down(
                    &buf.folded_ranges,
                    sl,
                    count.saturating_sub(1),
                    max_line,
                );
                let el = buf.fold_end_at(end_vis).unwrap_or(end_vis).min(max_line);
                (sl, el)
            })
            .collect();
        self.apply_linewise_line_ranges(op, line_ranges);
    }

    pub(crate) fn apply_linewise_line_ranges(
        &mut self,
        op: Operator,
        line_ranges: Vec<(usize, usize)>,
    ) {
        if line_ranges.is_empty() {
            return;
        }
        let line_ranges: Vec<(usize, usize)> = {
            let buf = self.active();
            line_ranges
                .into_iter()
                .map(|(sl, el)| buf.expand_line_range_for_folds(sl, el))
                .collect()
        };
        if matches!(op, Operator::Indent | Operator::Outdent) {
            self.apply_indent_line_ranges(op == Operator::Indent, line_ranges, 1);
            return;
        }
        if op == Operator::AutoIndent {
            self.apply_auto_indent_line_ranges(line_ranges);
            return;
        }
        if op == Operator::Comment {
            self.apply_comment_line_ranges(line_ranges);
            return;
        }
        if let Operator::Case(case_op) = op {
            let ranges: Vec<(usize, usize)> = {
                let rope = &self.active().rope;
                line_ranges
                    .into_iter()
                    .map(|(sl, el)| {
                        let start = rope.line_to_char(sl);
                        let end = motion::line_last_char(rope, el, true);
                        (start, end)
                    })
                    .collect()
            };
            self.apply_case_ranges(case_op, ranges);
            return;
        }
        let buf = self.active();
        let total_lines = buf.rope.len_lines();
        let len = buf.rope.len_chars();
        let mut yanked = String::new();
        let mut delete_ranges = Vec::new();
        let mut yank_ranges = Vec::new();

        for (sl, el) in line_ranges {
            let line_start = buf.rope.line_to_char(sl);
            let line_end_excl_nl = motion::line_last_char(&buf.rope, el, true);
            let slice_end = if el + 1 < total_lines {
                buf.rope.line_to_char(el + 1)
            } else {
                len
            };
            yank_ranges.push((line_start, slice_end));

            // Neovim linewise yank/delete register ALWAYS ends with `\n`
            let mut chunk = buf.rope.slice(line_start..slice_end).to_string();
            if !chunk.ends_with('\n') {
                chunk.push('\n');
            }
            yanked.push_str(&chunk);

            match op {
                Operator::Yank => {}
                Operator::Change => {
                    delete_ranges.push((line_start, line_end_excl_nl));
                }
                Operator::Delete => {
                    if el + 1 < total_lines {
                        delete_ranges.push((line_start, slice_end));
                    } else if sl > 0 {
                        // Deleting the last line(s) of a buffer without a trailing newline:
                        // remove the preceding `\n` too so no empty trailing line remains.
                        delete_ranges.push((line_start.saturating_sub(1), slice_end));
                    } else {
                        delete_ranges.push((line_start, slice_end));
                    }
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

        let content = RegisterContent::linewise(yanked);
        let reg = self.active_register.take();
        match op {
            Operator::Yank => {
                self.register_write_yank(reg, content);
                self.trigger_yank_highlight(yank_ranges);
                self.status_message = "Yanked".into();
            }
            Operator::Delete => {
                self.register_write_delete(reg, content);
                let changes: Vec<Change> = delete_ranges
                    .into_iter()
                    .filter(|(s, e)| s < e)
                    .map(|(s, e)| Change::delete(s, e))
                    .collect();
                if !changes.is_empty() {
                    self.apply_tx(Transaction::from_changes(changes), "delete", Assoc::Before);
                }
                // Neovim places cursor on first non-blank of the resulting current line
                self.move_all_cursors(|rope, c| {
                    c.sticky_col = None;
                    let max_line = motion::effective_line_count(rope).saturating_sub(1);
                    let l = rope
                        .char_to_line(c.head.min(rope.len_chars()))
                        .min(max_line);
                    motion::line_first_non_blank(rope, l)
                });
            }
            Operator::Change => {
                self.register_write_delete(reg, content);
                self.active_mut().begin_undo_group();
                let changes: Vec<Change> = delete_ranges
                    .into_iter()
                    .filter(|(s, e)| s < e)
                    .map(|(s, e)| Change::delete(s, e))
                    .collect();
                if !changes.is_empty() {
                    self.apply_tx(Transaction::from_changes(changes), "change", Assoc::Before);
                }
                self.mode = Mode::Insert;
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

    pub(crate) fn apply_visual_comment(&mut self) {
        let buf = self.active();
        let len = buf.rope.len_chars();
        let max_line = motion::effective_line_count(&buf.rope).saturating_sub(1);
        let line_ranges: Vec<(usize, usize)> = buf
            .cursors
            .cursors()
            .iter()
            .map(|c| {
                let (s, e) = c.range();
                let sl = buf.rope.char_to_line(s.min(len)).min(max_line);
                let el = buf.rope.char_to_line(e.min(len)).min(max_line);
                (sl, el.max(sl))
            })
            .collect();
        self.apply_comment_line_ranges(line_ranges);
    }

    pub(crate) fn comment_tokens_for_language(
        lang: Option<&str>,
    ) -> Option<(&'static str, &'static str)> {
        vee_core::comment_tokens_for_language(lang?)
    }

    pub(crate) fn apply_comment_line_ranges(&mut self, line_ranges: Vec<(usize, usize)>) {
        if line_ranges.is_empty() {
            return;
        }
        if self.active().readonly {
            self.status_message = "Buffer is readonly".into();
            return;
        }

        let active_id = self.active_buffer;
        let is_linked = matches!(self.active().kind, BufferKind::Linked);
        let max_line = motion::effective_line_count(&self.active().rope).saturating_sub(1);
        let mut lines: Vec<usize> = Vec::new();
        for (sl, el) in line_ranges {
            let s = sl.min(max_line);
            let e = el.min(max_line);
            for line_idx in s..=e {
                if is_linked && self.is_linked_header_line(active_id, line_idx) {
                    continue;
                }
                lines.push(line_idx);
            }
        }
        lines.sort_unstable();
        lines.dedup();
        if lines.is_empty() {
            return;
        }

        let lang_opt = self
            .language_at_line(active_id, lines[0])
            .map(str::to_string);
        let Some((prefix, suffix)) = Self::comment_tokens_for_language(lang_opt.as_deref()) else {
            self.status_message = "No comment string for buffer language".into();
            return;
        };

        let buf = self.active();

        let non_blank: Vec<usize> = lines
            .iter()
            .copied()
            .filter(|&l| {
                !buf.rope
                    .line(l)
                    .to_string()
                    .trim_matches(&[' ', '\t', '\r', '\n'][..])
                    .is_empty()
            })
            .collect();
        let target_lines = if non_blank.is_empty() {
            lines
        } else {
            non_blank
        };

        let first_line = target_lines.first().copied();
        let all_commented = target_lines.iter().all(|&l| {
            let raw = buf.rope.line(l).to_string();
            let trimmed = raw.trim_matches(&[' ', '\t', '\r', '\n'][..]);
            trimmed.starts_with(prefix) && (suffix.is_empty() || trimmed.ends_with(suffix))
        });

        let mut changes = Vec::new();
        if all_commented {
            for l in target_lines {
                let raw = buf.rope.line(l).to_string();
                let line_start = buf.rope.line_to_char(l);
                let lead_chars = raw.chars().take_while(|c| *c == ' ' || *c == '\t').count();
                let lead_bytes: usize = raw.chars().take(lead_chars).map(char::len_utf8).sum();
                let after_lead = &raw[lead_bytes..];
                let mut remove_prefix_chars = prefix.chars().count();
                if after_lead[prefix.len()..].starts_with(' ') {
                    remove_prefix_chars += 1;
                }
                changes.push(Change::delete(
                    line_start + lead_chars,
                    line_start + lead_chars + remove_prefix_chars,
                ));
                if !suffix.is_empty() {
                    let line_no_nl = raw.trim_end_matches(&['\r', '\n'][..]);
                    let trimmed_end = line_no_nl.trim_end_matches(&[' ', '\t'][..]);
                    if let Some(before_suffix) = trimmed_end.strip_suffix(suffix) {
                        let mut del_start_chars = before_suffix.chars().count();
                        let del_end_chars = trimmed_end.chars().count();
                        if before_suffix.ends_with(' ')
                            && del_start_chars > lead_chars + remove_prefix_chars
                        {
                            del_start_chars -= 1;
                        }
                        changes.push(Change::delete(
                            line_start + del_start_chars,
                            line_start + del_end_chars,
                        ));
                    }
                }
            }
        } else {
            let min_indent = target_lines
                .iter()
                .map(|&l| {
                    buf.rope
                        .line(l)
                        .chars()
                        .take_while(|c| *c == ' ' || *c == '\t')
                        .count()
                })
                .min()
                .unwrap_or(0);
            for l in target_lines {
                let line_start = buf.rope.line_to_char(l);
                let line_end = motion::line_last_char(&buf.rope, l, true);
                let ins_col = (line_start + min_indent).min(line_end);
                let ins_prefix = if ins_col == line_end && suffix.is_empty() {
                    prefix.to_string()
                } else {
                    format!("{prefix} ")
                };
                changes.push(Change::insert(ins_col, ins_prefix));
                if !suffix.is_empty() {
                    changes.push(Change::insert(line_end, format!(" {suffix}")));
                }
            }
        }

        if !changes.is_empty() {
            self.apply_tx(
                Transaction::from_changes(changes),
                if all_commented {
                    "uncomment"
                } else {
                    "comment"
                },
                Assoc::After,
            );
        }
        let was_visual = matches!(
            self.mode,
            Mode::Visual | Mode::VisualLine | Mode::VisualBlock
        );
        self.mode = Mode::Normal;
        self.active_mut().cursors.collapse_selections();
        if was_visual && let Some(fl) = first_line {
            let buf = self.active_mut();
            let pos = motion::line_first_non_blank(&buf.rope, fl);
            let c = buf.cursors.primary_mut();
            c.head = pos;
            c.anchor = pos;
            c.sticky_col = None;
        }
        self.clamp_normal_cursors();
    }

    pub(crate) fn apply_indent_line_ranges(
        &mut self,
        indent: bool,
        line_ranges: Vec<(usize, usize)>,
        shifts: usize,
    ) {
        if line_ranges.is_empty() {
            return;
        }
        let shifts = shifts.max(1);
        let buf = self.active();
        let max_line = motion::effective_line_count(&buf.rope).saturating_sub(1);
        let indent_unit =
            crate::features::autopairs::detect_indent_unit(&buf.rope, self.config.tab_size);
        let shiftwidth = if indent_unit == "\t" {
            self.config.tab_size.max(1)
        } else {
            indent_unit.len().max(1)
        };

        let first_lines: Vec<usize> = line_ranges
            .iter()
            .map(|&(sl, _)| sl.min(max_line))
            .collect();
        let mut lines: Vec<usize> = Vec::new();
        for (sl, el) in line_ranges {
            let s = sl.min(max_line);
            let e = el.min(max_line);
            for line_idx in s..=e {
                lines.push(line_idx);
            }
        }
        lines.sort_unstable();
        lines.dedup();

        let insert_str = if indent {
            indent_unit.repeat(shifts)
        } else {
            String::new()
        };

        let mut changes = Vec::new();
        for line_idx in lines {
            let line_start = buf.rope.line_to_char(line_idx);
            if indent {
                // Neovim `>` does not indent completely empty lines
                if motion::line_last_char(&buf.rope, line_idx, true) == line_start {
                    continue;
                }
                changes.push(Change::insert(line_start, insert_str.clone()));
            } else {
                let line_slice = buf.rope.line(line_idx);
                let mut del_chars = 0usize;
                let mut it = line_slice.chars().peekable();
                for _ in 0..shifts {
                    match it.peek().copied() {
                        Some('\t') => {
                            it.next();
                            del_chars += 1;
                        }
                        Some(' ') => {
                            let mut removed = 0usize;
                            while removed < shiftwidth && it.peek().copied() == Some(' ') {
                                it.next();
                                removed += 1;
                                del_chars += 1;
                            }
                        }
                        _ => break,
                    }
                }
                if del_chars > 0 {
                    changes.push(Change::delete(line_start, line_start + del_chars));
                }
            }
        }

        if !changes.is_empty() {
            self.apply_tx(
                Transaction::from_changes(changes),
                if indent { "indent" } else { "outdent" },
                Assoc::After,
            );
        }

        self.mode = Mode::Normal;
        let buf = self.active_mut();
        let max_line = motion::effective_line_count(&buf.rope).saturating_sub(1);
        for (idx, c) in buf.cursors.cursors_mut().iter_mut().enumerate() {
            let target_line = first_lines
                .get(idx)
                .copied()
                .or_else(|| first_lines.first().copied())
                .unwrap_or(0)
                .min(max_line);
            let pos = motion::line_first_non_blank(&buf.rope, target_line);
            c.head = pos;
            c.anchor = pos;
            c.sticky_col = None;
        }
    }

    /// Auto-indents each `(start_line, end_line)` range (`=` motion / `==` / Visual `=`).
    pub(crate) fn apply_auto_indent_line_ranges(&mut self, line_ranges: Vec<(usize, usize)>) {
        if line_ranges.is_empty() {
            return;
        }
        let buf = self.active();
        let max_line = motion::effective_line_count(&buf.rope).saturating_sub(1);
        let tab_size = self.config.tab_size.max(1);
        let detected = crate::features::autopairs::detect_indent_unit(&buf.rope, tab_size);
        let indent_unit = if detected == "\t" {
            "\t".to_string()
        } else {
            " ".repeat(tab_size)
        };
        let step_cols = if indent_unit == "\t" {
            tab_size
        } else {
            indent_unit.len().max(1)
        };
        let lang = buf.language.as_deref().unwrap_or("");

        // Merge overlapping/adjacent line ranges in ascending order
        let first_lines: Vec<usize> = line_ranges
            .iter()
            .map(|&(sl, _)| sl.min(max_line))
            .collect();
        let mut sorted: Vec<(usize, usize)> = line_ranges
            .into_iter()
            .map(|(s, e)| (s.min(max_line), e.min(max_line).max(s.min(max_line))))
            .collect();
        sorted.sort_unstable();
        let mut merged: Vec<(usize, usize)> = Vec::with_capacity(sorted.len());
        for (s, e) in sorted {
            if let Some(last) = merged.last_mut()
                && s <= last.1 + 1
            {
                last.1 = last.1.max(e);
            } else {
                merged.push((s, e));
            }
        }

        let mut changes = Vec::new();
        for (start_line, end_line) in merged {
            // Establish baseline indent level from the nearest non-empty line before `start_line`.
            let mut level: isize = 0;
            if start_line > 0 {
                let mut prev = start_line;
                while prev > 0 {
                    prev -= 1;
                    let raw = buf.rope.line(prev).to_string();
                    let trimmed = raw.trim();
                    if !trimmed.is_empty() {
                        let lead_cols = leading_indent_cols(&raw, tab_size);
                        level = (lead_cols / step_cols) as isize;
                        let (_, after_delta) = line_indent_deltas(trimmed, lang);
                        level = (level + after_delta).max(0);
                        break;
                    }
                }
            }

            for line_idx in start_line..=end_line {
                let raw = buf.rope.line(line_idx).to_string();
                let line_no_nl = raw.trim_end_matches(&['\r', '\n'][..]);
                let trimmed = line_no_nl.trim();
                let line_start = buf.rope.line_to_char(line_idx);
                let lead_chars = line_no_nl
                    .chars()
                    .take_while(|c| *c == ' ' || *c == '\t')
                    .count();

                if trimmed.is_empty() {
                    if lead_chars > 0 {
                        changes.push(Change::delete(line_start, line_start + lead_chars));
                    }
                    continue;
                }

                let (before_delta, after_delta) = line_indent_deltas(trimmed, lang);
                let this_level = (level + before_delta).max(0) as usize;
                let desired = indent_unit.repeat(this_level);
                let existing: String = line_no_nl.chars().take(lead_chars).collect();
                if existing != desired {
                    changes.push(Change::new(line_start, line_start + lead_chars, desired));
                }
                level = (this_level as isize + after_delta).max(0);
            }
        }

        if !changes.is_empty() {
            self.apply_tx(
                Transaction::from_changes(changes),
                "auto-indent",
                Assoc::After,
            );
        }

        self.mode = Mode::Normal;
        let buf = self.active_mut();
        let max_line = motion::effective_line_count(&buf.rope).saturating_sub(1);
        for (idx, c) in buf.cursors.cursors_mut().iter_mut().enumerate() {
            let target_line = first_lines
                .get(idx)
                .copied()
                .or_else(|| first_lines.first().copied())
                .unwrap_or(0)
                .min(max_line);
            let pos = motion::line_first_non_blank(&buf.rope, target_line);
            c.head = pos;
            c.anchor = pos;
            c.sticky_col = None;
        }
    }

    pub(crate) fn trigger_yank_highlight(&mut self, ranges: Vec<(usize, usize)>) {
        if !self.config.highlight_yank || ranges.is_empty() {
            return;
        }
        let dur = std::time::Duration::from_millis(self.config.highlight_yank_timeout_ms);
        self.yank_highlight = Some((self.active_buffer, ranges, std::time::Instant::now() + dur));
    }

    pub(crate) fn apply_operator_ranges(
        &mut self,
        op: Operator,
        mut ranges: Vec<(usize, usize)>,
        linewise: bool,
    ) {
        if !linewise && Self::has_concealed_id_prefix(&self.active().kind) {
            let rope = &self.active().rope;
            let len = rope.len_chars();
            ranges = ranges
                .into_iter()
                .filter_map(|(s, e)| {
                    let s_line = rope.char_to_line(s.min(len));
                    let min_s = rope.line_to_char(s_line) + Self::oil_line_prefix_len(rope, s_line);
                    let clamped_s = s.max(min_s);
                    (clamped_s < e).then_some((clamped_s, e))
                })
                .collect();
        }
        if ranges.is_empty() {
            return;
        }
        if let Operator::Case(case_op) = op {
            self.apply_case_ranges(case_op, ranges);
            return;
        }
        if matches!(
            op,
            Operator::Indent | Operator::Outdent | Operator::AutoIndent | Operator::Comment
        ) {
            let rope = &self.active().rope;
            let len = rope.len_chars();
            let max_line = motion::effective_line_count(rope).saturating_sub(1);
            let line_ranges: Vec<(usize, usize)> = ranges
                .into_iter()
                .map(|(s, e)| {
                    let sl = rope.char_to_line(s.min(len)).min(max_line);
                    let end_pos = if e > s && e <= len && rope.char(e - 1) == '\n' {
                        e - 1
                    } else {
                        e.min(len)
                    };
                    let el = rope.char_to_line(end_pos).min(max_line);
                    (sl, el.max(sl))
                })
                .collect();
            if op == Operator::Comment {
                self.apply_comment_line_ranges(line_ranges);
            } else if op == Operator::AutoIndent {
                self.apply_auto_indent_line_ranges(line_ranges);
            } else {
                self.apply_indent_line_ranges(op == Operator::Indent, line_ranges, 1);
            }
            return;
        }
        let mut yanked: String = ranges
            .iter()
            .map(|&(s, e)| self.active().rope.slice(s..e).to_string())
            .collect();
        if linewise && !yanked.ends_with('\n') {
            yanked.push('\n');
        }
        let content = if linewise {
            RegisterContent::linewise(yanked)
        } else {
            RegisterContent::charwise(yanked)
        };
        let reg = self.active_register.take();
        match op {
            Operator::Yank => {
                self.register_write_yank(reg, content);
                self.trigger_yank_highlight(ranges);
                self.status_message = "Yanked".into();
            }
            Operator::Delete => {
                self.register_write_delete(reg, content);
                let changes = ranges
                    .into_iter()
                    .map(|(s, e)| Change::delete(s, e))
                    .collect();
                self.apply_tx(Transaction::from_changes(changes), "delete", Assoc::Before);
                self.clamp_normal_cursors();
            }
            Operator::Change => {
                self.register_write_delete(reg, content);
                self.active_mut().begin_undo_group();
                let changes = ranges
                    .into_iter()
                    .map(|(s, e)| Change::delete(s, e))
                    .collect();
                self.apply_tx(Transaction::from_changes(changes), "change", Assoc::Before);
                self.mode = Mode::Insert;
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
}

pub(crate) fn leading_indent_cols(line: &str, tab_size: usize) -> usize {
    let mut cols = 0usize;
    for ch in line.chars() {
        match ch {
            ' ' => cols += 1,
            '\t' => cols += tab_size,
            _ => break,
        }
    }
    cols
}

/// Computes `(before_delta, after_delta)` in indent steps for a trimmed non-empty line.
/// `before_delta` is applied to this line (e.g. `-1` for leading `}`/`end`/`else`),
/// and `after_delta` is applied to subsequent lines (e.g. `+1` for trailing `{`/`then`/`do`/`:`).
pub(crate) fn line_indent_deltas(trimmed: &str, lang: &str) -> (isize, isize) {
    // Strip trailing single-line comment outside strings so `{` or `}` in comments don't skew indent.
    let mut in_single = false;
    let mut in_double = false;
    let mut in_backtick = false;
    let mut escaped = false;
    let bytes = trimmed.as_bytes();
    let mut code_end = trimmed.len();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if escaped {
            escaped = false;
            i += 1;
            continue;
        }
        if (in_single || in_double || in_backtick) && b == b'\\' {
            escaped = true;
            i += 1;
            continue;
        }
        if !in_double && !in_backtick && b == b'\'' {
            in_single = !in_single;
        } else if !in_single && !in_backtick && b == b'"' {
            in_double = !in_double;
        } else if !in_single && !in_double && b == b'`' {
            in_backtick = !in_backtick;
        } else if !in_single && !in_double && !in_backtick {
            if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                code_end = i;
                break;
            }
            if b == b'-' && i + 1 < bytes.len() && bytes[i + 1] == b'-' && lang == "lua" {
                code_end = i;
                break;
            }
            if b == b'#' && matches!(lang, "python" | "bash" | "sh" | "yaml" | "toml" | "ruby") {
                code_end = i;
                break;
            }
        }
        i += 1;
    }
    let code = trimmed[..code_end].trim();
    if code.is_empty() {
        return (0, 0);
    }

    // Count leading closing brackets and overall bracket delta outside string literals.
    let mut leading_closes: isize = 0;
    for ch in code.chars() {
        if matches!(ch, '}' | ')' | ']') {
            leading_closes += 1;
        } else {
            break;
        }
    }

    let mut balance: isize = 0;
    in_single = false;
    in_double = false;
    in_backtick = false;
    escaped = false;
    for ch in code.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if (in_single || in_double || in_backtick) && ch == '\\' {
            escaped = true;
            continue;
        }
        match ch {
            '\'' if !in_double && !in_backtick => in_single = !in_single,
            '"' if !in_single && !in_backtick => in_double = !in_double,
            '`' if !in_single && !in_double => in_backtick = !in_backtick,
            '{' | '(' | '[' if !in_single && !in_double && !in_backtick => balance += 1,
            '}' | ')' | ']' if !in_single && !in_double && !in_backtick => balance -= 1,
            _ => {}
        }
    }

    let first_word = code
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .next()
        .unwrap_or("");
    let last_word = code
        .rsplit(|c: char| !c.is_alphanumeric() && c != '_')
        .find(|w| !w.is_empty())
        .unwrap_or("");

    let mut before = -leading_closes;
    let mut after = balance + leading_closes;

    if leading_closes == 0
        && matches!(
            first_word,
            "end"
                | "else"
                | "elseif"
                | "elif"
                | "elsif"
                | "until"
                | "except"
                | "finally"
                | "catch"
                | "fi"
                | "done"
                | "esac"
        )
    {
        before -= 1;
        if matches!(
            first_word,
            "else" | "elseif" | "elif" | "elsif" | "except" | "finally" | "catch"
        ) {
            after += 1;
        }
    }

    if balance == 0
        && ((matches!(lang, "python" | "yaml") && code.ends_with(':'))
            || (matches!(lang, "lua" | "bash" | "sh" | "ruby" | "elixir")
                && matches!(last_word, "then" | "do")
                && !matches!(first_word, "end" | "fi" | "done")))
    {
        after += 1;
    }

    (before, after)
}
