use crossterm::style::Color;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
use vee_core::{Buffer, BufferKind, DiagnosticSeverity, GitSignKind};

use crate::icons;
use crate::surface::Surface;
use crate::theme::{Style, Theme};
use crate::viewport::ViewportOptions;

/// Configuration for the `lualine.nvim`-style statusline.
#[derive(Debug, Clone)]
pub struct LualineOptions {
    pub enabled: bool,
    pub icons_enabled: bool,
    pub section_sep_left: String,
    pub section_sep_right: String,
    pub component_sep_left: String,
    pub component_sep_right: String,
    /// Render mode as single character (`N`, `I`, `V`, `C`, `R`), matching `str:sub(1, 1)`.
    pub mode_single_char: bool,
    /// `0` = filename only, `1` = relative path, `2` = absolute path.
    pub filename_path: u8,
    pub modified_symbol: String,
    pub readonly_symbol: String,
    pub lsp_icon: String,
    pub lsp_done_symbol: String,
    pub ignore_lsp: Vec<String>,
    pub diff_added_symbol: String,
    pub diff_modified_symbol: String,
    pub diff_removed_symbol: String,
    pub section_a: Vec<String>,
    pub section_b: Vec<String>,
    pub section_c: Vec<String>,
    pub section_x: Vec<String>,
    pub section_y: Vec<String>,
    pub section_z: Vec<String>,
}

impl Default for LualineOptions {
    fn default() -> Self {
        Self {
            enabled: true,
            icons_enabled: true,
            section_sep_left: "\u{e0b4}".to_string(),  // 
            section_sep_right: "\u{e0b6}".to_string(), // 
            component_sep_left: String::new(),
            component_sep_right: String::new(),
            mode_single_char: true,
            filename_path: 1,
            modified_symbol: "\u{f457}".to_string(), // 
            readonly_symbol: "\u{f458}".to_string(), // 
            lsp_icon: "\u{f013}".to_string(),        // 
            lsp_done_symbol: "\u{f00c}".to_string(), // 
            ignore_lsp: vec![
                "emmet_language_server".to_string(),
                "tailwindcss".to_string(),
            ],
            diff_added_symbol: "\u{ea71} ".to_string(), // 
            diff_modified_symbol: "\u{f042} ".to_string(), // 
            diff_removed_symbol: "\u{ea7c} ".to_string(), // 
            section_a: vec!["mode".to_string()],
            section_b: vec!["diagnostics".to_string()],
            section_c: vec!["filename".to_string()],
            section_x: vec![
                "lsp_status".to_string(),
                "searchcount".to_string(),
                "count".to_string(),
            ],
            section_y: vec!["diff".to_string()],
            section_z: vec!["location".to_string()],
        }
    }
}

/// A styled text span inside a lualine section.
#[derive(Debug, Clone)]
struct Span {
    text: String,
    style: Style,
}

/// Gruvbox Dark lualine mode palette.
#[derive(Debug, Clone, Copy)]
struct ModeSectionStyles {
    a: Style,
    b: Style,
    c: Style,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::Rgb { r, g, b }
}

const fn style(fg: Color, bg: Color) -> Style {
    Style {
        fg,
        bg,
        bold: false,
        italic: false,
        underline: false,
        reverse: false,
        undercurl_color: None,
    }
}

fn gruvbox_mode_styles(mode: &str) -> ModeSectionStyles {
    let dark0 = rgb(0x28, 0x28, 0x28);
    let light1 = rgb(0xeb, 0xdb, 0xb2);
    let light2 = rgb(0xd5, 0xc4, 0xa1);
    let light3 = rgb(0xbd, 0xae, 0x93);
    let bright_red = rgb(0xfb, 0x49, 0x34);
    let bright_green = rgb(0xb8, 0xbb, 0x26);
    let bright_yellow = rgb(0xfa, 0xbd, 0x2f);
    let bright_blue = rgb(0x83, 0xa5, 0x98);
    let gray = rgb(0x92, 0x83, 0x74);
    let black = rgb(0x00, 0x00, 0x00);

    let b = style(light2, dark0);
    match mode {
        "INSERT" => ModeSectionStyles {
            a: style(dark0, bright_blue).bold(),
            b,
            c: style(light1, black),
        },
        "VISUAL" | "V-LINE" | "V-BLOCK" => ModeSectionStyles {
            a: style(dark0, bright_yellow).bold(),
            b,
            c: style(light1, black),
        },
        "REPLACE" => ModeSectionStyles {
            a: style(dark0, bright_red).bold(),
            b,
            c: style(light1, black),
        },
        "COMMAND" => ModeSectionStyles {
            a: style(dark0, bright_green).bold(),
            b,
            c: style(gray, black),
        },
        _ => ModeSectionStyles {
            a: style(dark0, light2).bold(),
            b,
            c: style(light3, black),
        },
    }
}

