use vee_core::{Buffer, DiagnosticSeverity, GitSignKind};

use crate::surface::Surface;
use crate::theme::Theme;

/// Render options for the main single-viewport buffer display.
#[derive(Debug, Clone)]
pub struct ViewportOptions {
    pub show_line_numbers: bool,
    pub relative_line_numbers: bool,
    pub show_signcolumn: bool,
    pub mode_name: String,
    pub is_visual: bool,
    pub is_visual_line: bool,
    pub is_insert: bool,
    pub git_branch: Option<String>,
    pub status_message: String,
    pub cmdline: Option<String>,
}

impl Default for ViewportOptions {
    fn default() -> Self {
        Self {
            show_line_numbers: true,
            relative_line_numbers: true,
            show_signcolumn: true,
            mode_name: "NORMAL".to_string(),
            is_visual: false,
            is_visual_line: false,
            is_insert: false,
            git_branch: None,
            status_message: String::new(),
            cmdline: None,
        }
    }
}

/// Renders the active `Buffer` into `surface` (leaving bottom 2 rows for statusline + cmdline).
/// Returns the terminal `(x, y)` of the primary cursor if visible.
pub fn render_buffer(
    surface: &mut Surface,
    buf: &Buffer,
    theme: &Theme,
    opts: &ViewportOptions,
) -> Option<(u16, u16)> {
    let w = surface.width;
    let h = surface.height;
    if w == 0 || h < 3 {
        return None;
    }

    let text_height = (h - 2) as usize;
    let total_lines = buf.line_count();
    let (primary_line, primary_col) = buf.cursor_line_col(buf.cursors.primary().head);

    let sign_w: u16 = if opts.show_signcolumn { 2 } else { 0 };
    let num_digits = total_lines.to_string().len().max(3) as u16;
    let gutter_w: u16 = sign_w + if opts.show_line_numbers { num_digits + 1 } else { 0 };

    let mut primary_screen_pos = None;

    // Precompute selection ranges for visual mode
    let selections: Vec<(usize, usize)> = if opts.is_visual || opts.is_visual_line {
        buf.cursors.cursors().iter().map(|c| c.range()).collect()
    } else {
        Vec::new()
    };

    // O(log N) binary search once at viewport start for sorted highlights & cursors
    let first_vis_line = buf.scroll_line.min(total_lines.saturating_sub(1));
    let first_vis_byte = buf.rope.line_to_byte(first_vis_line);
    let first_vis_char = buf.rope.line_to_char(first_vis_line);

    let highlights = &buf.highlights;
    let mut span_idx = highlights.partition_point(|s| s.end_byte <= first_vis_byte);

    let cursors = buf.cursors.cursors();
    let primary_idx = buf.cursors.primary_index();
    let mut cursor_idx = cursors.partition_point(|c| c.head < first_vis_char);

    for row in 0..text_height {
        let line_idx = buf.scroll_line + row;
        let y = row as u16;

        if line_idx >= total_lines {
            surface.set(0, y, '~', theme.line_nr);
            continue;
        }

        // 1. Signcolumn: col 0 = git sign, col 1 = diagnostic icon
        if opts.show_signcolumn {
            if let Some(sign) = buf.git_signs.get(&line_idx) {
                let (ch, st) = match sign {
                    GitSignKind::Added => ('│', theme.git_add),
                    GitSignKind::Modified => ('│', theme.git_change),
                    GitSignKind::Deleted => ('_', theme.git_delete),
                    GitSignKind::TopDeleted => ('‾', theme.git_delete),
                    GitSignKind::ChangeDelete => ('~', theme.git_change),
                };
                surface.set(0, y, ch, st);
            }
            if !buf.diagnostics.is_empty() {
                if let Some(diag) = buf
                    .diagnostics
                    .iter()
                    .filter(|d| d.line == line_idx)
                    .min_by_key(|d| d.severity)
                {
                    let (ch, st) = match diag.severity {
                        DiagnosticSeverity::Error => ('E', theme.diag_error),
                        DiagnosticSeverity::Warning => ('W', theme.diag_warn),
                        DiagnosticSeverity::Info => ('I', theme.diag_info),
                        DiagnosticSeverity::Hint => ('H', theme.diag_hint),
                    };
                    surface.set(1, y, ch, st);
                }
            }
        }

        // 2. Line numbers
        if opts.show_line_numbers {
            let num = if opts.relative_line_numbers && line_idx != primary_line {
                line_idx.abs_diff(primary_line)
            } else {
                line_idx + 1
            };
            let style = if line_idx == primary_line {
                theme.line_nr_active
            } else {
                theme.line_nr
            };
            let label = format!("{:>width$} ", num, width = num_digits as usize);
            surface.put_str(sign_w, y, &label, style, gutter_w);
        }

        // 3. Buffer text + O(1) amortized syntax highlights + O(1) amortized multi-cursors (zero String alloc!)
        let line_start_char = buf.rope.line_to_char(line_idx);
        let line_start_byte = buf.rope.line_to_byte(line_idx);
        let line_slice = buf.rope.line(line_idx);

        let mut x = gutter_w;
        let mut byte_offset = line_start_byte;
        let mut char_offset = 0usize;

        let line_visual_selected = opts.is_visual_line
            && selections.iter().any(|&(s, e)| {
                let sl = buf.rope.char_to_line(s.min(buf.rope.len_chars()));
                let el = buf.rope.char_to_line(e.min(buf.rope.len_chars()));
                line_idx >= sl && line_idx <= el
            });

        for ch in line_slice.chars() {
            if ch == '\n' || ch == '\r' {
                break;
            }
            let abs_char = line_start_char + char_offset;
            if char_offset >= buf.scroll_col && x < w {
                // Advance highlight sweep pointer in O(1) amortized time
                while span_idx < highlights.len() && highlights[span_idx].end_byte <= byte_offset {
                    span_idx += 1;
                }
                let mut style = if span_idx < highlights.len()
                    && byte_offset >= highlights[span_idx].start_byte
                {
                    theme.style_for_capture(&highlights[span_idx].capture)
                } else {
                    theme.normal
                };

                // Visual selection highlight
                if line_visual_selected
                    || (!opts.is_visual_line
                        && !selections.is_empty()
                        && selections
                            .iter()
                            .any(|&(s, e)| abs_char >= s && abs_char <= e))
                {
                    style.bg = theme.selection.bg;
                }

                // Advance sorted cursor sweep pointer in O(1) amortized time
                while cursor_idx < cursors.len() && cursors[cursor_idx].head < abs_char {
                    cursor_idx += 1;
                }
                if cursor_idx < cursors.len() && cursors[cursor_idx].head == abs_char {
                    if cursor_idx == primary_idx {
                        style = theme.cursor_primary;
                        primary_screen_pos = Some((x, y));
                    } else {
                        style = theme.cursor_secondary;
                    }
                }

                let display_ch = if ch == '\t' { ' ' } else { ch };
                surface.set(x, y, display_ch, style);
                x += 1;
            }
            byte_offset += ch.len_utf8();
            char_offset += 1;
        }

        // Render cursors positioned at end-of-line (e.g., empty line or Insert mode EOL)
        let eol_char = line_start_char + char_offset;
        while cursor_idx < cursors.len() && cursors[cursor_idx].head < eol_char {
            cursor_idx += 1;
        }
        if cursor_idx < cursors.len() && cursors[cursor_idx].head == eol_char && x < w {
            if cursor_idx == primary_idx {
                surface.set(x, y, ' ', theme.cursor_primary);
                primary_screen_pos = Some((x, y));
            } else {
                surface.set(x, y, ' ', theme.cursor_secondary);
            }
        }

        // Inline virtual diagnostic text at end of line
        if !buf.diagnostics.is_empty() {
            if let Some(diag) = buf.diagnostics.iter().find(|d| d.line == line_idx) {
                if x + 4 < w {
                    let st = match diag.severity {
                        DiagnosticSeverity::Error => theme.diag_error,
                        DiagnosticSeverity::Warning => theme.diag_warn,
                        DiagnosticSeverity::Info => theme.diag_info,
                        DiagnosticSeverity::Hint => theme.diag_hint,
                    };
                    let msg = format!("  ■ {}", diag.message);
                    surface.put_str(x + 1, y, &msg, st, w);
                }
            }
        }
    }

    // 4. Statusline (row h - 2)
    render_statusline(surface, buf, theme, opts, primary_line, primary_col);

    // 5. Command-line / message line (row h - 1)
    let cmd_y = h - 1;
    if let Some(cmd) = &opts.cmdline {
        surface.put_str(0, cmd_y, cmd, theme.cmdline, w);
    } else if !opts.status_message.is_empty() {
        surface.put_str(0, cmd_y, &opts.status_message, theme.cmdline, w);
    }

    primary_screen_pos
}

