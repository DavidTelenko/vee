use super::*;

impl Editor {
    /// Moves all cursors (or visual heads) vertically by `count` visible lines/wrapped rows,
    /// skipping closed folds and respecting oil concealed prefixes.
    pub(crate) fn move_vertical(
        &mut self,
        down: bool,
        count: usize,
        visual: bool,
        allow_past_end: bool,
        respect_wrap: bool,
    ) {
        let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
        let wrap_w = if respect_wrap && !is_oil {
            self.active_wrap_width()
        } else {
            None
        };
        let folds = self.active().folded_ranges.clone();
        let step = |rope: &ropey::Rope, c: &mut Cursor| {
            if is_oil {
                if down {
                    Self::oil_move_down(rope, c.head, count, &mut c.sticky_col, allow_past_end)
                } else {
                    Self::oil_move_up(rope, c.head, count, &mut c.sticky_col, allow_past_end)
                }
            } else if let Some(w) = wrap_w {
                if down {
                    motion::move_down_wrapped_folded(
                        rope,
                        c.head,
                        count,
                        &mut c.sticky_col,
                        w,
                        allow_past_end,
                        &folds,
                    )
                } else {
                    motion::move_up_wrapped_folded(
                        rope,
                        c.head,
                        count,
                        &mut c.sticky_col,
                        w,
                        allow_past_end,
                        &folds,
                    )
                }
            } else if down {
                motion::move_down_folded(
                    rope,
                    c.head,
                    count,
                    &mut c.sticky_col,
                    allow_past_end,
                    &folds,
                )
            } else {
                motion::move_up_folded(
                    rope,
                    c.head,
                    count,
                    &mut c.sticky_col,
                    allow_past_end,
                    &folds,
                )
            }
        };
        if visual {
            self.move_visual_heads_keep_sticky(step);
        } else {
            self.move_all_cursors_keep_sticky(step);
        }
    }

    /// Viewport alignment (`zz` = center `0`, `zt` = top `-1`, `zb` = bottom `1`).
    pub(crate) fn scroll_cursor_viewport(&mut self, align: i8) {
        let vh = self.last_viewport_height.max(1);
        let eff_so = self.config.scrolloff.min(vh.saturating_sub(1) / 2);
        let wrap_w = self.active_wrap_width();
        let buf = self.active_mut();
        let (line, col) = buf.cursor_line_col(buf.cursors.primary().head);
        let back = match align {
            0 => vh / 2,
            -1 => eff_so,
            _ => vh.saturating_sub(1 + eff_so),
        };
        if let Some(w) = wrap_w {
            let line_slice = buf.rope.line(line);
            let breaks = motion::wrap_line_row_starts(line_slice, w);
            let sub = motion::wrapped_cursor_row(line_slice, col, &breaks, w);
            let (sl, ssub) =
                motion::step_visual_back_folded(&buf.rope, line, sub, back, w, &buf.folded_ranges);
            buf.scroll_line = sl;
            buf.scroll_sub_row = ssub;
        } else {
            let total = buf.line_count();
            let max_scroll = total.saturating_sub(1);
            buf.scroll_line =
                motion::step_visible_lines_up(&buf.folded_ranges, line, back).min(max_scroll);
            buf.scroll_sub_row = 0;
        }
    }

    /// Half-page scroll (`<A-u>`/`<PageUp>`, `<A-d>`/`<PageDown>`), optionally centering cursor (`zz`).
    pub(crate) fn half_page_scroll(&mut self, down: bool, visual: bool, count: usize) {
        self.record_current_jump();
        let half = ((self.last_viewport_height / 2).max(1)).saturating_mul(count.max(1));
        self.move_vertical(down, half, visual, false, false);
        if self.config.center_on_half_page_scroll {
            self.scroll_cursor_viewport(0);
        } else {
            let buf = self.active_mut();
            let max_scroll = buf.line_count().saturating_sub(1);
            buf.scroll_line = if down {
                motion::step_visible_lines_down(
                    &buf.folded_ranges,
                    buf.scroll_line,
                    half,
                    max_scroll,
                )
            } else {
                motion::step_visible_lines_up(&buf.folded_ranges, buf.scroll_line, half)
            };
            buf.scroll_sub_row = 0;
        }
    }

