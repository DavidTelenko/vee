use crate::editor::*;

impl Editor {
    pub(crate) fn hop_visible_line_range(&self) -> (usize, usize) {
        let buf = self.active();
        let total = buf.line_count();
        let start = buf.scroll_line.min(total);
        let height = self.last_viewport_height.max(1);
        let end = motion::end_line_for_visible_rows(&buf.folded_ranges, start, height, total);
        (start, end)
    }

    /// `hop.hint_camel_case` (`sd`): hints all camelCase / snake_case / word starts in the viewport.
    pub fn start_hop_word(&mut self, for_visual: bool) {
        let (start_line, end_line) = self.hop_visible_line_range();
        let buf = self.active();
        let is_oil = Self::has_concealed_id_prefix(&buf.kind);
        let mut raw = Vec::new();
        for line_idx in start_line..end_line {
            let line_start = buf.rope.line_to_char(line_idx);
            let prefix = if is_oil {
                Self::oil_line_prefix_len(&buf.rope, line_idx)
            } else {
                0
            };
            let s = buf.rope.line(line_idx).to_string();
            let trimmed = s.trim_end_matches(['\n', '\r']);
            let visible = trimmed.get(prefix..).unwrap_or("");
            for rel_col in motion::camel_case_positions(visible) {
                let col = prefix + rel_col;
                raw.push((line_start + col, line_idx, col));
            }
        }
        self.activate_hop_targets(raw, for_visual);
    }

    /// `hop.hint_char1` (`sf`): hints all occurrences of `target` in the viewport.
    pub fn start_hop_char1(&mut self, target: char, for_visual: bool) {
        let (start_line, end_line) = self.hop_visible_line_range();
        let buf = self.active();
        let is_oil = Self::has_concealed_id_prefix(&buf.kind);
        let ci = self.config.hop.case_insensitive;
        let target_cmp = if ci {
            target.to_lowercase().next().unwrap_or(target)
        } else {
            target
        };
        let mut raw = Vec::new();
        for line_idx in start_line..end_line {
            let line_start = buf.rope.line_to_char(line_idx);
            let prefix = if is_oil {
                Self::oil_line_prefix_len(&buf.rope, line_idx)
            } else {
                0
            };
            for (col, ch) in buf.rope.line(line_idx).chars().enumerate() {
                if ch == '\n' || ch == '\r' {
                    break;
                }
                if col < prefix {
                    continue;
                }
                let cmp = if ci {
                    ch.to_lowercase().next().unwrap_or(ch)
                } else {
                    ch
                };
                if cmp == target_cmp {
                    raw.push((line_start + col, line_idx, col));
                }
            }
        }
        self.activate_hop_targets(raw, for_visual);
    }

    /// `hop.hint_lines` (`sl`): hints the first non-blank character of every visible line.
    pub fn start_hop_lines(&mut self, for_visual: bool) {
        let (start_line, end_line) = self.hop_visible_line_range();
        let buf = self.active();
        let is_oil = Self::has_concealed_id_prefix(&buf.kind);
        let mut raw = Vec::new();
        for line_idx in start_line..end_line {
            let line_start = buf.rope.line_to_char(line_idx);
            let (pos, col) = if is_oil {
                let prefix = Self::oil_line_prefix_len(&buf.rope, line_idx);
                (line_start + prefix, prefix)
            } else {
                let p = motion::line_first_non_blank(&buf.rope, line_idx);
                (p, p.saturating_sub(line_start))
            };
            raw.push((pos, line_idx, col));
        }
        self.activate_hop_targets(raw, for_visual);
    }

    /// `hop.hint_patterns` (`s/`): hints all occurrences of `pattern` in the viewport.
    pub fn start_hop_pattern(&mut self, pattern: &str, for_visual: bool) {
        if pattern.is_empty() {
            return;
        }
        let (start_line, end_line) = self.hop_visible_line_range();
        let buf = self.active();
        let is_oil = Self::has_concealed_id_prefix(&buf.kind);
        let ci = self.config.hop.case_insensitive;
        let needle = if ci {
            pattern.to_lowercase()
        } else {
            pattern.to_string()
        };
        let mut raw = Vec::new();
        for line_idx in start_line..end_line {
            let line_start = buf.rope.line_to_char(line_idx);
            let prefix = if is_oil {
                Self::oil_line_prefix_len(&buf.rope, line_idx)
            } else {
                0
            };
            let raw_line = buf.rope.line(line_idx).to_string();
            let trimmed = raw_line.trim_end_matches(['\n', '\r']);
            let visible = trimmed.get(prefix..).unwrap_or("");
            let hay = if ci {
                visible.to_lowercase()
            } else {
                visible.to_string()
            };
            let mut byte_off = 0;
            while let Some(rel) = hay[byte_off..].find(&needle) {
                let abs_byte = byte_off + rel;
                let col = prefix + hay[..abs_byte].chars().count();
                raw.push((line_start + col, line_idx, col));
                byte_off = abs_byte + needle.len().max(1);
            }
        }
        self.activate_hop_targets(raw, for_visual);
    }

