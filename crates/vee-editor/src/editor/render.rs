use super::*;

impl Editor {
    /// Ensures the viewport scroll follows the primary cursor (respecting `scrolloff`),
    /// refreshes viewport-only Tree-sitter highlights if needed, then renders all split windows to `surface`.
    pub fn render(&mut self, surface: &mut Surface) -> Option<(u16, u16)> {
        self.last_surface_size = (surface.width, surface.height);
        self.image_placements.clear();
        let bottom_chrome = if self.config.hide_cmdline { 1 } else { 2 };
        let content_h = surface.height.saturating_sub(bottom_chrome);
        let content_rect = Rect::new(0, 0, surface.width, content_h);

        // Keep active window bound to `self.active_buffer` (unless focused inside a floating cursor popup,
        // in which case the underlying window continues displaying the parent buffer).
        let popup_focused = self.cursor_popup.as_ref().is_some_and(|p| p.focused);
        if !popup_focused {
            self.windows.active_window_mut().buffer = self.active_buffer;
        }
        // Safety net: guarantee Normal-mode cursors never rest on `\n` or a phantom trailing line.
        self.clamp_normal_cursors();
        let active_win_id = self.windows.active;
        let (win_rects, separators) = self.windows.layout(content_rect);

        // Prepare scroll & viewport-scoped syntax highlights for each visible window
        let show_signcolumn = self.config.show_signcolumn;
        let show_line_numbers = self.config.show_line_numbers;
        let linked_line_numbers = self.config.linked_line_numbers;
        let linked_relative_line_numbers = self.config.linked_relative_line_numbers;
        let nerd_font = self.config.nerd_font;
        let wrap = self.config.wrap;
        let cfg_scrolloff = self.config.scrolloff;

        let mut visible_ranges: HashMap<BufferId, (usize, usize, usize, usize)> = HashMap::new();

        for &(win_id, rect) in &win_rects {
            let text_h = rect.height as usize;
            if text_h == 0 {
                continue;
            }
            let buf_id = self.windows.windows[&win_id].buffer;
            let Some(buf) = self.buffers.get_mut(&buf_id) else {
                continue;
            };
            let is_focused = win_id == active_win_id;
            if is_focused {
                self.last_viewport_height = text_h;
                // Cap scrolloff to `(text_h - 1) / 2` so top and bottom margins never overlap
                // (otherwise even/small splits oscillate `scroll_line` by 1 every frame).
                let scrolloff = cfg_scrolloff.min(text_h.saturating_sub(1) / 2);
                let (line, col) = buf.cursor_line_col(buf.cursors.primary().head);

                let is_oil = matches!(buf.kind, BufferKind::Oil(_));
                let is_qf = matches!(buf.kind, BufferKind::Quickfix);
                let is_linked = matches!(buf.kind, BufferKind::Linked);
                let sign_w: usize = if show_signcolumn && !is_qf { 2 } else { 0 };
                let render_lines = buf.line_count().max(line + 1).min(buf.rope.len_lines());
                let num_digits = if is_qf {
                    render_lines.to_string().len().max(2)
                } else {
                    render_lines.to_string().len().max(3)
                };
                let show_ln = if is_qf {
                    true
                } else if is_linked {
                    show_line_numbers || linked_line_numbers || linked_relative_line_numbers
                } else {
                    show_line_numbers
                };
                let linenr_w: usize = if show_ln { num_digits + 1 } else { 0 };
                let icon_w: usize = if is_oil && nerd_font { 3 } else { 0 };
                let gutter_w = sign_w + linenr_w + icon_w;
                let text_w = (rect.width as usize).saturating_sub(gutter_w).max(1);
                self.last_viewport_text_width = text_w;

                let buf_wraps = wrap && !is_oil && !is_qf && gutter_w < rect.width as usize;
                if !buf.folded_ranges.is_empty() {
                    let snapped = motion::snap_line_visible(&buf.folded_ranges, buf.scroll_line);
                    if snapped != buf.scroll_line {
                        buf.scroll_line = snapped;
                        buf.scroll_sub_row = 0;
                    }
                }
                if buf_wraps {
                    buf.scroll_col = 0;
                    let max_line_idx = buf.rope.len_lines().saturating_sub(1);
                    buf.scroll_line = buf.scroll_line.min(max_line_idx);
                    let cur_line_slice = buf.rope.line(line);
                    let cur_layout = motion::LineWrapLayout::for_line(cur_line_slice, text_w);
                    let cursor_sub = cur_layout.row_for_col(cur_line_slice, col, text_w, true);
                    let max_top_sub = if buf.scroll_line == line {
                        cur_layout.continuation_count().max(cursor_sub)
                    } else {
                        motion::LineWrapLayout::for_line(buf.rope.line(buf.scroll_line), text_w)
                            .continuation_count()
                    };
                    buf.scroll_sub_row = buf.scroll_sub_row.min(max_top_sub);

                    if (line, cursor_sub) < (buf.scroll_line, buf.scroll_sub_row) {
                        let (sl, ssub) = motion::step_visual_back_folded(
                            &buf.rope,
                            line,
                            cursor_sub,
                            scrolloff,
                            text_w,
                            &buf.folded_ranges,
                        );
                        buf.scroll_line = sl;
                        buf.scroll_sub_row = ssub;
                    } else {
                        let dist = motion::visual_rows_between_folded(
                            &buf.rope,
                            buf.scroll_line,
                            buf.scroll_sub_row,
                            line,
                            cursor_sub,
                            text_w,
                            text_h,
                            &buf.folded_ranges,
                        );
                        if dist < scrolloff {
                            let (sl, ssub) = motion::step_visual_back_folded(
                                &buf.rope,
                                line,
                                cursor_sub,
                                scrolloff,
                                text_w,
                                &buf.folded_ranges,
                            );
                            buf.scroll_line = sl;
                            buf.scroll_sub_row = ssub;
                        } else if dist + scrolloff >= text_h {
                            let target_dist = text_h.saturating_sub(1 + scrolloff);
                            let (sl, ssub) = motion::step_visual_back_folded(
                                &buf.rope,
                                line,
                                cursor_sub,
                                target_dist,
                                text_w,
                                &buf.folded_ranges,
                            );
                            buf.scroll_line = sl;
                            buf.scroll_sub_row = ssub;
                        }
                    }
                } else {
                    buf.scroll_sub_row = 0;
                    if line < buf.scroll_line {
                        buf.scroll_line =
                            motion::step_visible_lines_up(&buf.folded_ranges, line, scrolloff);
                    } else {
                        let dist = motion::visible_lines_between(
                            &buf.folded_ranges,
                            buf.scroll_line,
                            line,
                        );
                        if dist < scrolloff {
                            buf.scroll_line =
                                motion::step_visible_lines_up(&buf.folded_ranges, line, scrolloff);
                        } else if dist + scrolloff >= text_h {
                            let target_dist = text_h.saturating_sub(1 + scrolloff);
                            buf.scroll_line = motion::step_visible_lines_up(
                                &buf.folded_ranges,
                                line,
                                target_dist,
                            );
                        }
                    }
                    let conceal = if is_oil {
                        Self::oil_line_prefix_len(&buf.rope, line)
                    } else {
                        0
                    };
                    let visible_col = col.saturating_sub(conceal);
                    if visible_col < buf.scroll_col {
                        buf.scroll_col = visible_col;
                    } else if visible_col >= buf.scroll_col + text_w {
                        buf.scroll_col = (visible_col + 1).saturating_sub(text_w);
                    }
                }
                if let Some(w) = self.windows.windows.get_mut(&win_id) {
                    w.scroll_line = buf.scroll_line;
                    w.scroll_sub_row = buf.scroll_sub_row;
                    w.scroll_col = buf.scroll_col;
                }
            }
        }

        // Compute union visible line & byte range per buffer AFTER scroll adjustment.
        // Giant lines (> VIRTUAL_WRAP_LINE_THRESHOLD) slice strictly to the visible virtual
        // rows / columns so Tree-sitter never highlights megabytes of off-screen single-line text.
        for &(win_id, rect) in &win_rects {
            let text_h = rect.height as usize;
            if text_h == 0 {
                continue;
            }
            let buf_id = self.windows.windows[&win_id].buffer;
            let Some(buf) = self.buffers.get(&buf_id) else {
                continue;
            };
            let start_line = buf.scroll_line.min(buf.rope.len_lines().saturating_sub(1));
            let end_line = motion::end_line_for_visible_rows(
                &buf.folded_ranges,
                start_line,
                text_h,
                buf.rope.len_lines(),
            );
            let is_oil = matches!(buf.kind, BufferKind::Oil(_));
            let is_qf = matches!(buf.kind, BufferKind::Quickfix);
            let is_linked = matches!(buf.kind, BufferKind::Linked);
            let sign_w: usize = if show_signcolumn && !is_qf { 2 } else { 0 };
            let render_lines = buf.line_count().min(buf.rope.len_lines());
            let num_digits = if is_qf {
                render_lines.to_string().len().max(2)
            } else {
                render_lines.to_string().len().max(3)
            };
            let show_ln = if is_qf {
                true
            } else if is_linked {
                show_line_numbers || linked_line_numbers || linked_relative_line_numbers
            } else {
                show_line_numbers
            };
            let linenr_w: usize = if show_ln { num_digits + 1 } else { 0 };
            let icon_w: usize = if is_oil && nerd_font { 3 } else { 0 };
            let gutter_w = sign_w + linenr_w + icon_w;
            let text_w = (rect.width as usize).saturating_sub(gutter_w).max(1);
            let buf_wraps = wrap && !is_oil && !is_qf && gutter_w < rect.width as usize;
            let (start_byte, end_byte) =
                visible_viewport_byte_range(buf, start_line, end_line, text_w, text_h, buf_wraps);
            visible_ranges
                .entry(buf_id)
                .and_modify(|(sl, el, sb, eb)| {
                    *sl = (*sl).min(start_line);
                    *el = (*el).max(end_line);
                    *sb = (*sb).min(start_byte);
                    *eb = (*eb).max(end_byte);
                })
                .or_insert((start_line, end_line, start_byte, end_byte));
        }

        let active_vis_chars =
            visible_ranges
                .get(&self.active_buffer)
                .and_then(|&(_, _, sb, eb)| {
                    let buf = self.buffers.get(&self.active_buffer)?;
                    let sc = buf.rope.byte_to_char(sb.min(buf.rope.len_bytes()));
                    let ec = buf.rope.byte_to_char(eb.min(buf.rope.len_bytes()));
                    Some((sc, ec))
                });

        // Lazily highlight the union visible viewport byte range per buffer when version/range changed.
        for (buf_id, (start_line, end_line, start_byte, end_byte)) in visible_ranges {
            let Some(buf) = self.buffers.get_mut(&buf_id) else {
                continue;
            };
            let key = (buf.version, start_byte, end_byte);
            if self.highlight_cache.get(&buf_id) != Some(&key) {
                if let Some(state) = self.syntax_states.get_mut(&buf_id) {
                    buf.highlights = state.highlights_in_range(
                        &buf.rope,
                        &self.syntax_registry,
                        start_byte..end_byte,
                    );
                } else if matches!(
                    self.buffers.get(&buf_id).map(|b| &b.kind),
                    Some(BufferKind::Quickfix)
                ) {
                    self.refresh_quickfix_highlights(buf_id, start_line, end_line);
                } else if matches!(
                    self.buffers.get(&buf_id).map(|b| &b.kind),
                    Some(BufferKind::Linked)
                ) {
                    self.refresh_linked_highlights(buf_id, start_line, end_line);
                } else {
                    self.refresh_git_buffer_highlights(buf_id);
                }
                self.highlight_cache.insert(buf_id, key);
            }
        }

        surface.clear(self.theme.normal);

        let cmdline = match self.mode {
            Mode::Command(CmdKind::Ex) => Some(format!(":{}", self.cmd_input)),
            Mode::Command(CmdKind::SearchForward) => Some(format!("/{}", self.cmd_input)),
            Mode::Command(CmdKind::SearchBackward) => Some(format!("?{}", self.cmd_input)),
            Mode::Command(CmdKind::HopPattern { .. }) => Some(format!("Hop /{}", self.cmd_input)),
            Mode::Command(CmdKind::MulticursorMatch { .. }) => {
                Some(format!("Match: {}", self.cmd_input))
            }
            _ => None,
        };

        let hop_hints: Vec<HopHint> = self
            .hop
            .as_ref()
            .map(|session| {
                session
                    .targets
                    .iter()
                    .filter_map(|t| {
                        let rem = t.label.strip_prefix(&session.typed)?;
                        Some(HopHint {
                            line: t.line,
                            col: t.col,
                            label: rem.to_string(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        let relative_path = if let Some(svg_src) = self.svg_preview_sources.get(&self.active_buffer)
        {
            Some(format!("{} [svg preview]", svg_src.display_name))
        } else {
            match &self.active().kind {
                BufferKind::File(path) | BufferKind::Image(path) => {
                    vee_core::path::strip_prefix_normalized(path, &self.workspace_root)
                        .map(|p| vee_core::path::display_path(&p))
                }
                BufferKind::Oil(dir) => {
                    vee_core::path::strip_prefix_normalized(dir, &self.workspace_root).map(|p| {
                        let s = vee_core::path::display_path(&p);
                        if s.is_empty() {
                            "oil://.".to_string()
                        } else {
                            format!("oil://{s}")
                        }
                    })
                }
                BufferKind::Linked => self.linked_views.get(&self.active_buffer).map(|st| {
                    let cur_line = self
                        .active()
                        .cursor_line_col(self.active().cursors.primary().head)
                        .0;
                    let count = st.sections.len();
                    let noun = if count == 1 { "file" } else { "files" };
                    match st.section_at_line(cur_line) {
                        Some(sec) => format!("Linked ({count} {noun}) › {}", sec.display_path),
                        None => format!("Linked ({count} {noun})"),
                    }
                }),
                _ => None,
            }
        };
        let lsp_clients: Vec<String> = if self.lsp_clients.is_empty() {
            Vec::new()
        } else {
            let resolved_active_servers = self.resolved_servers_for_buffer(self.active_buffer);
            self.clients_for_buffer(self.active_buffer)
                .into_iter()
                .map(|(key, _)| {
                    resolved_active_servers
                        .iter()
                        .find(|b| b.server.id == key.server_id)
                        .map(|b| b.server.display_name.clone())
                        .or_else(|| self.lsp_server_display_names.get(&key.server_id).cloned())
                        .unwrap_or(key.server_id)
                })
                .collect()
        };

        let mut highlight_ranges = Vec::new();
        if let Some((bid, ranges, expires_at)) = &self.yank_highlight {
            if std::time::Instant::now() < *expires_at {
                if *bid == self.active_buffer {
                    highlight_ranges.extend(ranges.iter().copied());
                }
            } else {
                self.yank_highlight = None;
            }
        }

        let search_count = self.active_search_count();
        let in_search_prompt = matches!(
            self.mode,
            Mode::Command(
                CmdKind::SearchForward | CmdKind::SearchBackward | CmdKind::MulticursorMatch { .. }
            )
        );
        let mut search_highlight_ranges = Vec::new();
        if !self.incsearch_matches.is_empty() {
            let slice = slice_visible_ranges(&self.incsearch_matches, active_vis_chars);
            if in_search_prompt {
                search_highlight_ranges.extend_from_slice(slice);
            } else {
                highlight_ranges.extend_from_slice(slice);
            }
        } else if self.config.hlsearch
            && self.search_active
            && !in_search_prompt
            && let Some(cache) = self
                .active_search_cache
                .as_ref()
                .filter(|c| c.buffer_id == self.active_buffer)
        {
            search_highlight_ranges
                .extend_from_slice(slice_visible_ranges(&cache.matches, active_vis_chars));
        }

        if let Pending::SurroundChangeRepl { spans, .. } = &self.pending {
            for span in spans {
                highlight_ranges.push((span.open_start, span.open_end));
                highlight_ranges.push((span.close_start, span.close_end));
            }
        }

        let push_indicator = self.git_push_indicator();
        self.last_git_spinner_frame = self
            .git_active_jobs
            .values()
            .next()
            .map(|state| ((state.started_at.elapsed().as_millis() / 80) as usize) % 10);
        let display_git_branch = match (&self.git_branch, &push_indicator) {
            (Some(b), Some(ind)) => Some(format!("{b} {ind}")),
            (None, Some(ind)) => Some(ind.clone()),
            (b, None) => b.clone(),
        };
        let display_status_message = if let Some(ref ind) = push_indicator {
            if self.status_message.is_empty() || self.status_message.starts_with("Pushing") {
                ind.clone()
            } else {
                self.status_message.clone()
            }
        } else {
            self.status_message.clone()
        };

        let (ex_is_visual, ex_is_visual_line, visual_selections) =
            match self.ex_cmdline_visual_highlight() {
                Some((true, ranges)) => (false, true, Some(ranges)),
                Some((false, ranges)) => (true, false, Some(ranges)),
                None => (false, false, None),
            };
        let search_visual_kind = if matches!(
            self.mode,
            Mode::Command(CmdKind::SearchForward | CmdKind::SearchBackward)
        ) {
            self.search_origin.as_ref().and_then(|o| o.visual_kind)
        } else {
            None
        };

        let mut opts = ViewportOptions {
            show_line_numbers: self.config.show_line_numbers,
            relative_line_numbers: self.config.relative_line_numbers,
            linked_line_numbers: self.config.linked_line_numbers,
            linked_relative_line_numbers: self.config.linked_relative_line_numbers,
            show_signcolumn: self.config.show_signcolumn,
            nerd_font: self.config.nerd_font,
            list_chars: self.config.listchars.to_options(),
            indent_guides: self.config.indent.to_options(self.config.tab_size),
            virtual_text: self.config.virtual_text.to_options(),
            document_color: self.config.lsp.document_color.to_options(),
            mode_name: self.mode.label().to_string(),
            is_visual: ex_is_visual
                || matches!(
                    search_visual_kind,
                    Some(VisualKind::Char | VisualKind::Block)
                )
                || matches!(
                    self.mode,
                    Mode::Visual
                        | Mode::VisualBlock
                        | Mode::Command(CmdKind::MulticursorMatch {
                            visual_kind: VisualKind::Char | VisualKind::Block
                        })
                ),
            is_visual_line: ex_is_visual_line
                || matches!(search_visual_kind, Some(VisualKind::Line))
                || matches!(
                    self.mode,
                    Mode::VisualLine
                        | Mode::Command(CmdKind::MulticursorMatch {
                            visual_kind: VisualKind::Line
                        })
                ),
            visual_selections,
            is_insert: self.mode == Mode::Insert,
            wrap: self.config.wrap,
            git_branch: display_git_branch,
            status_message: display_status_message,
            cmdline,
            hop_hints,
            hop_dim_unmatched: self.config.hop.dim_unmatched,
            highlight_ranges,
            search_highlight_ranges,
            substitute_previews: if self.mode == Mode::Command(CmdKind::Ex) {
                self.substitute_previews.clone()
            } else {
                Vec::new()
            },
            active_count: self.active_count(),
            search_count,
            relative_path,
            lsp_clients,
            hide_cmdline: self.config.hide_cmdline,
            lualine: self.config.lualine.to_options(),
            quickfix: None,
            linked: None,
            oil_new_lines: None,
            oil_broken_symlink_lines: None,
        };

        let cmdline_cursor = opts.cmdline.as_ref().map(|_| {
            let prefix_len = match self.mode {
                Mode::Command(CmdKind::HopPattern { .. }) => 5, // "Hop /"
                Mode::Command(CmdKind::MulticursorMatch { .. }) => 7, // "Match: "
                _ => 1,                                         // ":", "/", "?"
            };
            let cx = ((prefix_len + self.cmd_cursor.min(self.cmd_input.chars().count())) as u16)
                .min(surface.width.saturating_sub(1));
            (cx, surface.height.saturating_sub(1))
        });

        let mut cursor_pos = None;
        for &(win_id, rect) in &win_rects {
            let buf_id = self.windows.windows[&win_id].buffer;
            let Some(buf) = self.buffers.get(&buf_id) else {
                continue;
            };
            let is_focused = win_id == active_win_id;
            opts.quickfix = if matches!(buf.kind, BufferKind::Quickfix) {
                let max_fn_w = self
                    .config
                    .quickfix
                    .max_filename_width
                    .min((rect.width as usize / 4).max(12));
                Some(
                    self.quickfix
                        .viewport_data(max_fn_w, self.config.quickfix.vert_border_char()),
                )
            } else {
                None
            };
            opts.linked = if matches!(buf.kind, BufferKind::Linked) {
                self.linked_views
                    .get(&buf_id)
                    .map(LinkedBufferState::viewport_data)
            } else {
                None
            };
            if matches!(buf.kind, BufferKind::Oil(_))
                && let Some(view) = self.oil_views.get(&buf_id)
            {
                if buf.dirty {
                    let buf_text = buf.text();
                    opts.oil_new_lines = Some(view.unsaved_line_indices(&buf_text));
                    let broken = view.broken_symlink_line_indices(&buf_text);
                    opts.oil_broken_symlink_lines = (!broken.is_empty()).then_some(broken);
                } else {
                    opts.oil_new_lines = None;
                    opts.oil_broken_symlink_lines = view.broken_symlink_line_indices_clean();
                }
            } else {
                opts.oil_new_lines = None;
                opts.oil_broken_symlink_lines = None;
            }
            if opts.indent_guides.enabled
                && matches!(buf.kind, BufferKind::File(_) | BufferKind::Scratch(_))
            {
                let unit =
                    crate::features::autopairs::detect_indent_unit(&buf.rope, self.config.tab_size);
                opts.indent_guides.indent_width = if unit == "\t" { 1 } else { unit.len().max(1) };
                opts.indent_guides.active_scope = if opts.indent_guides.scope_enabled
                    && (is_focused || !opts.indent_guides.scope_only_current)
                {
                    self.syntax_states.get(&buf_id).and_then(|st| {
                        let (line, col) = buf.cursor_line_col(buf.cursors.primary().head);
                        st.indent_scope_at(&buf.rope, line, col)
                            .map(|(from, to, indent)| IndentScope { from, to, indent })
                    })
                } else {
                    None
                };
            } else {
                opts.indent_guides.active_scope = None;
            }
            let pos = render_buffer_in_rect(surface, rect, buf, &self.theme, &opts, is_focused);
            if is_focused {
                cursor_pos = pos;
            }
        }
        for sep in &separators {
            render_split_separator(surface, sep.x, sep.y, sep.len, sep.vertical, &self.theme);
        }
        opts.linked = if matches!(self.active().kind, BufferKind::Linked) {
            self.linked_views
                .get(&self.active_buffer)
                .map(LinkedBufferState::viewport_data)
        } else {
            None
        };
        render_statusline_and_cmdline(surface, self.active(), &self.theme, &opts);

        if let Some(overlay) = &self.overlay {
            if self.image_capabilities.supports_images()
                && let Overlay::Finder { layout, .. } = overlay
                && let Some(session) = &self.finder
                && let Some(item) = session.filtered.get(session.selected)
                && let Some(path) = &item.path
                && is_image_path(path)
                && path.is_file()
                && let Some(inner) =
                    finder_preview_inner_rect(surface.width, surface.height, layout)
            {
                let header_rows: u16 = if inner.height >= 4 {
                    2
                } else if inner.height >= 2 {
                    1
                } else {
                    0
                };
                if inner.height > header_rows {
                    self.image_placements.push(ImagePlacementRequest {
                        key: u64::MAX,
                        path: path.clone(),
                        area: CellRect::new(
                            inner.x,
                            inner.y + header_rows,
                            inner.width,
                            inner.height - header_rows,
                        ),
                        zoom: 1.0,
                    });
                }
            }
            return render_overlay(surface, overlay, &self.theme);
        }

        if self.mode == Mode::Insert
            && let Some(cmp) = &self.cmp
            && !cmp.items.is_empty()
        {
            let (ax, ay) = cursor_pos.unwrap_or((0, 0));
            let (cur_line, cur_col) = self
                .active()
                .cursor_line_col(self.active().cursors.primary().head);
            let pinned_x = if cur_line == cmp.anchor_line {
                ax.saturating_sub(cur_col.saturating_sub(cmp.anchor_col) as u16)
            } else {
                ax
            };
            let cmp_overlay = Overlay::Completion {
                items: cmp.to_overlay_items(),
                selected: cmp.selected,
                prefix: cmp.prefix.clone(),
                anchor_x: pinned_x,
                anchor_y: ay,
            };
            let _ = render_overlay(surface, &cmp_overlay, &self.theme);
        }

        if let Some(popup) = self.cursor_popup.clone() {
            let (ax, ay) = cursor_pos.unwrap_or((0, 0));
            if let Some(pbuf) = self.buffers.get_mut(&popup.buffer_id) {
                let rect = cursor_popup_rect(
                    surface.width,
                    surface.height,
                    bottom_chrome,
                    pbuf,
                    &popup.title,
                    popup.focused,
                    ax,
                    ay,
                );
                let inner_h = rect.height.saturating_sub(2) as usize;
                let inner_w = rect.width.saturating_sub(2) as usize;
                if popup.focused && inner_h > 0 && inner_w > 0 {
                    let (pline, pcol) = pbuf.cursor_line_col(pbuf.cursors.primary().head);
                    if pline < pbuf.scroll_line {
                        pbuf.scroll_line = pline;
                    } else if pline >= pbuf.scroll_line + inner_h {
                        pbuf.scroll_line = pline + 1 - inner_h;
                    }
                    if pcol < pbuf.scroll_col {
                        pbuf.scroll_col = pcol;
                    } else if pcol >= pbuf.scroll_col + inner_w {
                        pbuf.scroll_col = pcol + 1 - inner_w;
                    }
                }
                let popup_cursor = render_cursor_popup(
                    surface,
                    pbuf,
                    &popup.title,
                    ax,
                    ay,
                    popup.focused,
                    popup.border,
                    &self.theme,
                    bottom_chrome,
                );
                if popup.focused {
                    cursor_pos = popup_cursor;
                }
            }
        }

        let wk = self.active_which_key();
        self.which_key_rendered = wk.is_some();
        if let Some(wk) = wk {
            render_which_key(surface, &wk, &self.theme, bottom_chrome);
        }

        let cmd_sugg_vis = self.cmdline_suggestions_visible();
        self.cmd_suggestions_rendered = cmd_sugg_vis;
        if cmd_sugg_vis {
            render_cmdline_suggestions(
                surface,
                &self.cmd_suggestions,
                self.cmd_suggestion_idx,
                &self.theme,
                bottom_chrome,
            );
        }

        let toasts = self.active_notification_toasts();
        if !toasts.is_empty() {
            render_notifications(
                surface,
                &toasts,
                &self.theme,
                bottom_chrome,
                BorderStyle::Rounded,
            );
        }

        if self.image_capabilities.supports_images() {
            let blocked_by_popup = self.cursor_popup.is_some()
                || self.active_which_key().is_some()
                || self.cmdline_suggestions_visible()
                || (self.mode == Mode::Insert
                    && self.cmp.as_ref().is_some_and(|c| !c.items.is_empty()));
            if !blocked_by_popup {
                let toast_area = if !toasts.is_empty() {
                    let th = ((toasts.len() as u16) * 4).min(content_h);
                    let tw = 46u16.min(surface.width);
                    Some(CellRect::new(
                        surface.width.saturating_sub(tw),
                        content_h.saturating_sub(th),
                        tw,
                        th,
                    ))
                } else {
                    None
                };
                for &(win_id, rect) in &win_rects {
                    let buf_id = self.windows.windows[&win_id].buffer;
                    if let Some(buf) = self.buffers.get(&buf_id)
                        && let BufferKind::Image(path) = &buf.kind
                        && buf.rope.len_bytes() == 0
                    {
                        let area = CellRect::new(rect.x, rect.y, rect.width, rect.height);
                        if toast_area.is_some_and(|ta| ta.intersects(area)) {
                            continue;
                        }
                        let zoom = self.image_zooms.get(&buf_id).copied().unwrap_or(1.0);
                        self.image_placements.push(ImagePlacementRequest {
                            key: (win_id.0 as u64).saturating_add(1),
                            path: path.clone(),
                            area,
                            zoom,
                        });
                    }
                }
            }
        }

        cmdline_cursor.or(cursor_pos)
    }

    // ========================================================================
    // Notifications & Standalone Tree-sitter Manager (`:treesitter`)
    // ========================================================================
}

/// Computes the byte range `(start_byte, end_byte)` visible in a window displaying `buf`
/// with text area `text_w x text_h` (wrapped or unwrapped).
///
/// Slices a sorted non-overlapping list of `[start, end)` char ranges to those intersecting
/// `vis` (`[vis_start, vis_end)`) in O(log N), preventing O(matches * cells) viewport scans.
fn slice_visible_ranges(
    ranges: &[(usize, usize)],
    vis: Option<(usize, usize)>,
) -> &[(usize, usize)] {
    match vis {
        Some((vc_s, vc_e)) => {
            let lo = ranges.partition_point(|&(_, e)| e <= vc_s);
            let hi = ranges.partition_point(|&(s, _)| s < vc_e);
            &ranges[lo.min(hi)..hi]
        }
        None => ranges,
    }
}

/// For giant lines (`> motion::VIRTUAL_WRAP_LINE_THRESHOLD`), slices strictly to the visible
/// virtual wrapped rows or visible horizontal columns (+ 512B context pad) so Tree-sitter
/// highlights only the visible screen window instead of megabytes of a single line.
pub(crate) fn visible_viewport_byte_range(
    buf: &Buffer,
    start_line: usize,
    end_line: usize,
    text_w: usize,
    text_h: usize,
    buf_wraps: bool,
) -> (usize, usize) {
    let total_lines = buf.rope.len_lines();
    let total_bytes = buf.rope.len_bytes();
    if total_lines == 0 || total_bytes == 0 || start_line >= total_lines {
        return (0, 0);
    }
    const CONTEXT_PAD_BYTES: usize = 512;

    let first_slice = buf.rope.line(start_line);
    let first_vis_len = motion::line_slice_visible_len(first_slice);
    let first_is_giant = first_vis_len > motion::VIRTUAL_WRAP_LINE_THRESHOLD;

    if first_is_giant {
        let line_start_char = buf.rope.line_to_char(start_line);
        if buf_wraps && text_w > 0 {
            let layout = motion::LineWrapLayout::for_line(first_slice, text_w);
            let vis_start_in_line = layout.row_start(buf.scroll_sub_row);
            let rows_left_in_first = layout.row_count().saturating_sub(buf.scroll_sub_row);
            let start_char = line_start_char + vis_start_in_line;
            let start_byte = buf
                .rope
                .char_to_byte(start_char)
                .saturating_sub(CONTEXT_PAD_BYTES);

            let end_byte = if rows_left_in_first >= text_h {
                let vis_end_in_line = layout.row_start(buf.scroll_sub_row.saturating_add(text_h));
                let end_char = line_start_char + vis_end_in_line;
                buf.rope
                    .char_to_byte(end_char)
                    .saturating_add(CONTEXT_PAD_BYTES)
                    .min(total_bytes)
            } else {
                let rem_rows = text_h - rows_left_in_first;
                let tail_end_line = motion::end_line_for_visible_rows(
                    &buf.folded_ranges,
                    (start_line + 1).min(total_lines),
                    rem_rows,
                    total_lines,
                );
                if tail_end_line < total_lines {
                    buf.rope.line_to_byte(tail_end_line)
                } else {
                    total_bytes
                }
            };
            return (start_byte, end_byte);
        } else if !buf_wraps {
            let start_char = line_start_char + buf.scroll_col.min(first_vis_len);
            let end_char = line_start_char
                + buf
                    .scroll_col
                    .saturating_add(text_w)
                    .saturating_add(1)
                    .min(first_vis_len);
            let start_byte = buf
                .rope
                .char_to_byte(start_char)
                .saturating_sub(CONTEXT_PAD_BYTES);
            let end_byte = if end_line <= start_line + 1 {
                buf.rope
                    .char_to_byte(end_char)
                    .saturating_add(CONTEXT_PAD_BYTES)
                    .min(total_bytes)
            } else if end_line < total_lines {
                buf.rope.line_to_byte(end_line)
            } else {
                total_bytes
            };
            return (start_byte, end_byte);
        }
    }

    let start_byte = buf.rope.line_to_byte(start_line);
    let mut end_byte = if end_line < total_lines {
        buf.rope.line_to_byte(end_line)
    } else {
        total_bytes
    };
    if end_line > start_line {
        let last_vis_line = (end_line - 1).min(total_lines - 1);
        let last_slice = buf.rope.line(last_vis_line);
        let last_vis_len = motion::line_slice_visible_len(last_slice);
        if last_vis_len > motion::VIRTUAL_WRAP_LINE_THRESHOLD {
            let line_start_char = buf.rope.line_to_char(last_vis_line);
            let max_chars = if buf_wraps {
                text_w.saturating_mul(text_h).max(text_w)
            } else {
                buf.scroll_col.saturating_add(text_w).saturating_add(1)
            };
            let capped_char = line_start_char + max_chars.min(last_vis_len);
            end_byte = buf
                .rope
                .char_to_byte(capped_char)
                .saturating_add(CONTEXT_PAD_BYTES)
                .min(end_byte);
        }
    }
    (start_byte, end_byte)
}
