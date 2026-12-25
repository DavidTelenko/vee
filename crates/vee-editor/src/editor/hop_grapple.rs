use super::*;

impl Editor {
    pub(super) fn hop_visible_line_range(&self) -> (usize, usize) {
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

    pub(super) fn activate_hop_targets(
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
    pub(super) fn assign_hop_labels(count: usize, alphabet: &[char]) -> Vec<String> {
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

    pub(super) fn handle_hop_key(&mut self, key: KeyEvent) {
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

    pub(super) fn hop_jump_to(&mut self, char_pos: usize, for_visual: bool) {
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

    pub(super) fn ensure_grapple_store(&mut self) -> &mut GrappleStore {
        let resolved = resolve_scope(&self.config.grapple.scope, &self.workspace_root);
        let needs_reload = self
            .grapple_store
            .as_ref()
            .is_none_or(|s| s.scope.id != resolved.id);
        if needs_reload {
            let dir = self.config.resolved_grapple_dir();
            self.grapple_store = Some(GrappleStore::load(resolved, dir));
        }
        self.grapple_store.as_mut().unwrap()
    }

    pub(super) fn active_file_path_and_cursor(&self) -> Option<(PathBuf, (usize, usize))> {
        let buf = self.active();
        let path = buf.kind.file_path()?.to_path_buf();
        let (line0, col) = buf.cursor_line_col(buf.cursors.primary().head);
        Some((path, (line0 + 1, col)))
    }

    /// Toggles the active file buffer in the current branch's Grapple quick list (`<leader>ha`).
    pub fn grapple_toggle(&mut self) {
        let Some((path, cursor)) = self.active_file_path_and_cursor() else {
            self.status_message = "Grapple: active buffer is not a file".into();
            return;
        };
        let (added, label, count) = {
            let store = self.ensure_grapple_store();
            let added = store.toggle(&path, Some(cursor));
            (added, store.scope.label.clone(), store.tags.len())
        };
        let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
        self.status_message = if added {
            format!("Grapple [{label}]: tagged {fname} ({count} total)")
        } else {
            format!("Grapple [{label}]: untagged {fname} ({count} total)")
        };
        if self.grapple_menu.is_some() {
            self.refresh_grapple_overlay();
        }
    }

    /// Clears all tags in the current branch's Grapple quick list.
    pub fn grapple_reset(&mut self) {
        let label = {
            let store = self.ensure_grapple_store();
            store.reset();
            store.scope.label.clone()
        };
        self.status_message = format!("Grapple [{label}]: cleared all tags");
        if self.grapple_menu.is_some() {
            self.refresh_grapple_overlay();
        }
    }

    /// Opens or closes the interactive Grapple quick-list menu (`<leader><leader>`).
    pub fn grapple_toggle_menu(&mut self) {
        if self.grapple_menu.is_some() {
            self.grapple_menu = None;
            self.overlay = None;
            return;
        }
        // Update stored cursor for current buffer if tagged, and pre-select it in the menu
        let active_info = self.active_file_path_and_cursor();
        let initial_selected = {
            let store = self.ensure_grapple_store();
            if let Some((ref path, (line1, col))) = active_info {
                store.update_cursor(path, line1, col);
                store.find_index(path).unwrap_or(0)
            } else {
                0
            }
        };
        self.grapple_menu = Some(GrappleSession {
            selected: initial_selected,
            pending_g: false,
        });
        self.refresh_grapple_overlay();
    }

    pub(super) fn refresh_grapple_overlay(&mut self) {
        let active_path = self.active().kind.file_path().map(PathBuf::from);
        let quick_chars: Vec<char> = self.config.grapple.quick_select.chars().collect();
        let nerd = self.config.nerd_font;
        let width = self.config.grapple.width;
        let height = self.config.grapple.height;
        let border = BorderStyle::parse(&self.config.grapple.border);

        let (title, items, len) = {
            let store = self.ensure_grapple_store();
            let title = format!(" Grapple ({}) ", store.scope.label);
            let items: Vec<GrappleItem> = store
                .tags
                .iter()
                .enumerate()
                .map(|(idx, tag)| {
                    let display_path = store.display_path(tag);
                    let is_current = active_path
                        .as_deref()
                        .is_some_and(|p| paths_match(p, &tag.path));
                    let exists = tag.path.exists();
                    let icon = if nerd {
                        let fname = tag
                            .path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(&display_path);
                        let dev = vee_ui::icons::file_icon(fname);
                        Some((dev.glyph.to_string(), Some(dev.color)))
                    } else {
                        None
                    };
                    GrappleItem {
                        quick_key: quick_chars.get(idx).copied(),
                        display_path,
                        name: tag.name.clone(),
                        is_current,
                        exists,
                        icon,
                    }
                })
                .collect();
            let len = items.len();
            (title, items, len)
        };

        let selected = if let Some(sess) = self.grapple_menu.as_mut() {
            if len == 0 {
                sess.selected = 0;
            } else if sess.selected >= len {
                sess.selected = len - 1;
            }
            sess.selected
        } else {
            0
        };

        self.overlay = Some(Overlay::Grapple {
            title,
            footer:
                "<CR> open · 1-9 quick · d remove · J/K reorder · <C-v>/<C-h> split · q/<Esc> close"
                    .to_string(),
            items,
            selected,
            width,
            height,
            border,
        });
    }

    pub(super) async fn grapple_open_tag(
        &mut self,
        tag: GrappleTag,
        split: Option<SplitDirection>,
    ) {
        // Save current file's cursor before leaving if it is tagged
        if let Some((cur_path, (line1, col))) = self.active_file_path_and_cursor() {
            let store = self.ensure_grapple_store();
            store.update_cursor(&cur_path, line1, col);
        }
        self.record_current_jump();
        if let Some(dir) = split {
            self.window_split(dir, SplitPlacement::After, None);
        }
        match self.open_path(&tag.path).await {
            Ok(_) => {
                if let Some((line1, col)) = tag.cursor {
                    let buf = self.active_mut();
                    let line0 = line1
                        .saturating_sub(1)
                        .min(buf.line_count().saturating_sub(1));
                    let line_start = motion::line_start_char(&buf.rope, line0);
                    let line_end = motion::line_last_char(&buf.rope, line0, false);
                    let pos = (line_start + col).min(line_end).min(buf.rope.len_chars());
                    buf.cursors = CursorSet::single(Cursor::point(pos));
                }
            }
            Err(e) => {
                self.status_message =
                    format!("Grapple: failed to open {}: {e}", tag.path.display());
            }
        }
    }

    /// Cycles to the next (`next == true`, `]h`) or previous (`next == false`, `[h`) Grapple tag.
    pub async fn grapple_cycle(&mut self, next: bool) {
        let cur_path = self.active().kind.file_path().map(PathBuf::from);
        let target = {
            let store = self.ensure_grapple_store();
            store.cycle(next, cur_path.as_deref()).cloned()
        };
        if let Some(tag) = target {
            self.grapple_open_tag(tag, None).await;
        } else {
            self.status_message = "Grapple: quick list is empty".into();
        }
    }

    pub(super) async fn handle_grapple_key(&mut self, key: KeyEvent) {
        let Some(sess) = self.grapple_menu.as_mut() else {
            return;
        };
        if sess.pending_g {
            sess.pending_g = false;
            if key.code == KeyCode::Char('g') && key.modifiers.is_empty() {
                sess.selected = 0;
                self.refresh_grapple_overlay();
            }
            return;
        }

        // Quick-select keys (default `1`..`9`) jump immediately
        if key.modifiers.is_empty()
            && let KeyCode::Char(c) = key.code
            && let Some(idx) = self
                .config
                .grapple
                .quick_select
                .chars()
                .position(|q| q == c)
        {
            let tag = {
                let store = self.ensure_grapple_store();
                store.tags.get(idx).cloned()
            };
            if let Some(tag) = tag {
                self.grapple_menu = None;
                self.overlay = None;
                self.grapple_open_tag(tag, None).await;
                return;
            }
        }

        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.grapple_menu = None;
                self.overlay = None;
            }
            KeyCode::Char('j') | KeyCode::Down
                if !key.modifiers.contains(KeyModifiers::CONTROL) =>
            {
                let len = self.ensure_grapple_store().tags.len();
                if len > 0
                    && let Some(s) = self.grapple_menu.as_mut()
                {
                    s.selected = (s.selected + 1).min(len - 1);
                }
                self.refresh_grapple_overlay();
            }
            KeyCode::Char('k') | KeyCode::Up if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some(s) = self.grapple_menu.as_mut() {
                    s.selected = s.selected.saturating_sub(1);
                }
                self.refresh_grapple_overlay();
            }
            KeyCode::Char('g') if key.modifiers.is_empty() => {
                if let Some(s) = self.grapple_menu.as_mut() {
                    s.pending_g = true;
                }
            }
            KeyCode::Char('G') => {
                let len = self.ensure_grapple_store().tags.len();
                if let Some(s) = self.grapple_menu.as_mut() {
                    s.selected = len.saturating_sub(1);
                }
                self.refresh_grapple_overlay();
            }
            KeyCode::Enter => {
                let idx = self.grapple_menu.as_ref().map_or(0, |s| s.selected);
                let tag = self.ensure_grapple_store().tags.get(idx).cloned();
                self.grapple_menu = None;
                self.overlay = None;
                if let Some(tag) = tag {
                    self.grapple_open_tag(tag, None).await;
                }
            }
            KeyCode::Char('v') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                let idx = self.grapple_menu.as_ref().map_or(0, |s| s.selected);
                let tag = self.ensure_grapple_store().tags.get(idx).cloned();
                self.grapple_menu = None;
                self.overlay = None;
                if let Some(tag) = tag {
                    self.grapple_open_tag(tag, Some(SplitDirection::Vertical))
                        .await;
                }
            }
            KeyCode::Char('h' | 's') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                let idx = self.grapple_menu.as_ref().map_or(0, |s| s.selected);
                let tag = self.ensure_grapple_store().tags.get(idx).cloned();
                self.grapple_menu = None;
                self.overlay = None;
                if let Some(tag) = tag {
                    self.grapple_open_tag(tag, Some(SplitDirection::Horizontal))
                        .await;
                }
            }
            KeyCode::Char('d' | 'x') | KeyCode::Delete => {
                let idx = self.grapple_menu.as_ref().map_or(0, |s| s.selected);
                let _ = self.ensure_grapple_store().remove_at(idx);
                self.refresh_grapple_overlay();
            }
            KeyCode::Char('J') | KeyCode::Char('j')
                if key.code == KeyCode::Char('J')
                    || key.modifiers.contains(KeyModifiers::CONTROL) =>
            {
                let idx = self.grapple_menu.as_ref().map_or(0, |s| s.selected);
                if let Some(new_idx) = self.ensure_grapple_store().move_tag(idx, 1)
                    && let Some(s) = self.grapple_menu.as_mut()
                {
                    s.selected = new_idx;
                }
                self.refresh_grapple_overlay();
            }
            KeyCode::Char('K') | KeyCode::Char('k')
                if key.code == KeyCode::Char('K')
                    || key.modifiers.contains(KeyModifiers::CONTROL) =>
            {
                let idx = self.grapple_menu.as_ref().map_or(0, |s| s.selected);
                if let Some(new_idx) = self.ensure_grapple_store().move_tag(idx, -1)
                    && let Some(s) = self.grapple_menu.as_mut()
                {
                    s.selected = new_idx;
                }
                self.refresh_grapple_overlay();
            }
            KeyCode::Char('c') if key.modifiers.is_empty() => {
                self.grapple_reset();
            }
            _ => {}
        }
    }