fn accent_fg(base: Style, theme: &Theme) -> Color {
    let is_dark_bg = matches!(
        base.bg,
        Color::Reset
            | Color::Black
            | Color::Rgb {
                r: 0..=64,
                g: 0..=64,
                b: 0..=64
            }
    );
    if is_dark_bg {
        theme.line_nr_active.fg
    } else {
        base.fg
    }
}

fn section_width(spans: &[Span]) -> u16 {
    spans
        .iter()
        .map(|s| UnicodeWidthStr::width(s.text.as_str()) as u16)
        .sum()
}

/// Trims a filename or relative path to fit within `max_width` display columns,
/// preferring to preserve trailing path components (basename) with a leading `…`.
fn trim_filename_to_width(name: &str, max_width: u16) -> String {
    let max_w = max_width as usize;
    if max_w == 0 {
        return String::new();
    }
    if UnicodeWidthStr::width(name) <= max_w {
        return name.to_string();
    }
    const ELLIPSIS: &str = "\u{2026}"; // …
    const ELLIPSIS_W: usize = 1;
    if max_w <= ELLIPSIS_W {
        return ELLIPSIS.to_string();
    }

    // Prefer keeping as many trailing path segments as fit with `…/` prefix.
    if name.contains('/') {
        let parts: Vec<&str> = name.split('/').filter(|p| !p.is_empty()).collect();
        if !parts.is_empty() {
            let mut kept: Vec<&str> = Vec::new();
            let mut used = ELLIPSIS_W; // leading `…`
            for part in parts.iter().rev() {
                let part_w = UnicodeWidthStr::width(*part);
                let needed = 1 + part_w; // sep + part
                if used + needed <= max_w {
                    kept.push(part);
                    used += needed;
                } else {
                    break;
                }
            }
            if !kept.is_empty() {
                kept.reverse();
                let mut out = String::with_capacity(used + 2);
                out.push_str(ELLIPSIS);
                for p in kept {
                    out.push('/');
                    out.push_str(p);
                }
                return out;
            }
        }
    }

    // Fallback: keep trailing characters that fit after `…`.
    let avail = max_w - ELLIPSIS_W;
    let mut chars: Vec<char> = Vec::new();
    let mut used = 0usize;
    for ch in name.chars().rev() {
        let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + cw > avail {
            break;
        }
        used += cw;
        chars.push(ch);
    }
    chars.reverse();
    let mut out = String::with_capacity(avail + 3);
    out.push_str(ELLIPSIS);
    for ch in chars {
        out.push(ch);
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn build_component(
    name: &str,
    buf: &Buffer,
    theme: &Theme,
    opts: &ViewportOptions,
    base: Style,
    line: usize,
    col: usize,
    max_filename_width: Option<u16>,
) -> Vec<Span> {
    let ll = &opts.lualine;
    let use_icons = ll.icons_enabled && opts.nerd_font;

    match name {
        "mode" => {
            let label = if ll.mode_single_char {
                opts.mode_name
                    .chars()
                    .next()
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| "N".to_string())
            } else {
                opts.mode_name.clone()
            };
            let text = if buf.cursors.is_multi() {
                format!(" {label} [{}c] ", buf.cursors.len())
            } else {
                format!(" {label} ")
            };
            vec![Span { text, style: base }]
        }
        "diagnostics" => {
            let mut errs = 0usize;
            let mut warns = 0usize;
            let mut infos = 0usize;
            let mut hints = 0usize;
            for d in &buf.diagnostics {
                match d.severity {
                    DiagnosticSeverity::Error => errs += 1,
                    DiagnosticSeverity::Warning => warns += 1,
                    DiagnosticSeverity::Info => infos += 1,
                    DiagnosticSeverity::Hint => hints += 1,
                }
            }
            if errs == 0 && warns == 0 && infos == 0 && hints == 0 {
                return Vec::new();
            }
            let mut out = vec![Span {
                text: " ".to_string(),
                style: base,
            }];
            let entries = [
                (
                    errs,
                    if use_icons { "\u{f057} " } else { "E:" },
                    theme.diag_error.fg,
                ),
                (
                    warns,
                    if use_icons { "\u{f071} " } else { "W:" },
                    theme.diag_warn.fg,
                ),
                (
                    infos,
                    if use_icons { "\u{f05a} " } else { "I:" },
                    theme.diag_info.fg,
                ),
                (
                    hints,
                    if use_icons { "\u{f0eb} " } else { "H:" },
                    theme.diag_hint.fg,
                ),
            ];
            for (count, sym, fg) in entries {
                if count > 0 {
                    out.push(Span {
                        text: format!("{sym}{count} "),
                        style: Style {
                            fg,
                            bg: base.bg,
                            bold: base.bold,
                            italic: false,
                            underline: false,
                            reverse: false,
                            undercurl_color: None,
                        },
                    });
                }
            }
            out
        }
        "filename" => {
            let mut out = vec![Span {
                text: " ".to_string(),
                style: base,
            }];

            let raw_name = match &buf.kind {
                BufferKind::File(path) | BufferKind::Image(path) => match ll.filename_path {
                    0 => path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| vee_core::path::display_path(path)),
                    2 => vee_core::path::display_path(path),
                    _ => opts
                        .relative_path
                        .clone()
                        .unwrap_or_else(|| vee_core::path::display_path(path)),
                },
                BufferKind::Oil(dir) => opts
                    .relative_path
                    .clone()
                    .unwrap_or_else(|| format!("oil://{}", vee_core::path::display_path(dir))),
                BufferKind::Linked => opts
                    .relative_path
                    .clone()
                    .unwrap_or_else(|| buf.kind.display_name()),
                _ => buf.kind.display_name(),
            };

            if use_icons {
                let dev = match &buf.kind {
                    BufferKind::Oil(_) => icons::DIRECTORY_ICON,
                    BufferKind::GitStatus(_)
                    | BufferKind::GitDiff { .. }
                    | BufferKind::GitOutput { .. }
                    | BufferKind::GitBlame { .. }
                    | BufferKind::GitLog { .. }
                    | BufferKind::GitObject { .. }
                    | BufferKind::GitGrep { .. } => icons::GIT_ICON,
                    BufferKind::File(p) | BufferKind::Image(p) => {
                        icons::file_icon(&p.to_string_lossy())
                    }
                    BufferKind::Linked => {
                        let icon_path = opts
                            .linked
                            .as_ref()
                            .and_then(|ld| {
                                ld.section_for_line(line)
                                    .and_then(|(_, sid)| ld.headers.get(&sid))
                            })
                            .map(|h| h.display_path.as_str())
                            .unwrap_or(raw_name.as_str());
                        icons::file_icon(icon_path)
                    }
                    _ => icons::file_icon(&raw_name),
                };
                out.push(Span {
                    text: format!("{} ", dev.glyph),
                    style: style(dev.color, base.bg),
                });
            }

            let mut suffix = String::new();
            if buf.dirty {
                if use_icons && !ll.modified_symbol.is_empty() {
                    suffix.push(' ');
                    suffix.push_str(&ll.modified_symbol);
                } else {
                    suffix.push_str(" [+]");
                }
            }
            if buf.readonly {
                if use_icons && !ll.readonly_symbol.is_empty() {
                    suffix.push(' ');
                    suffix.push_str(&ll.readonly_symbol);
                } else {
                    suffix.push_str(" [RO]");
                }
            }

            let fixed_w: u16 =
                section_width(&out) + UnicodeWidthStr::width(suffix.as_str()) as u16 + 1; // trailing space
            let display_name = match max_filename_width {
                Some(budget) => {
                    let name_budget = budget.saturating_sub(fixed_w);
                    trim_filename_to_width(&raw_name, name_budget)
                }
                None => raw_name,
            };

            out.push(Span {
                text: format!("{display_name}{suffix} "),
                style: base,
            });
            out
        }
        "branch" => {
            let Some(branch) = &opts.git_branch else {
                return Vec::new();
            };
            let prefix = if use_icons { "\u{f062c} " } else { "" };
            vec![Span {
                text: format!(" {prefix}{branch} "),
                style: base,
            }]
        }
        "lsp_status" => {
            let filtered: Vec<&str> = opts
                .lsp_clients
                .iter()
                .map(String::as_str)
                .filter(|c| !ll.ignore_lsp.iter().any(|ig| ig == c))
                .collect();
            if filtered.is_empty() {
                return Vec::new();
            }
            let icon = if use_icons && !ll.lsp_icon.is_empty() {
                format!("{} ", ll.lsp_icon)
            } else {
                String::new()
            };
            let done = if use_icons && !ll.lsp_done_symbol.is_empty() {
                format!(" {}", ll.lsp_done_symbol)
            } else {
                String::new()
            };
            vec![Span {
                text: format!(" {icon}{}{done} ", filtered.join(" ")),
                style: base,
            }]
        }
        "diff" => {
            let mut added = 0usize;
            let mut modified = 0usize;
            let mut removed = 0usize;
            for kind in buf.git_signs.values() {
                match kind {
                    GitSignKind::Added => added += 1,
                    GitSignKind::Modified | GitSignKind::ChangeDelete => modified += 1,
                    GitSignKind::Deleted | GitSignKind::TopDeleted => removed += 1,
                }
            }
            if added == 0 && modified == 0 && removed == 0 {
                return Vec::new();
            }
            let mut out = vec![Span {
                text: " ".to_string(),
                style: base,
            }];
            let entries = [
                (
                    added,
                    if use_icons {
                        ll.diff_added_symbol.as_str()
                    } else {
                        "+"
                    },
                    theme.git_add.fg,
                ),
                (
                    modified,
                    if use_icons {
                        ll.diff_modified_symbol.as_str()
                    } else {
                        "~"
                    },
                    theme.git_change.fg,
                ),
                (
                    removed,
                    if use_icons {
                        ll.diff_removed_symbol.as_str()
                    } else {
                        "-"
                    },
                    theme.git_delete.fg,
                ),
            ];
            for (count, sym, fg) in entries {
                if count > 0 {
                    out.push(Span {
                        text: format!("{sym}{count} "),
                        style: Style {
                            fg,
                            bg: base.bg,
                            bold: base.bold,
                            italic: false,
                            underline: false,
                            reverse: false,
                            undercurl_color: None,
                        },
                    });
                }
            }
            out
        }
        "location" => {
            let loc = match &opts.linked {
                Some(ld) => ld.format_location(line, col),
                None => format!("{}:{}", line + 1, col + 1),
            };
            vec![Span {
                text: format!(" {loc} "),
                style: base,
            }]
        }
        "filetype" => {
            let lang = buf.language.as_deref().unwrap_or("plain");
            vec![Span {
                text: format!(" {lang} "),
                style: base,
            }]
        }
        "progress" => {
            let total = buf.rope.len_lines().max(1);
            let pct = ((line + 1) * 100 / total).min(100);
            vec![Span {
                text: format!(" {pct}% "),
                style: base,
            }]
        }
        "multicursor" => {
            if !buf.cursors.is_multi() {
                return Vec::new();
            }
            vec![Span {
                text: format!(" [{} cursors] ", buf.cursors.len()),
                style: base,
            }]
        }
        "searchcount" => {
            let Some((curr, total)) = opts.search_count.filter(|&(_, t)| t > 0) else {
                return Vec::new();
            };
            vec![Span {
                text: format!(" {curr}/{total} "),
                style: Style {
                    fg: accent_fg(base, theme),
                    bg: base.bg,
                    bold: true,
                    italic: false,
                    underline: false,
                    reverse: false,
                    undercurl_color: None,
                },
            }]
        }
        "count" => {
            let Some(n) = opts.active_count else {
                return Vec::new();
            };
            vec![Span {
                text: format!(" {n}× "),
                style: Style {
                    fg: accent_fg(base, theme),
                    bg: base.bg,
                    bold: true,
                    italic: false,
                    underline: false,
                    reverse: false,
                    undercurl_color: None,
                },
            }]
        }
        _ => Vec::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_section(
    components: &[String],
    sep: &str,
    buf: &Buffer,
    theme: &Theme,
    opts: &ViewportOptions,
    base: Style,
    line: usize,
    col: usize,
    max_width: Option<u16>,
) -> Vec<Span> {
    // If a width budget is provided and the section contains `"filename"`, measure non-filename
    // components first so `"filename"` gets the exact remaining width budget.
    let filename_budget = max_width.and_then(|budget| {
        if !components.iter().any(|c| c == "filename") {
            return None;
        }
        let sep_w = UnicodeWidthStr::width(sep) as u16;
        let mut other_w = 0u16;
        let mut active_count = 0u16;
        for comp in components {
            if comp == "filename" {
                active_count += 1;
                continue;
            }
            let spans = build_component(comp, buf, theme, opts, base, line, col, None);
            if !spans.is_empty() {
                other_w = other_w.saturating_add(section_width(&spans));
                active_count += 1;
            }
        }
        let total_sep_w = active_count.saturating_sub(1).saturating_mul(sep_w);
        Some(budget.saturating_sub(other_w.saturating_add(total_sep_w)))
    });

    let mut out = Vec::new();
    let mut first = true;
    for comp in components {
        let comp_budget = if comp == "filename" {
            filename_budget
        } else {
            None
        };
        let spans = build_component(comp, buf, theme, opts, base, line, col, comp_budget);
        if spans.is_empty() {
            continue;
        }
        if !first && !sep.is_empty() {
            out.push(Span {
                text: sep.to_string(),
                style: base,
            });
        }
        first = false;
        out.extend(spans);
    }
    out
}

/// Renders the `lualine.nvim`-style statusline onto row `y`.
pub fn render_lualine(
    surface: &mut Surface,
    buf: &Buffer,
    theme: &Theme,
    opts: &ViewportOptions,
    line: usize,
    col: usize,
    y: u16,
) {
    let w = surface.width;
    if w == 0 || y >= surface.height {
        return;
    }
    let styles = gruvbox_mode_styles(&opts.mode_name);
    let ll = &opts.lualine;
    let use_icons = ll.icons_enabled && opts.nerd_font;
    let sep_left = if use_icons {
        ll.section_sep_left.as_str()
    } else {
        ""
    };
    let sep_right = if use_icons {
        ll.section_sep_right.as_str()
    } else {
        ""
    };

    // Fill background with section C style (pure black in gruvbox lualine theme).
    for x in 0..w {
        surface.set(x, y, ' ', styles.c);
    }

    // Build fixed-priority left sections (a, b) and right sections (x, y, z) first
    // so section_c (filename) can be trimmed to fit the exact remaining width.
    let sec_a = build_section(
        &ll.section_a,
        &ll.component_sep_left,
        buf,
        theme,
        opts,
        styles.a,
        line,
        col,
        None,
    );
    let sec_b = build_section(
        &ll.section_b,
        &ll.component_sep_left,
        buf,
        theme,
        opts,
        styles.b,
        line,
        col,
        None,
    );
    let sec_x = build_section(
        &ll.section_x,
        &ll.component_sep_right,
        buf,
        theme,
        opts,
        styles.c,
        line,
        col,
        None,
    );
    let sec_y = build_section(
        &ll.section_y,
        &ll.component_sep_right,
        buf,
        theme,
        opts,
        styles.b,
        line,
        col,
        None,
    );
    let sec_z = build_section(
        &ll.section_z,
        &ll.component_sep_right,
        buf,
        theme,
        opts,
        styles.a,
        line,
        col,
        None,
    );

    // Collect active right sections with their background color.
    let mut right_active: Vec<(Vec<Span>, Color)> = Vec::with_capacity(3);
    if !sec_x.is_empty() {
        right_active.push((sec_x, styles.c.bg));
    }
    if !sec_y.is_empty() {
        right_active.push((sec_y, styles.b.bg));
    }
    if !sec_z.is_empty() {
        right_active.push((sec_z, styles.a.bg));
    }

    // Assemble right-side spans (with leading `sep_right` transitions) so we can measure exact width.
    let mut right_spans: Vec<Span> = Vec::new();
    let mut prev_bg = styles.c.bg;
    for (spans, bg) in right_active {
        if !sep_right.is_empty() && bg != prev_bg {
            right_spans.push(Span {
                text: sep_right.to_string(),
                style: style(bg, prev_bg),
            });
        }
        right_spans.extend(spans);
        prev_bg = bg;
    }

    let right_w = section_width(&right_spans);
    let right_start = w.saturating_sub(right_w);

    // Measure width of left sections a & b plus their powerline transitions.
    let sep_left_w = UnicodeWidthStr::width(sep_left) as u16;
    let mut ab_w: u16 = 0;
    let mut ab_bgs: Vec<Color> = Vec::with_capacity(2);
    if !sec_a.is_empty() {
        ab_w = ab_w.saturating_add(section_width(&sec_a));
        ab_bgs.push(styles.a.bg);
    }
    if !sec_b.is_empty() {
        ab_w = ab_w.saturating_add(section_width(&sec_b));
        ab_bgs.push(styles.b.bg);
    }
    for (idx, bg) in ab_bgs.iter().enumerate() {
        let next_bg = ab_bgs.get(idx + 1).copied().unwrap_or(styles.c.bg);
        if sep_left_w > 0 && *bg != next_bg {
            ab_w = ab_w.saturating_add(sep_left_w);
        }
    }

    let sec_c_budget = right_start.saturating_sub(ab_w);
    let sec_c = build_section(
        &ll.section_c,
        &ll.component_sep_left,
        buf,
        theme,
        opts,
        styles.c,
        line,
        col,
        Some(sec_c_budget),
    );

    // Collect active left sections with their background color for separator transitions.
    let mut left_active: Vec<(Vec<Span>, Color, bool)> = Vec::with_capacity(3);
    if !sec_a.is_empty() {
        left_active.push((sec_a, styles.a.bg, false));
    }
    if !sec_b.is_empty() {
        left_active.push((sec_b, styles.b.bg, false));
    }
    if !sec_c.is_empty() {
        left_active.push((sec_c, styles.c.bg, true));
    }

    // Render left sections with powerline `sep_left` transitions.
    // Clamp section_c to `right_start` so right-side widgets are never pushed off-screen.
    let mut x: u16 = 0;
    for (idx, (spans, bg, is_c)) in left_active.iter().enumerate() {
        let max_x = if *is_c { right_start } else { w };
        for span in spans {
            x = surface.put_str(x, y, &span.text, span.style, max_x);
        }
        let next_bg = left_active
            .get(idx + 1)
            .map(|(_, b, _)| *b)
            .unwrap_or(styles.c.bg);
        if !sep_left.is_empty() && *bg != next_bg {
            let sep_style = style(*bg, next_bg);
            x = surface.put_str(x, y, sep_left, sep_style, w);
        }
    }

    if right_w > 0 && right_w <= w {
        let mut rx = right_start.max(x);
        for span in &right_spans {
            rx = surface.put_str(rx, y, &span.text, span.style, w);
        }
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use vee_core::{BufferId, Diagnostic};

    #[test]
    fn lualine_renders_mode_devicon_filename_diagnostics_diff_lsp_and_location() {
        let mut buf = Buffer::new(
            BufferId(1),
            BufferKind::File(PathBuf::from("/repo/src/main.rs")),
            "fn main() {}\n",
        );
        buf.dirty = true;
        buf.diagnostics.push(Diagnostic {
            line: 0,
            col: 0,
            end_line: 0,
            end_col: 2,
            severity: DiagnosticSeverity::Error,
            message: "err".into(),
            source: Some("rustc".into()),
            code: None,
        });
        buf.git_signs.insert(0, GitSignKind::Added);

        let mut opts = ViewportOptions::default();
        opts.mode_name = "NORMAL".into();
        opts.relative_path = Some("src/main.rs".into());
        opts.lsp_clients = vec!["rust-analyzer".into(), "tailwindcss".into()];

        let mut surface = Surface::new(100, 10);
        let theme = Theme::gruvbox();
        let y = surface.height - 2;
        render_lualine(&mut surface, &buf, &theme, &opts, 0, 4, y);

        let y = 8;
        let row: String = (0..100)
            .map(|x| surface.cell_at(x, y).map(|c| c.ch).unwrap_or(' '))
            .collect();
        // Single-char mode `N` + rounded powerline separator ``
        assert!(row.starts_with(" N \u{e0b4}"), "row was: {row:?}");
        // Rust devicon + relative path + modified symbol
        let rust_icon = icons::file_icon("src/main.rs").glyph;
        assert!(row.contains(rust_icon), "missing devicon in {row:?}");
        assert!(row.contains("src/main.rs"), "missing filename in {row:?}");
        assert!(
            row.contains('\u{f457}'),
            "missing modified symbol in {row:?}"
        );
        // LSP status includes rust-analyzer and ignores tailwindcss
        assert!(row.contains("rust-analyzer"), "missing lsp in {row:?}");
        assert!(
            !row.contains("tailwindcss"),
            "ignored lsp leaked in {row:?}"
        );
        // Diff & location
        assert!(
            row.contains("\u{ea71} 1"),
            "missing git added diff in {row:?}"
        );
        assert!(row.contains("1:5"), "missing location in {row:?}");
    }

    #[test]
    fn lualine_renders_git_icon_for_fugitive_buffers() {
        let kinds = [
            BufferKind::GitStatus(PathBuf::from("/repo")),
            BufferKind::GitDiff {
                title: "src/main.rs".into(),
                repo_root: PathBuf::from("/repo"),
            },
            BufferKind::GitOutput {
                title: "git push".into(),
                repo_root: PathBuf::from("/repo"),
            },
            BufferKind::GitBlame {
                path: PathBuf::from("src/main.rs"),
                repo_root: PathBuf::from("/repo"),
                rev: None,
            },
            BufferKind::GitLog {
                repo_root: PathBuf::from("/repo"),
            },
            BufferKind::GitObject {
                spec: "HEAD:src/main.rs".into(),
                repo_root: PathBuf::from("/repo"),
            },
            BufferKind::GitGrep {
                query: "main".into(),
                repo_root: PathBuf::from("/repo"),
            },
        ];

        let opts = ViewportOptions::default();
        let theme = Theme::gruvbox();

        for kind in kinds {
            let buf = Buffer::new(BufferId(2), kind, "");
            let mut surface = Surface::new(100, 4);
            let y = surface.height - 2;
            render_lualine(&mut surface, &buf, &theme, &opts, 0, 0, y);

            let icon_cell = (0..100)
                .filter_map(|x| surface.cell_at(x, y))
                .find(|c| c.ch == icons::GIT_ICON.glyph);
            let cell = icon_cell.expect("missing git icon for fugitive buffer");
            assert_eq!(cell.style.fg, icons::GIT_ICON.color);
        }
    }

    #[test]
    fn trim_filename_preserves_tail_segments_and_fits_budget() {
        assert_eq!(trim_filename_to_width("src/main.rs", 20), "src/main.rs");
        assert_eq!(
            trim_filename_to_width("very/deep/nested/directory/structure/main.rs", 20),
            "…/structure/main.rs"
        );
        assert_eq!(
            trim_filename_to_width("very/deep/nested/directory/structure/main.rs", 10),
            "…/main.rs"
        );
        // Single long filename with no fitting segment falls back to tail truncation
        assert_eq!(
            trim_filename_to_width("super_duper_extremely_long_filename.rs", 12),
            "…filename.rs"
        );
        assert_eq!(trim_filename_to_width("abc.rs", 1), "…");
        assert_eq!(trim_filename_to_width("abc.rs", 0), "");
    }

    #[test]
    fn lualine_trims_long_filename_so_all_widgets_stay_visible() {
        let mut buf = Buffer::new(
            BufferId(3),
            BufferKind::File(PathBuf::from(
                "/repo/packages/frontend/components/workspace/editor/statusline/very_long_component_name.tsx",
            )),
            "export const x = 1;\n",
        );
        buf.dirty = true;
        buf.diagnostics.push(Diagnostic {
            line: 0,
            col: 0,
            end_line: 0,
            end_col: 5,
            severity: DiagnosticSeverity::Error,
            message: "err".into(),
            source: None,
            code: None,
        });
        buf.git_signs.insert(0, GitSignKind::Added);

        let mut opts = ViewportOptions::default();
        opts.nerd_font = false;
        opts.relative_path = Some(
            "packages/frontend/components/workspace/editor/statusline/very_long_component_name.tsx"
                .into(),
        );
        opts.lsp_clients = vec!["tsc".into()];

        let mut surface = Surface::new(60, 3);
        let y = 1;
        render_lualine(&mut surface, &buf, &Theme::gruvbox(), &opts, 11, 4, y);
        let row: String = (0..60)
            .filter_map(|x| surface.cell_at(x, y).map(|c| c.ch))
            .collect();

        // All widgets must remain completely visible despite 84-char filename on 60-col terminal
        assert!(row.contains(" N "), "missing mode widget in {row:?}");
        assert!(row.contains("E:1"), "missing diagnostics widget in {row:?}");
        assert!(
            row.contains("…"),
            "expected trimmed filename with ellipsis in {row:?}"
        );
        assert!(row.contains("[+]"), "missing modified indicator in {row:?}");
        assert!(row.contains("tsc"), "missing lsp_status widget in {row:?}");
        assert!(row.contains("+1"), "missing git diff widget in {row:?}");
        assert!(row.contains("12:5"), "missing location widget in {row:?}");
    }

    #[test]
    fn lualine_renders_dual_linked_location_on_content_and_header_lines() {
        use crate::{LinkedHeaderRow, LinkedViewportData};
        use std::collections::HashMap;

        let doc = "\u{1e}1\na1\na2\na3\n\u{1e}2\nb1\nb2";
        let buf = Buffer::new(BufferId(4), BufferKind::Linked, doc);

        let mut headers = HashMap::new();
        headers.insert(
            1,
            LinkedHeaderRow {
                id: 1,
                display_path: "alpha.rs".into(),
                line_count: 3,
                dirty: false,
                readonly: false,
            },
        );
        headers.insert(
            2,
            LinkedHeaderRow {
                id: 2,
                display_path: "beta.py".into(),
                line_count: 2,
                dirty: false,
                readonly: false,
            },
        );
        let ld = LinkedViewportData {
            headers,
            section_starts: vec![(0, 1), (4, 2)],
        };

        assert_eq!(ld.format_location(0, 0), "1:0:1");
        assert_eq!(ld.format_location(1, 4), "2:1:5");
        assert_eq!(ld.format_location(4, 0), "5:0:1");
        assert_eq!(ld.format_location(5, 2), "6:1:3");
        assert_eq!(ld.format_location(6, 0), "7:2:1");

        let mut opts = ViewportOptions::default();
        opts.nerd_font = false;
        opts.relative_path = Some("Linked (2 files) › beta.py".into());
        opts.linked = Some(ld);

        let render_row = |line: usize, col: usize| -> String {
            let mut surface = Surface::new(80, 3);
            render_lualine(&mut surface, &buf, &Theme::gruvbox(), &opts, line, col, 1);
            (0..80)
                .filter_map(|x| surface.cell_at(x, 1).map(|c| c.ch))
                .collect()
        };

        assert!(render_row(1, 4).contains(" 2:1:5 "));
        assert!(render_row(4, 0).contains(" 5:0:1 "));
        assert!(render_row(5, 2).contains(" 6:1:3 "));
    }

    #[test]
    fn lualine_renders_active_count_indicator_only_when_set() {
        let buf = Buffer::new(BufferId(5), BufferKind::File("main.rs".into()), "hello\n");
        let theme = Theme::gruvbox();
        let mut opts = ViewportOptions::default();
        opts.nerd_font = false;
        opts.relative_path = Some("main.rs".into());

        // Hidden when active_count is None
        let mut s_none = Surface::new(80, 3);
        render_lualine(&mut s_none, &buf, &theme, &opts, 0, 0, 1);
        let row_none: String = (0..80)
            .filter_map(|x| s_none.cell_at(x, 1).map(|c| c.ch))
            .collect();
        assert!(!row_none.contains('×'), "unexpected count in {row_none:?}");

        // Visible and highlighted in bold accent color when active_count is Some(12)
        opts.active_count = Some(12);
        let mut s_some = Surface::new(80, 3);
        render_lualine(&mut s_some, &buf, &theme, &opts, 0, 0, 1);
        let row_some: String = (0..80)
            .filter_map(|x| s_some.cell_at(x, 1).map(|c| c.ch))
            .collect();
        assert!(
            row_some.contains(" 12× "),
            "expected ' 12× ' count badge in {row_some:?}"
        );
        let idx = row_some.find("12×").unwrap() as u16;
        let cell = s_some.cell_at(idx, 1).unwrap();
        assert!(cell.style.bold);
        assert_eq!(cell.style.fg, theme.line_nr_active.fg);
    }

    #[test]
    fn lualine_renders_searchcount_indicator_only_when_active() {
        let buf = Buffer::new(BufferId(6), BufferKind::File("main.rs".into()), "hello\n");
        let theme = Theme::gruvbox();
        let mut opts = ViewportOptions::default();
        opts.nerd_font = false;
        opts.relative_path = Some("main.rs".into());

        let render_row = |opts: &ViewportOptions| -> (Surface, String) {
            let mut s = Surface::new(80, 3);
            render_lualine(&mut s, &buf, &theme, opts, 0, 0, 1);
            let row: String = (0..80)
                .filter_map(|x| s.cell_at(x, 1).map(|c| c.ch))
                .collect();
            (s, row)
        };

        // Hidden when search_count is None or total == 0
        let (_, row_none) = render_row(&opts);
        assert!(
            !row_none.contains('/'),
            "unexpected searchcount in {row_none:?}"
        );
        opts.search_count = Some((0, 0));
        let (_, row_zero) = render_row(&opts);
        assert!(
            !row_zero.contains('/'),
            "unexpected 0/0 searchcount in {row_zero:?}"
        );

        // Visible and highlighted in bold accent color when active
        opts.search_count = Some((2, 5));
        let (s_some, row_some) = render_row(&opts);
        assert!(
            row_some.contains(" 2/5 "),
            "expected ' 2/5 ' searchcount badge in {row_some:?}"
        );
        let idx = row_some.find("2/5").unwrap() as u16;
        let cell = s_some.cell_at(idx, 1).unwrap();
        assert!(cell.style.bold);
        assert_eq!(cell.style.fg, theme.line_nr_active.fg);
    }
}