    pub(crate) fn active_is_markdown(&self) -> bool {
        self.active()
            .language
            .as_deref()
            .is_some_and(|l| matches!(l, "markdown" | "md"))
    }

    pub(crate) fn toggle_fold_at_cursor(&mut self) {
        let line = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head)
            .0;
        if self.active_mut().unfold_line(line) {
            return;
        }
        self.close_fold_at_cursor();
    }

    pub(crate) fn close_fold_at_cursor(&mut self) {
        let active_id = self.active_buffer;
        let line = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head)
            .0;

        if matches!(self.active().kind, BufferKind::Linked)
            && let Some(sec) = self
                .linked_views
                .get(&active_id)
                .and_then(|st| st.section_at_line(line))
                .cloned()
        {
            if line == sec.header_line {
                let end = sec.end_line();
                if end > sec.header_line {
                    let buf = self.active_mut();
                    buf.add_fold(sec.header_line, end);
                    let pos = motion::line_start_char(&buf.rope, sec.header_line);
                    buf.cursors.primary_mut().head = pos;
                    buf.cursors.primary_mut().anchor = pos;
                    buf.cursors.primary_mut().sticky_col = None;
                }
                return;
            }
            let is_md = sec
                .language
                .as_deref()
                .is_some_and(|l| matches!(l, "markdown" | "md"));
            let tab_size = self.config.tab_size.max(1);
            let Some((start, end)) =
                motion::compute_fold_range(&self.active().rope, line, is_md, tab_size)
            else {
                return;
            };
            let clamped_start = start.max(sec.content_start_line());
            let clamped_end = end.min(sec.end_line());
            if clamped_end <= clamped_start {
                return;
            }
            let buf = self.active_mut();
            buf.add_fold(clamped_start, clamped_end);
            let pos = motion::line_first_non_blank(&buf.rope, clamped_start);
            buf.cursors.primary_mut().head = pos;
            buf.cursors.primary_mut().anchor = pos;
            buf.cursors.primary_mut().sticky_col = None;
            return;
        }

        let is_md = self.active_is_markdown();
        let tab_size = self.config.tab_size.max(1);
        let Some((start, end)) =
            motion::compute_fold_range(&self.active().rope, line, is_md, tab_size)
        else {
            return;
        };
        let buf = self.active_mut();
        buf.add_fold(start, end);
        // Move cursor onto the fold header line
        let pos = motion::line_first_non_blank(&buf.rope, start);
        buf.cursors.primary_mut().head = pos;
        buf.cursors.primary_mut().anchor = pos;
        buf.cursors.primary_mut().sticky_col = None;
    }

    pub(crate) fn open_fold_at_cursor(&mut self) {
        let line = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head)
            .0;
        self.active_mut().unfold_line(line);
    }

    pub(crate) fn close_all_folds(&mut self) {
        let active_id = self.active_buffer;
        if matches!(self.active().kind, BufferKind::Linked)
            && let Some(folds) = self.linked_views.get(&active_id).map(|st| {
                st.sections
                    .iter()
                    .filter_map(|s| {
                        let end = s.end_line();
                        (end > s.header_line).then_some((s.header_line, end))
                    })
                    .collect::<Vec<_>>()
            })
        {
            let buf = self.active_mut();
            buf.clear_folds();
            for (s, e) in folds {
                buf.add_fold(s, e);
            }
            let line = buf.cursor_line_col(buf.cursors.primary().head).0;
            if let Some((s, _)) = buf.fold_containing(line) {
                let pos = motion::line_start_char(&buf.rope, s);
                buf.cursors.primary_mut().head = pos;
                buf.cursors.primary_mut().anchor = pos;
                buf.cursors.primary_mut().sticky_col = None;
            }
            return;
        }
        let is_md = self.active_is_markdown();
        let tab_size = self.config.tab_size.max(1);
        let folds = motion::compute_top_level_folds(&self.active().rope, is_md, tab_size);
        let buf = self.active_mut();
        buf.clear_folds();
        for (s, e) in folds {
            buf.add_fold(s, e);
        }
        let line = buf.cursor_line_col(buf.cursors.primary().head).0;
        if let Some((s, _)) = buf.fold_containing(line) {
            let pos = motion::line_first_non_blank(&buf.rope, s);
            buf.cursors.primary_mut().head = pos;
            buf.cursors.primary_mut().anchor = pos;
            buf.cursors.primary_mut().sticky_col = None;
        }
    }

    pub(crate) fn open_all_folds(&mut self) {
        self.active_mut().clear_folds();
    }

    pub(crate) fn toggle_all_folds(&mut self) {
        if self.active().folded_ranges.is_empty() {
            self.close_all_folds();
        } else {
            self.open_all_folds();
        }
    }

    /// Opens URL, file, or directory under cursor (or visual selection) using the OS default
    /// handler (`start` on Windows, `open` on macOS, `xdg-open` on Linux).
    pub(crate) fn open_target_externally(&mut self) {
        let selection = if matches!(
            self.mode,
            Mode::Visual | Mode::VisualLine | Mode::VisualBlock
        ) {
            let text = self.visual_primary_selection_text();
            self.mode = Mode::Normal;
            self.active_mut().cursors.collapse_selections();
            Some(text)
        } else {
            None
        };

        let Some(target) = self.resolve_gx_target(selection.as_deref()) else {
            self.status_message = "gx: no URL, file, or directory under cursor".into();
            return;
        };

        let (prog, args) = os_open_command(&target);
        match std::process::Command::new(prog)
            .args(&args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            Ok(_) => {
                self.status_message = format!("Opened: {target}");
            }
            Err(e) => {
                self.status_message = format!("gx failed ({prog}): {e}");
            }
        }
    }

    pub(crate) fn resolve_gx_target(&self, selection: Option<&str>) -> Option<String> {
        if selection.is_none()
            && let BufferKind::Image(path) = &self.active().kind
        {
            return path.exists().then(|| path.to_string_lossy().into_owned());
        }
        if selection.is_none() && matches!(self.active().kind, BufferKind::Oil(_)) {
            if self.archive_views.contains_key(&self.active_buffer) {
                return None;
            }
            let buf = self.active();
            let pos = buf.cursors.primary().head.min(buf.rope.len_chars());
            let line_idx = buf.rope.char_to_line(pos);
            let text = buf.text();
            let (path, _) = self
                .oil_views
                .get(&self.active_buffer)?
                .path_at_line(&text, line_idx)?;
            return path.exists().then(|| path.to_string_lossy().into_owned());
        }

        let base = self
            .active()
            .kind
            .file_path()
            .and_then(|p| p.parent().map(PathBuf::from))
            .unwrap_or_else(|| self.workspace_root.clone());

        if let Some(sel) = selection {
            let trimmed = strip_matching_quotes(sel.trim());
            if trimmed.is_empty() {
                return None;
            }
            if let Some(url) = normalize_url_candidate(trimmed) {
                return Some(url);
            }
            let expanded = crate::config::expand_path_vars(Path::new(trimmed));
            if let Some(existing) = resolve_existing_gf_path(&expanded, &base, &self.workspace_root)
            {
                return Some(existing.to_string_lossy().into_owned());
            }
            return None;
        }

        let buf = self.active();
        let pos = buf.cursors.primary().head.min(buf.rope.len_chars());
        let line_idx = buf.rope.char_to_line(pos);
        let line_start = buf.rope.line_to_char(line_idx);
        let line_str = buf.rope.line(line_idx).to_string();
        let col = pos.saturating_sub(line_start);

        if let Some(url) = extract_url_at(&line_str, col) {
            return Some(url);
        }

        let (candidates, _) = extract_gf_candidates(&line_str, col);
        for raw in &candidates {
            if let Some(url) = normalize_url_candidate(raw) {
                return Some(url);
            }
            let exact_expanded = crate::config::expand_path_vars(Path::new(raw));
            if let Some(target) =
                resolve_existing_gf_path(&exact_expanded, &base, &self.workspace_root)
            {
                return Some(target.to_string_lossy().into_owned());
            }
            let (path_part, _) = split_path_and_location(raw);
            if path_part != raw {
                let expanded = crate::config::expand_path_vars(Path::new(path_part));
                if let Some(target) =
                    resolve_existing_gf_path(&expanded, &base, &self.workspace_root)
                {
                    return Some(target.to_string_lossy().into_owned());
                }
            }
        }
        None
    }

    pub(crate) async fn open_file_under_cursor(&mut self) {
        let is_visual = matches!(
            self.mode,
            Mode::Visual | Mode::VisualLine | Mode::VisualBlock
        );
        let (candidates, fallback_idx) = if is_visual {
            let raw_sel = if self.mode == Mode::VisualLine {
                let buf = self.active();
                let len = buf.rope.len_chars();
                let (s, e) = buf.cursors.primary().range();
                let sl = buf.rope.char_to_line(s.min(len));
                let el = buf.rope.char_to_line(e.min(len));
                let start = buf.rope.line_to_char(sl);
                let end = if el + 1 < buf.rope.len_lines() {
                    buf.rope.line_to_char(el + 1)
                } else {
                    len
                };
                buf.rope.slice(start..end).to_string()
            } else {
                self.visual_primary_selection_text()
            };
            self.mode = Mode::Normal;
            self.active_mut().cursors.collapse_selections();
            let trimmed = strip_matching_quotes(raw_sel.trim());
            if trimmed.is_empty() {
                return;
            }
            (vec![trimmed.to_string()], 0)
        } else {
            let buf = self.active();
            let pos = buf.cursors.primary().head.min(buf.rope.len_chars());
            let line_idx = buf.rope.char_to_line(pos);
            let line_start = buf.rope.line_to_char(line_idx);
            let line_str = buf.rope.line(line_idx).to_string();
            let col = pos.saturating_sub(line_start);
            extract_gf_candidates(&line_str, col)
        };

        if candidates.is_empty() {
            return;
        }

        let base = self
            .active()
            .kind
            .file_path()
            .and_then(|p| p.parent().map(PathBuf::from))
            .unwrap_or_else(|| self.workspace_root.clone());

        struct ParsedGfCandidate {
            raw_path: String,
            expanded_path: PathBuf,
            location: Option<(usize, Option<usize>)>,
        }

        let mut parsed = Vec::with_capacity(candidates.len());
        for raw in &candidates {
            let exact_expanded = crate::config::expand_path_vars(Path::new(raw));
            if let Some(target) =
                resolve_existing_gf_path(&exact_expanded, &base, &self.workspace_root)
            {
                let _ = self.open_path(&target).await;
                return;
            }
            let (path_part, location) = split_path_and_location(raw);
            let expanded = if path_part == raw {
                exact_expanded
            } else {
                crate::config::expand_path_vars(Path::new(path_part))
            };
            if location.is_some()
                && let Some(target) =
                    resolve_existing_gf_path(&expanded, &base, &self.workspace_root)
            {
                if let Some((line, col)) = location {
                    let _ = self.goto_path_location(&target, line, col).await;
                } else {
                    let _ = self.open_path(&target).await;
                }
                return;
            }
            parsed.push(ParsedGfCandidate {
                raw_path: path_part.to_string(),
                expanded_path: expanded,
                location,
            });
        }

        let primary = &parsed[fallback_idx.min(parsed.len() - 1)];

        // Fall back to fff file picker when the path isn't found directly on disk
        if let Some(fff) = &self.fff
            && let Some(query) = gf_fff_query(
                &primary.raw_path,
                &primary.expanded_path,
                &self.workspace_root,
            )
        {
            let current_file = self
                .active()
                .kind
                .file_path()
                .map(|p| p.to_string_lossy().into_owned());
            let matches = fff.find_files(&query, current_file.as_deref(), 100);
            if matches.len() == 1
                && let Some(path) = matches[0].path.clone()
            {
                if let Some((line, col)) = primary.location {
                    let _ = self.goto_path_location(&path, line, col).await;
                } else {
                    let _ = self.open_path(&path).await;
                }
                return;
            } else if matches.len() > 1 {
                self.open_finder_with_query(PickerKind::FindFiles, &query);
                if let Some(session) = &mut self.finder {
                    session.pending_location = primary.location;
                }
                return;
            }
        }

        let expanded_display = primary.expanded_path.display().to_string();
        if expanded_display != primary.raw_path {
            self.status_message = format!(
                "File not found: {expanded_display} (from {})",
                primary.raw_path
            );
        } else {
            self.status_message = format!("File not found: {expanded_display}");
        }
    }

    pub(crate) fn active_wrap_width(&self) -> Option<usize> {
        if self.config.wrap
            && !matches!(
                self.active().kind,
                BufferKind::Oil(_) | BufferKind::Quickfix
            )
        {
            Some(self.last_viewport_text_width.max(1))
        } else {
            None
        }
    }

    pub(crate) fn move_all_cursors<F>(&mut self, mut f: F)
    where
        F: FnMut(&ropey::Rope, &mut Cursor) -> usize,
    {
        let buf = self.active_mut();
        for c in buf.cursors.cursors_mut() {
            let new_head = f(&buf.rope, c);
            c.head = new_head;
            c.anchor = new_head;
            c.sticky_col = None;
        }
        let p = *buf.cursors.primary();
        buf.cursors.normalize(p);
    }

    pub(crate) fn move_all_cursors_keep_sticky<F>(&mut self, mut f: F)
    where
        F: FnMut(&ropey::Rope, &mut Cursor) -> usize,
    {
        let buf = self.active_mut();
        for c in buf.cursors.cursors_mut() {
            let new_head = f(&buf.rope, c);
            c.head = new_head;
            c.anchor = new_head;
        }
        let p = *buf.cursors.primary();
        buf.cursors.normalize(p);
    }

    pub(crate) fn match_bracket_in_active_buffer(&self, pos: usize) -> Option<usize> {
        let id = self.active_buffer;
        let rope = &self.active().rope;
        if let Some(st) = self.syntax_states.get(&id)
            && st.has_tree()
        {
            return st.match_bracket(rope, pos);
        }
        motion::match_bracket(rope, pos)
    }

    pub(crate) fn move_cursors_to_matching_bracket(&mut self, visual: bool) {
        let primary_before = self.active().cursors.primary().head;
        let targets: Vec<usize> = self
            .active()
            .cursors
            .cursors()
            .iter()
            .map(|c| {
                self.match_bracket_in_active_buffer(c.head)
                    .unwrap_or(c.head)
            })
            .collect();
        let primary_idx = self.active().cursors.primary_index();
        if targets.get(primary_idx).copied().unwrap_or(primary_before) != primary_before {
            self.record_current_jump();
        }
        let buf = self.active_mut();
        for (c, new_head) in buf.cursors.cursors_mut().iter_mut().zip(targets) {
            c.head = new_head;
            if !visual {
                c.anchor = new_head;
            }
            c.sticky_col = None;
        }
        if !visual {
            let p = *buf.cursors.primary();
            buf.cursors.normalize(p);
        }
    }
}

