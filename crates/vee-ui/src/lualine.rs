use crossterm::style::Color;
use unicode_width::UnicodeWidthStr;
use vee_core::{Buffer, BufferKind, DiagnosticSeverity, GitSignKind};

use crate::icons;
use crate::surface::Surface;
use crate::theme::{Style, Theme};
use crate::viewport::ViewportOptions;

/// Configuration for the `lualine.nvim`-style statusline.
/// Defaults mirror `~/.configs/configs/nvim/lua/plugins/core/lualine.lua`.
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
            section_x: vec!["lsp_status".to_string()],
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

/// Gruvbox lualine palette matching `~/.configs/configs/nvim/lua/helpers/lualine/themes/gruvbox.lua`.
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

fn section_width(spans: &[Span]) -> u16 {
    spans
        .iter()
        .map(|s| UnicodeWidthStr::width(s.text.as_str()) as u16)
        .sum()
}

fn build_component(
    name: &str,
    buf: &Buffer,
    theme: &Theme,
    opts: &ViewportOptions,
    base: Style,
    line: usize,
    col: usize,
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
                BufferKind::File(path) => match ll.filename_path {
                    0 => path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.display().to_string()),
                    2 => path.display().to_string(),
                    _ => opts
                        .relative_path
                        .clone()
                        .unwrap_or_else(|| path.display().to_string()),
                },
                BufferKind::Oil(dir) => opts
                    .relative_path
                    .clone()
                    .unwrap_or_else(|| format!("oil://{}", dir.display())),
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
                    BufferKind::File(p) => icons::file_icon(&p.to_string_lossy()),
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

            out.push(Span {
                text: format!("{raw_name}{suffix} "),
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
                        },
                    });
                }
            }
            out
        }
        "location" => {
            vec![Span {
                text: format!(" {}:{} ", line + 1, col + 1),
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
        _ => Vec::new(),
    }
}

fn build_section(
    components: &[String],
    sep: &str,
    buf: &Buffer,
    theme: &Theme,
    opts: &ViewportOptions,
    base: Style,
    line: usize,
    col: usize,
) -> Vec<Span> {
    let mut out = Vec::new();
    let mut first = true;
    for comp in components {
        let spans = build_component(comp, buf, theme, opts, base, line, col);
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

    // Build left sections: a, b, c
    let sec_a = build_section(
        &ll.section_a,
        &ll.component_sep_left,
        buf,
        theme,
        opts,
        styles.a,
        line,
        col,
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
    );
    let sec_c = build_section(
        &ll.section_c,
        &ll.component_sep_left,
        buf,
        theme,
        opts,
        styles.c,
        line,
        col,
    );

    // Build right sections: x, y, z (z uses style a, y uses style b, x uses style c)
    let sec_x = build_section(
        &ll.section_x,
        &ll.component_sep_right,
        buf,
        theme,
        opts,
        styles.c,
        line,
        col,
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
    );

    // Collect active left sections with their background color for separator transitions.
    let mut left_active: Vec<(Vec<Span>, Color)> = Vec::with_capacity(3);
    if !sec_a.is_empty() {
        left_active.push((sec_a, styles.a.bg));
    }
    if !sec_b.is_empty() {
        left_active.push((sec_b, styles.b.bg));
    }
    if !sec_c.is_empty() {
        left_active.push((sec_c, styles.c.bg));
    }

    // Render left sections with powerline `sep_left` transitions.
    let mut x: u16 = 0;
    for (idx, (spans, bg)) in left_active.iter().enumerate() {
        for span in spans {
            x = surface.put_str(x, y, &span.text, span.style, w);
        }
        let next_bg = left_active
            .get(idx + 1)
            .map(|(_, b)| *b)
            .unwrap_or(styles.c.bg);
        if !sep_left.is_empty() && *bg != next_bg {
            let sep_style = style(*bg, next_bg);
            x = surface.put_str(x, y, sep_left, sep_style, w);
        }
    }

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

    // Assemble right-side spans (with leading `sep_right` transitions) so we can right-align cleanly.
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
    if right_w > 0 && right_w <= w {
        let start_x = w - right_w;
        // Avoid overwriting left mode/filename if terminal is very narrow
        let mut rx = start_x.max(x);
        for span in &right_spans {
            rx = surface.put_str(rx, y, &span.text, span.style, w);
        }
    }
}

#[cfg(test)]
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
}