    pub(crate) fn activate_hop_targets(
        &mut self,
        mut raw: Vec<(usize, usize, usize)>,
        for_visual: bool,
    ) {
        if raw.is_empty() {
            self.status_message = "Hop: no targets".into();
            return;
        }
        let cursor_pos = self.active().cursors.primary().head;
        // Sort by distance from primary cursor so closest targets get single-key labels
        raw.sort_by_key(|&(char_pos, _, _)| char_pos.abs_diff(cursor_pos));

        if raw.len() == 1 && self.config.hop.jump_on_sole_occurrence {
            self.hop_jump_to(raw[0].0, for_visual);
            return;
        }

        let alphabet: Vec<char> = {
            let mut seen = std::collections::HashSet::new();
            let v: Vec<char> = self
                .config
                .hop
                .keys
                .chars()
                .filter(|c| seen.insert(*c))
                .collect();
            if v.len() >= 2 {
                v
            } else {
                "qazwsxedcrfvtgbyhnujmikolp".chars().collect()
            }
        };

        let labels = Self::assign_hop_labels(raw.len(), &alphabet);
        let targets: Vec<HopTarget> = raw
            .into_iter()
            .zip(labels)
            .map(|((char_pos, line, col), label)| HopTarget {
                char_pos,
                line,
                col,
                label,
            })
            .collect();

        self.status_message = format!("Hop ({} targets): press hint key", targets.len());
        self.hop = Some(HopSession {
            targets,
            typed: String::new(),
            for_visual,
        });
    }

    /// Generates prefix-free 1- and 2-character hint labels (matching `hop.nvim`).
    pub(crate) fn assign_hop_labels(count: usize, alphabet: &[char]) -> Vec<String> {
        let k = alphabet.len();
        if count == 0 || k == 0 {
            return Vec::new();
        }
        if count <= k {
            return alphabet.iter().take(count).map(|c| c.to_string()).collect();
        }
        // Reserve `g` prefix keys for 2-char labels so (k - g) + g * k >= count
        let needed_extra = count - k;
        let g = needed_extra.div_ceil(k.saturating_sub(1).max(1)).min(k);
        let singles = k - g;
        let mut out = Vec::with_capacity(count);
        for &c in &alphabet[..singles] {
            out.push(c.to_string());
        }
        for &first in &alphabet[singles..] {
            for &second in alphabet {
                if out.len() >= count {
                    return out;
                }
                let mut s = String::with_capacity(2);
                s.push(first);
                s.push(second);
                out.push(s);
            }
        }
        out
    }

    pub(crate) fn handle_hop_key(&mut self, key: KeyEvent) {
        let Some(mut session) = self.hop.take() else {
            return;
        };
        match key.code {
            KeyCode::Esc => {
                self.status_message.clear();
            }
            KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                session.typed.push(ch);
                if let Some(exact) = session.targets.iter().find(|t| t.label == session.typed) {
                    let pos = exact.char_pos;
                    let for_visual = session.for_visual;
                    self.status_message.clear();
                    self.hop_jump_to(pos, for_visual);
                    return;
                }
                let remaining: Vec<HopTarget> = session
                    .targets
                    .into_iter()
                    .filter(|t| t.label.starts_with(&session.typed))
                    .collect();
                if remaining.is_empty() {
                    self.status_message = "Hop: cancelled".into();
                } else {
                    session.targets = remaining;
                    self.hop = Some(session);
                }
            }
            _ => {
                self.status_message.clear();
            }
        }
    }

    pub(crate) fn hop_jump_to(&mut self, char_pos: usize, for_visual: bool) {
        let cur_buf = self.active_buffer;
        let cur_pos = self.active().cursors.primary().head;
        self.record_jump(cur_buf, cur_pos);
        if for_visual {
            self.move_visual_heads(|_, c| {
                c.sticky_col = None;
                char_pos
            });
        } else {
            let buf = self.active_mut();
            let clamped = char_pos.min(buf.rope.len_chars().saturating_sub(1));
            buf.cursors = CursorSet::single(Cursor::point(clamped));
        }
    }
}