/// Lexically normalizes `.` and `..` path components without requiring the path to exist on disk.
pub(crate) fn strip_windows_verbatim_prefix(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(s) = path.to_str()
            && let Some(rest) = s.strip_prefix(r"\\?\")
        {
            let bytes = rest.as_bytes();
            if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
                return PathBuf::from(rest);
            }
        }
    }
    path.to_path_buf()
}

pub(crate) fn normalize_lexical_path(path: &Path) -> PathBuf {
    use std::path::Component;
    let stripped = strip_windows_verbatim_prefix(path);
    let mut out = PathBuf::new();
    for comp in stripped.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(comp);
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// Returns true if two paths refer to the same file (fast equality check with canonicalize fallback).
pub(crate) fn paths_match(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => normalize_lexical_path(a) == normalize_lexical_path(b),
    }
}

pub(crate) fn is_gf_path_char(c: char) -> bool {
    c.is_alphanumeric()
        || matches!(
            c,
            '/' | '\\' | '.' | '_' | '-' | '~' | '%' | '$' | '{' | '}' | ':' | '+' | '@' | '#'
        )
}

pub(crate) fn strip_matching_quotes(s: &str) -> &str {
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"'))
            || (s.starts_with('\'') && s.ends_with('\''))
            || (s.starts_with('`') && s.ends_with('`')))
    {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

pub(crate) fn is_windows_drive_prefix(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'/' | b'\\')
}