fn render_statusline(
    surface: &mut Surface,
    buf: &Buffer,
    theme: &Theme,
    opts: &ViewportOptions,
    line: usize,
    col: usize,
) {
    let w = surface.width;
    let y = surface.height - 2;
    for x in 0..w {
        surface.set(x, y, ' ', theme.statusline);
    }

    let mode_style = match opts.mode_name.as_str() {
        "INSERT" => theme.statusline_mode_insert,
        "VISUAL" | "V-LINE" | "V-BLOCK" => theme.statusline_mode_visual,
        "COMMAND" => theme.statusline_mode_command,
        "REPLACE" => theme.statusline_mode_replace,
        _ => theme.statusline_mode_normal,
    };

    let mode_badge = format!(" {} ", opts.mode_name);
    let mut x = surface.put_str(0, y, &mode_badge, mode_style, w);

    let modified = if buf.dirty { " [+]" } else { "" };
    let name = format!(" {}{}", buf.kind.display_name(), modified);
    x = surface.put_str(x, y, &name, theme.statusline.bold(), w);

    if let Some(branch) = &opts.git_branch {
        let br = format!("  {branch}");
        x = surface.put_str(x, y, &br, theme.statusline, w);
    }

    if buf.cursors.is_multi() {
        let mc = format!("  [{} cursors]", buf.cursors.len());
        surface.put_str(x, y, &mc, theme.statusline_mode_visual, w);
    }

    let errors = buf
        .diagnostics
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Error)
        .count();
    let warns = buf
        .diagnostics
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Warning)
        .count();
    let diag_str = if errors > 0 || warns > 0 {
        format!("E:{errors} W:{warns}  ")
    } else {
        String::new()
    };

    let lang = buf.language.as_deref().unwrap_or("plain");
    let right = format!("{diag_str}{lang}  {}:{} ", line + 1, col + 1);
    let right_len = right.chars().count() as u16;
    if right_len < w {
        surface.put_str(w - right_len, y, &right, theme.statusline, w);
    }
}