    pub(super) async fn execute_grapple_ex_command(&mut self, arg: &str) {
        let mut parts = arg.split_whitespace();
        let sub = parts.next().unwrap_or("toggle");
        match sub {
            "toggle" => self.grapple_toggle(),
            "tag" => {
                let name = parts.next().map(String::from);
                if let Some((path, cursor)) = self.active_file_path_and_cursor() {
                    let store = self.ensure_grapple_store();
                    store.tag(&path, name.clone(), Some(cursor));
                    let label = store.scope.label.clone();
                    self.status_message = format!("Grapple [{label}]: tagged {}", path.display());
                } else {
                    self.status_message = "Grapple: active buffer is not a file".into();
                }
            }
            "untag" => {
                if let Some((path, _)) = self.active_file_path_and_cursor() {
                    let removed = self.ensure_grapple_store().untag(&path);
                    self.status_message = if removed {
                        format!("Grapple: untagged {}", path.display())
                    } else {
                        "Grapple: file is not tagged".into()
                    };
                }
            }
            "tags" => self.grapple_toggle_menu(),
            "cycle" => {
                let dir = parts.next().unwrap_or("next");
                let next = !matches!(dir, "prev" | "previous" | "backward");
                self.grapple_cycle(next).await;
            }
            "select" => {
                let Some(key) = parts.next() else {
                    self.status_message = "Usage: :grapple select <index|name>".into();
                    return;
                };
                let tag = {
                    let store = self.ensure_grapple_store();
                    if let Ok(idx) = key.parse::<usize>() {
                        store.select_index(idx).cloned()
                    } else {
                        store.select_name(key).cloned()
                    }
                };
                if let Some(tag) = tag {
                    self.grapple_open_tag(tag, None).await;
                } else {
                    self.status_message = format!("Grapple: no tag matching `{key}`");
                }
            }
            "reset" | "clear" => self.grapple_reset(),
            other => {
                self.status_message = format!("Unknown Grapple subcommand: {other}");
            }
        }
    }
}