pub(crate) fn looks_like_explicit_path(s: &str) -> bool {
    s.starts_with('~')
        || s.starts_with('%')
        || s.starts_with('$')
        || s.starts_with('/')
        || s.starts_with('\\')
        || s.starts_with("./")
        || s.starts_with("../")
        || s.starts_with(".\\")
        || s.starts_with("..\\")
        || is_windows_drive_prefix(s)
}

pub(crate) fn clean_unquoted_gf_token(raw: &str) -> &str {
    let mut s = raw.trim_end_matches(':');
    while let Some(rest) = s.strip_prefix('{') {
        s = rest;
    }
    while s.ends_with('}') && s.matches('}').count() > s.matches("${").count() {
        s = &s[..s.len() - 1];
    }
    s.trim_end_matches(':')
}

pub(crate) fn find_enclosing_quoted_span(chars: &[char], col: usize) -> Option<(usize, usize)> {
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        let is_quote = match ch {
            '"' | '`' => true,
            '\'' => i == 0 || !chars[i - 1].is_alphanumeric(),
            _ => false,
        };
        if is_quote {
            let start = i;
            let mut j = i + 1;
            while j < chars.len() {
                if ch != '`' && chars[j] == '\\' && j + 1 < chars.len() && chars[j + 1] == ch {
                    j += 2;
                    continue;
                }
                if chars[j] == ch {
                    if col >= start && col <= j && start + 1 < j {
                        return Some((start + 1, j));
                    }
                    i = j + 1;
                    break;
                }
                j += 1;
            }
            if j >= chars.len() {
                i = start + 1;
            }
        } else {
            i += 1;
        }
    }
    None
}