/// Floating buffer-backed overlays (Telescope finder, LSP hover, completion, oil confirm).
#[derive(Debug, Clone)]
pub enum Overlay {
    /// Telescope-style 3-pane floating modal (Prompt + Results + Preview).
    Finder {
        title: String,
        prompt: String,
        results: Vec<String>,
        selected: usize,
        preview_title: String,
        preview_lines: Vec<String>,
        preview_highlight_line: Option<usize>,
    },
    /// Floating text popup (LSP hover, git hunk preview, oil help).
    Popup {
        title: String,
        lines: Vec<String>,
    },
    /// Completion menu anchored near cursor.
    Completion {
        items: Vec<(String, String)>, // (label, detail)
        selected: usize,
        anchor_x: u16,
        anchor_y: u16,
    },
    /// Confirmation modal (e.g., `vee-oil` filesystem operations).
    Confirm {
        title: String,
        lines: Vec<String>,
    },
}

pub fn render_overlay(surface: &mut Surface, overlay: &Overlay, theme: &Theme) {
    let w = surface.width;
    let h = surface.height;
    if w < 10 || h < 6 {
        return;
    }

    match overlay {
        Overlay::Finder {
            title,
            prompt,
            results,
            selected,
            preview_title,
            preview_lines,
            preview_highlight_line,
        } => {
            let box_w = (w * 9 / 10).max(20).min(w.saturating_sub(2));
            let box_h = (h * 4 / 5).max(10).min(h.saturating_sub(2));
            let x0 = (w - box_w) / 2;
            let y0 = (h - box_h) / 2;

            let left_w = box_w / 2;
            let right_w = box_w - left_w;

            // Left top: Prompt box (height 3)
            surface.draw_box(x0, y0, left_w, 3, title, theme.float_bg, theme.float_border);
            surface.put_str(
                x0 + 2,
                y0 + 1,
                &format!("> {prompt}"),
                theme.float_bg.bold(),
                x0 + left_w - 1,
            );

            // Left bottom: Results box
            let res_y = y0 + 3;
            let res_h = box_h.saturating_sub(3);
            surface.draw_box(
                x0,
                res_y,
                left_w,
                res_h,
                &format!("Results ({})", results.len()),
                theme.float_bg,
                theme.float_border,
            );
            let visible_rows = res_h.saturating_sub(2) as usize;
            let scroll = if *selected >= visible_rows {
                *selected - visible_rows + 1
            } else {
                0
            };
            for (i, item) in results.iter().skip(scroll).take(visible_rows).enumerate() {
                let row_y = res_y + 1 + i as u16;
                let is_sel = scroll + i == *selected;
                let st = if is_sel {
                    theme.float_selected
                } else {
                    theme.float_bg
                };
                if is_sel {
                    for cx in (x0 + 1)..(x0 + left_w - 1) {
                        surface.set(cx, row_y, ' ', st);
                    }
                }
                let prefix = if is_sel { "▶ " } else { "  " };
                surface.put_str(x0 + 1, row_y, &format!("{prefix}{item}"), st, x0 + left_w - 1);
            }

            // Right: Preview box
            let px = x0 + left_w;
            surface.draw_box(
                px,
                y0,
                right_w,
                box_h,
                preview_title,
                theme.float_bg,
                theme.float_border,
            );
            let prev_rows = box_h.saturating_sub(2) as usize;
            for (i, line) in preview_lines.iter().take(prev_rows).enumerate() {
                let row_y = y0 + 1 + i as u16;
                let st = if *preview_highlight_line == Some(i) {
                    theme.float_selected
                } else {
                    theme.float_bg
                };
                surface.put_str(px + 2, row_y, line, st, px + right_w - 1);
            }
        }
        Overlay::Popup { title, lines } | Overlay::Confirm { title, lines } => {
            let max_line = lines
                .iter()
                .map(|l| l.chars().count())
                .max()
                .unwrap_or(20)
                .max(title.len() + 4);
            let box_w = ((max_line + 4) as u16).min(w.saturating_sub(4)).max(20);
            let box_h = ((lines.len() + 2) as u16).min(h.saturating_sub(4)).max(4);
            let x0 = (w - box_w) / 2;
            let y0 = (h - box_h) / 2;
            surface.draw_box(x0, y0, box_w, box_h, title, theme.float_bg, theme.float_border);
            for (i, line) in lines.iter().take((box_h - 2) as usize).enumerate() {
                surface.put_str(
                    x0 + 2,
                    y0 + 1 + i as u16,
                    line,
                    theme.float_bg,
                    x0 + box_w - 1,
                );
            }
        }
        Overlay::Completion {
            items,
            selected,
            anchor_x,
            anchor_y,
        } => {
            if items.is_empty() {
                return;
            }
            let box_w = 42.min(w.saturating_sub(2));
            let box_h = (items.len() as u16 + 2).min(10).min(h.saturating_sub(3));
            let x0 = (*anchor_x).min(w.saturating_sub(box_w));
            let y0 = if anchor_y + 1 + box_h < h {
                anchor_y + 1
            } else {
                anchor_y.saturating_sub(box_h)
            };
            surface.draw_box(
                x0,
                y0,
                box_w,
                box_h,
                "Completion",
                theme.float_bg,
                theme.float_border,
            );
            let vis = (box_h - 2) as usize;
            let scroll = if *selected >= vis {
                *selected - vis + 1
            } else {
                0
            };
            for (i, (label, detail)) in items.iter().skip(scroll).take(vis).enumerate() {
                let row_y = y0 + 1 + i as u16;
                let st = if scroll + i == *selected {
                    theme.float_selected
                } else {
                    theme.float_bg
                };
                let text = if detail.is_empty() {
                    label.clone()
                } else {
                    format!("{label}  {detail}")
                };
                surface.put_str(x0 + 1, row_y, &text, st, x0 + box_w - 1);
            }
        }
    }
}
