use crossterm::style::Color;

/// Styling attributes for a single terminal cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Style {
    pub fg: Color,
    pub bg: Color,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub reverse: bool,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            fg: Color::Rgb {
                r: 212,
                g: 216,
                b: 224,
            },
            bg: Color::Rgb {
                r: 22,
                g: 24,
                b: 30,
            },
            bold: false,
            italic: false,
            underline: false,
            reverse: false,
        }
    }
}

impl Style {
    pub fn fg(mut self, fg: Color) -> Self {
        self.fg = fg;
        self
    }

    pub fn bg(mut self, bg: Color) -> Self {
        self.bg = bg;
        self
    }

    pub fn bold(mut self) -> Self {
        self.bold = true;
        self
    }

    pub fn italic(mut self) -> Self {
        self.italic = true;
        self
    }
}

/// Built-in Neovim-inspired dark theme (TokyoNight / Catppuccin-style).
#[derive(Debug, Clone)]
pub struct Theme {
    pub normal: Style,
    pub line_nr: Style,
    pub line_nr_active: Style,
    pub cursor_primary: Style,
    pub cursor_secondary: Style,
    pub selection: Style,
    pub statusline: Style,
    pub statusline_mode_normal: Style,
    pub statusline_mode_insert: Style,
    pub statusline_mode_visual: Style,
    pub statusline_mode_command: Style,
    pub statusline_mode_replace: Style,
    pub cmdline: Style,
    pub float_bg: Style,
    pub float_border: Style,
    pub float_selected: Style,
    pub git_add: Style,
    pub git_change: Style,
    pub git_delete: Style,
    pub diag_error: Style,
    pub diag_warn: Style,
    pub diag_info: Style,
    pub diag_hint: Style,
}

impl Default for Theme {
    fn default() -> Self {
        let bg = Color::Rgb {
            r: 22,
            g: 24,
            b: 30,
        };
        let fg = Color::Rgb {
            r: 212,
            g: 216,
            b: 224,
        };
        let float_bg_color = Color::Rgb {
            r: 30,
            g: 33,
            b: 42,
        };
        let normal = Style::default().fg(fg).bg(bg);
        Self {
            normal,
            line_nr: normal.fg(Color::Rgb {
                r: 92,
                g: 99,
                b: 112,
            }),
            line_nr_active: normal
                .fg(Color::Rgb {
                    r: 229,
                    g: 192,
                    b: 123,
                })
                .bold(),
            cursor_primary: Style::default()
                .fg(bg)
                .bg(Color::Rgb {
                    r: 122,
                    g: 162,
                    b: 247,
                })
                .bold(),
            cursor_secondary: Style::default()
                .fg(bg)
                .bg(Color::Rgb {
                    r: 187,
                    g: 154,
                    b: 247,
                })
                .bold(),
            selection: normal.bg(Color::Rgb {
                r: 51,
                g: 70,
                b: 124,
            }),
            statusline: Style::default()
                .fg(fg)
                .bg(Color::Rgb {
                    r: 36,
                    g: 40,
                    b: 54,
                }),
            statusline_mode_normal: Style::default()
                .fg(bg)
                .bg(Color::Rgb {
                    r: 122,
                    g: 162,
                    b: 247,
                })
                .bold(),
            statusline_mode_insert: Style::default()
                .fg(bg)
                .bg(Color::Rgb {
                    r: 158,
                    g: 206,
                    b: 106,
                })
                .bold(),
            statusline_mode_visual: Style::default()
                .fg(bg)
                .bg(Color::Rgb {
                    r: 187,
                    g: 154,
                    b: 247,
                })
                .bold(),
            statusline_mode_command: Style::default()
                .fg(bg)
                .bg(Color::Rgb {
                    r: 224,
                    g: 175,
                    b: 104,
                })
                .bold(),
            statusline_mode_replace: Style::default()
                .fg(bg)
                .bg(Color::Rgb {
                    r: 247,
                    g: 118,
                    b: 142,
                })
                .bold(),
            cmdline: normal,
            float_bg: Style::default().fg(fg).bg(float_bg_color),
            float_border: Style::default()
                .fg(Color::Rgb {
                    r: 122,
                    g: 162,
                    b: 247,
                })
                .bg(float_bg_color),
            float_selected: Style::default()
                .fg(fg)
                .bg(Color::Rgb {
                    r: 55,
                    g: 68,
                    b: 102,
                })
                .bold(),
            git_add: normal.fg(Color::Rgb {
                r: 158,
                g: 206,
                b: 106,
            }),
            git_change: normal.fg(Color::Rgb {
                r: 224,
                g: 175,
                b: 104,
            }),
            git_delete: normal.fg(Color::Rgb {
                r: 247,
                g: 118,
                b: 142,
            }),
            diag_error: normal
                .fg(Color::Rgb {
                    r: 247,
                    g: 118,
                    b: 142,
                })
                .bold(),
            diag_warn: normal
                .fg(Color::Rgb {
                    r: 224,
                    g: 175,
                    b: 104,
                })
                .bold(),
            diag_info: normal.fg(Color::Rgb {
                r: 125,
                g: 207,
                b: 255,
            }),
            diag_hint: normal.fg(Color::Rgb {
                r: 115,
                g: 218,
                b: 202,
            }),
        }
    }
}

impl Theme {
    /// Maps a Tree-sitter / `nvim-treesitter` capture name to a `Style`.
    pub fn style_for_capture(&self, capture: &str) -> Style {
        let base = self.normal;
        let root = capture.split('.').next().unwrap_or(capture);
        match root {
            "keyword" | "repeat" | "conditional" | "include" | "exception" => base
                .fg(Color::Rgb {
                    r: 187,
                    g: 154,
                    b: 247,
                })
                .italic(),
            "function" | "method" => base.fg(Color::Rgb {
                r: 122,
                g: 162,
                b: 247,
            }),
            "type" | "constructor" | "namespace" | "module" => base.fg(Color::Rgb {
                r: 42,
                g: 195,
                b: 222,
            }),
            "string" | "character" => base.fg(Color::Rgb {
                r: 158,
                g: 206,
                b: 106,
            }),
            "number" | "float" | "boolean" | "constant" => base.fg(Color::Rgb {
                r: 255,
                g: 158,
                b: 100,
            }),
            "comment" => base
                .fg(Color::Rgb {
                    r: 86,
                    g: 95,
                    b: 137,
                })
                .italic(),
            "operator" | "punctuation" => base.fg(Color::Rgb {
                r: 137,
                g: 221,
                b: 255,
            }),
            "property" | "field" | "attribute" => base.fg(Color::Rgb {
                r: 115,
                g: 218,
                b: 202,
            }),
            "variable" | "parameter" => base.fg(Color::Rgb {
                r: 224,
                g: 175,
                b: 104,
            }),
            "tag" | "label" => base.fg(Color::Rgb {
                r: 247,
                g: 118,
                b: 142,
            }),
            _ => base,
        }
    }
}