/// Extracts ordered candidate file path strings under `col` in `line`, along with
/// the preferred index to use for `fff` fallback / error reporting if none exist on disk.
pub(crate) fn extract_gf_candidates(line: &str, col: usize) -> (Vec<String>, usize) {
    let trimmed_line = line.trim_end_matches(['\r', '\n']);
    let chars: Vec<char> = trimmed_line.chars().collect();
    if chars.is_empty() {
        return (Vec::new(), 0);
    }

    let quoted = find_enclosing_quoted_span(&chars, col).and_then(|(qs, qe)| {
        let inner = chars[qs..qe].iter().collect::<String>();
        let trimmed = inner.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    });

    let unquoted = if col < chars.len() && is_gf_path_char(chars[col]) {
        let mut s = col;
        while s > 0 && is_gf_path_char(chars[s - 1]) {
            s -= 1;
        }
        let mut e = col;
        while e < chars.len() && is_gf_path_char(chars[e]) {
            e += 1;
        }
        let raw: String = chars[s..e].iter().collect();
        let cleaned = clean_unquoted_gf_token(&raw);
        if cleaned.is_empty() {
            None
        } else {
            Some(cleaned.to_string())
        }
    } else {
        None
    };

    let mut out = Vec::new();
    let mut fallback_idx = 0;

    match (quoted, unquoted) {
        (Some(q), Some(u)) if q != u => {
            let prefer_unquoted_fallback =
                q.chars().any(char::is_whitespace) && !looks_like_explicit_path(&q);
            out.push(q);
            out.push(u);
            if prefer_unquoted_fallback {
                fallback_idx = 1;
            }
        }
        (Some(q), _) => out.push(q),
        (None, Some(u)) => out.push(u),
        (None, None) => return (out, 0),
    }

    // Handle `prefix:path` (e.g. `file:~/foo.txt` or `error:src/main.rs:10`) without breaking `C:\...`
    let extra: Vec<String> = out
        .iter()
        .filter_map(|cand| {
            if is_windows_drive_prefix(cand) {
                return None;
            }
            let (_, rest) = cand.split_once(':')?;
            let rest = rest.trim();
            if !rest.is_empty()
                && !rest.bytes().all(|b| b.is_ascii_digit())
                && (looks_like_explicit_path(rest) || rest.contains('/') || rest.contains('\\'))
            {
                Some(rest.to_string())
            } else {
                None
            }
        })
        .collect();
    for item in extra {
        if !out.contains(&item) {
            out.push(item);
        }
    }

    (out, fallback_idx)
}

/// Parses optional trailing `:line` or `:line:col` (1-based) from a path reference,
/// returning `(path_part, Some((line_0based, col_0based)))` while preserving Windows drive letters.
pub(crate) fn split_path_and_location(raw: &str) -> (&str, Option<(usize, Option<usize>)>) {
    let trimmed = raw.trim_end_matches(':');
    let Some((before_last, last)) = trimmed.rsplit_once(':') else {
        return (trimmed, None);
    };
    if last.is_empty() || !last.bytes().all(|b| b.is_ascii_digit()) {
        return (trimmed, None);
    }
    if before_last.is_empty()
        || (before_last.len() == 1 && before_last.as_bytes()[0].is_ascii_alphabetic())
    {
        return (trimmed, None);
    }
    let Ok(n1) = last.parse::<usize>() else {
        return (trimmed, None);
    };
    if let Some((before_prev, prev)) = before_last.rsplit_once(':')
        && !before_prev.is_empty()
        && !(before_prev.len() == 1 && before_prev.as_bytes()[0].is_ascii_alphabetic())
        && !prev.is_empty()
        && prev.bytes().all(|b| b.is_ascii_digit())
        && let Ok(line_1based) = prev.parse::<usize>()
    {
        return (
            before_prev,
            Some((line_1based.saturating_sub(1), Some(n1.saturating_sub(1)))),
        );
    }
    (before_last, Some((n1.saturating_sub(1), None)))
}

pub(crate) fn resolve_existing_gf_path(
    expanded: &Path,
    base: &Path,
    workspace_root: &Path,
) -> Option<PathBuf> {
    let try_one = |p: &Path| -> Option<PathBuf> {
        if p.is_absolute() {
            p.exists().then(|| p.to_path_buf())
        } else {
            let rel_base = base.join(p);
            if rel_base.exists() {
                return Some(rel_base);
            }
            let rel_root = workspace_root.join(p);
            if rel_root.exists() {
                return Some(rel_root);
            }
            None
        }
    };

    if let Some(found) = try_one(expanded) {
        return Some(found);
    }

    #[cfg(not(windows))]
    if let Some(s) = expanded.to_str()
        && s.contains('\\')
    {
        let normalized = s.replace('\\', "/");
        if let Some(found) = try_one(Path::new(&normalized)) {
            return Some(found);
        }
    }

    None
}

pub(crate) fn gf_fff_query(
    _raw_path: &str,
    expanded_path: &Path,
    workspace_root: &Path,
) -> Option<String> {
    if expanded_path.is_absolute() {
        let norm_exp = normalize_lexical_path(expanded_path);
        let norm_root = normalize_lexical_path(workspace_root);
        let rel = norm_exp.strip_prefix(&norm_root).ok().or_else(|| {
            std::fs::canonicalize(workspace_root)
                .ok()
                .and_then(|canon_root| norm_exp.strip_prefix(&canon_root).ok())
        });
        return rel.and_then(|r| {
            let s = r.to_string_lossy().replace('\\', "/");
            if s.is_empty() { None } else { Some(s) }
        });
    }
    let s = expanded_path.to_string_lossy().replace('\\', "/");
    if s.is_empty() || s.contains('%') || s.contains('$') {
        None
    } else {
        Some(s)
    }
}

/// Parses `:[range]s<delim>pat[<delim>rep[<delim>flags]]` (e.g. `:s/a/b/g`, `:%s/a/b/g`,
/// `:'<,'>s/a/b/g`, `:3,10s/a/b/g`), including partial input while typing for live highlighting.
pub(crate) fn os_open_command(target: &str) -> (&'static str, Vec<String>) {
    #[cfg(target_os = "windows")]
    {
        (
            "cmd",
            vec![
                "/C".into(),
                "start".into(),
                String::new(),
                target.to_string(),
            ],
        )
    }
    #[cfg(target_os = "macos")]
    {
        ("open", vec![target.to_string()])
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        ("xdg-open", vec![target.to_string()])
    }
}

pub(crate) fn normalize_url_candidate(raw: &str) -> Option<String> {
    let trimmed = strip_matching_quotes(raw.trim());
    if trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("ftp://")
        || trimmed.starts_with("mailto:")
        || trimmed.starts_with("file://")
    {
        Some(trimmed.to_string())
    } else if trimmed.starts_with("www.") && trimmed.len() > 4 {
        Some(format!("https://{trimmed}"))
    } else {
        None
    }
}

/// Extracts a URL under character column `col` in `line`, supporting plain URLs,
/// `www.*` links, balanced parentheses inside URLs, and Markdown `[label](url)` links.
pub(crate) fn extract_url_at(line: &str, col: usize) -> Option<String> {
    let line_clean = line.trim_end_matches(&['\r', '\n'][..]);
    let chars: Vec<(usize, char)> = line_clean.char_indices().collect();
    if chars.is_empty() {
        return None;
    }
    let byte_col = chars
        .get(col.min(chars.len() - 1))
        .map(|&(b, _)| b)
        .unwrap_or(0);

    // 1. Markdown link `[label](target)` containing cursor anywhere on `[label](target)`
    let mut search = 0usize;
    while let Some(rel_lb) = line_clean[search..].find('[') {
        let lb = search + rel_lb;
        if let Some(rel_mid) = line_clean[lb + 1..].find("](") {
            let mid = lb + 1 + rel_mid;
            let url_start = mid + 2;
            let mut depth = 1usize;
            let mut url_end = None;
            for (off, ch) in line_clean[url_start..].char_indices() {
                match ch {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            url_end = Some(url_start + off);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            if let Some(ue) = url_end {
                if byte_col >= lb && byte_col <= ue {
                    let inner = line_clean[url_start..ue].trim();
                    if let Some(url) = normalize_url_candidate(inner) {
                        return Some(url);
                    }
                }
                search = ue + 1;
                continue;
            }
        }
        search = lb + 1;
    }

    // 2. Scan whitespace/delimiter-bounded token around `col` for a URL prefix
    let is_url_break = |c: char| {
        c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '<' | '>' | '[' | ']' | '{' | '}')
    };
    let mut start_ci = col.min(chars.len() - 1);
    while start_ci > 0 && !is_url_break(chars[start_ci - 1].1) {
        start_ci -= 1;
    }
    let mut end_ci = col.min(chars.len() - 1);
    while end_ci + 1 < chars.len() && !is_url_break(chars[end_ci + 1].1) {
        end_ci += 1;
    }
    let tok_start = chars[start_ci].0;
    let tok_end = chars[end_ci].0 + chars[end_ci].1.len_utf8();
    let mut token = &line_clean[tok_start..tok_end];
    // Strip leading `(` if URL is wrapped like `(https://example.com)`
    while let Some(rest) = token.strip_prefix('(') {
        token = rest;
    }
    // Trim trailing sentence punctuation and unmatched `)`
    loop {
        if let Some(rest) = token.strip_suffix(')') {
            let opens = rest.chars().filter(|&c| c == '(').count();
            let closes = rest.chars().filter(|&c| c == ')').count();
            if closes >= opens {
                token = rest;
                continue;
            }
        }
        if let Some(rest) =
            token.strip_suffix(|c: char| matches!(c, '.' | ',' | ';' | ':' | '!' | '?'))
        {
            token = rest;
            continue;
        }
        break;
    }

    normalize_url_candidate(token)
}
