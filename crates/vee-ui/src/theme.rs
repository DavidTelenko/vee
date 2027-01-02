use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result, anyhow};
use crossterm::style::Color;

const BUILTIN_GRUVBOX: &str = include_str!("../themes/gruvbox.toml");
const BUILTIN_GRUVBOX_TRANSPARENT: &str = include_str!("../themes/gruvbox-transparent.toml");
const BUILTIN_DEFAULT: &str = include_str!("../themes/default.toml");

/// Styling attributes for a single terminal cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Style {
    pub fg: Color,
    pub bg: Color,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub reverse: bool,
    /// Optional colored curly/squiggly underline (SGR `4:3` + underline color, e.g. diagnostics).
    pub undercurl_color: Option<Color>,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            fg: Color::Rgb {
                r: 235,
                g: 219,
                b: 178,
            },
            bg: Color::Rgb { r: 0, g: 0, b: 0 },
            bold: false,
            italic: false,
            underline: false,
            reverse: false,
            undercurl_color: None,
        }
    }
}

impl Style {
    pub const fn new(fg: Color, bg: Color) -> Self {
        Self {
            fg,
            bg,
            bold: false,
            italic: false,
            underline: false,
            reverse: false,
            undercurl_color: None,
        }
    }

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

    pub fn underline(mut self) -> Self {
        self.underline = true;
        self
    }

    pub fn reverse(mut self) -> Self {
        self.reverse = true;
        self
    }

    pub fn undercurl(mut self, color: Color) -> Self {
        self.undercurl_color = Some(color);
        self
    }
}

/// Partial style parsed from a Helix-compatible TOML theme entry.
#[derive(Debug, Clone, Default)]
struct PartialStyle {
    fg: Option<Color>,
    bg: Option<Color>,
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    reverse: Option<bool>,
    reset_bg: bool,
}

impl PartialStyle {
    fn apply_over(&self, base: Style) -> Style {
        let mut s = base;
        if let Some(fg) = self.fg {
            s.fg = fg;
        }
        if self.reset_bg {
            s.bg = Color::Reset;
        } else if let Some(bg) = self.bg {
            s.bg = bg;
        }
        if let Some(b) = self.bold {
            s.bold = b;
        }
        if let Some(i) = self.italic {
            s.italic = i;
        }
        if let Some(u) = self.underline {
            s.underline = u;
        }
        if let Some(r) = self.reverse {
            s.reverse = r;
        }
        s
    }

    fn merge(&mut self, child: PartialStyle) {
        if child.reset_bg {
            self.bg = Some(Color::Reset);
            self.reset_bg = true;
        }
        if let Some(fg) = child.fg {
            self.fg = Some(fg);
        }
        if let Some(bg) = child.bg {
            self.bg = Some(bg);
            self.reset_bg = false;
        }
        if let Some(b) = child.bold {
            self.bold = Some(b);
        }
        if let Some(i) = child.italic {
            self.italic = Some(i);
        }
        if let Some(u) = child.underline {
            self.underline = Some(u);
        }
        if let Some(r) = child.reverse {
            self.reverse = Some(r);
        }
    }
}

/// Resolved editor theme supporting Helix-style TOML files, inheritance, and palettes.
#[derive(Debug, Clone)]
pub struct Theme {
    pub name: String,
    pub normal: Style,
    pub line_nr: Style,
    pub line_nr_active: Style,
    pub cursor_primary: Style,
    pub cursor_secondary: Style,
    pub selection: Style,
    /// Subtle alpha-tinted background for search result matches (`ui.search` / `ui.search.match`),
    /// preserving syntax foreground colors to avoid harsh solid-yellow eye strain.
    pub search_match_bg: Color,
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
    pub finder_bg: Style,
    pub finder_border: Style,
    pub finder_title: Style,
    pub finder_prompt: Style,
    pub finder_selected: Style,
    pub finder_preview: Style,
    pub finder_match: Style,
    pub directory: Style,
    pub hidden: Style,
    pub git_add: Style,
    pub git_change: Style,
    pub git_delete: Style,
    /// Full-line subtle alpha-tinted background for added (`+`) diff lines.
    pub diff_add_bg: Color,
    /// Stronger alpha-tinted background for intraline added words/tokens.
    pub diff_add_emphasis_bg: Color,
    /// Full-line subtle alpha-tinted background for deleted (`-`) diff lines.
    pub diff_delete_bg: Color,
    /// Stronger alpha-tinted background for intraline deleted words/tokens.
    pub diff_delete_emphasis_bg: Color,
    /// Full-line subtle alpha-tinted background for diff hunk header (`@@ ... @@`) lines.
    pub diff_hunk_bg: Color,
    pub diag_error: Style,
    pub diag_warn: Style,
    pub diag_info: Style,
    pub diag_hint: Style,
    pub hop_next_key: Style,
    pub hop_next_key1: Style,
    pub hop_next_key2: Style,
    pub hop_unmatched: Style,
    pub indent_guide: Style,
    pub indent_guide_scope: Style,
    pub quickfix_filename: Style,
    pub quickfix_filename_active: Style,
    pub quickfix_border: Style,
    pub quickfix_linenr: Style,
    pub quickfix_invalid: Style,
    pub linked_header: Style,
    pub linked_header_active: Style,
    pub linked_header_rule: Style,
    pub scopes: HashMap<String, Style>,
}

impl Default for Theme {
    fn default() -> Self {
        Self::gruvbox()
    }
}

impl Theme {
    /// Built-in Gruvbox Dark theme with pure black (`#000000`) background (Neovim preference).
    pub fn gruvbox() -> Self {
        Self::from_toml("gruvbox", BUILTIN_GRUVBOX, None)
            .expect("built-in gruvbox.toml must be valid")
    }

    /// Built-in Gruvbox theme with transparent (`Color::Reset`) background.
    pub fn gruvbox_transparent() -> Self {
        Self::from_toml("gruvbox-transparent", BUILTIN_GRUVBOX_TRANSPARENT, None)
            .expect("built-in gruvbox-transparent.toml must be valid")
    }

    /// Built-in TokyoNight-inspired dark theme.
    pub fn tokyonight() -> Self {
        Self::from_toml("default", BUILTIN_DEFAULT, None)
            .expect("built-in default.toml must be valid")
    }

    /// Lists built-in theme names.
    pub fn builtin_names() -> &'static [&'static str] {
        &["gruvbox", "gruvbox-transparent", "default", "tokyonight"]
    }

    /// Loads a theme by name: searches `themes_dir/<name>.toml` first, then built-in themes.
    pub fn load(name: &str, themes_dir: Option<&Path>) -> Result<Self> {
        let mut raw_entries: HashMap<String, PartialStyle> = HashMap::new();
        let mut palette: HashMap<String, Color> = HashMap::new();
        load_chain(name, themes_dir, 0, &mut palette, &mut raw_entries)?;
        Ok(build_theme(name, &raw_entries))
    }

    /// Parses a Helix-compatible TOML theme string (supporting `inherits` and `[palette]`).
    pub fn from_toml(name: &str, toml_str: &str, themes_dir: Option<&Path>) -> Result<Self> {
        let mut raw_entries: HashMap<String, PartialStyle> = HashMap::new();
        let mut palette: HashMap<String, Color> = HashMap::new();
        parse_toml_into(toml_str, themes_dir, 0, &mut palette, &mut raw_entries)?;
        Ok(build_theme(name, &raw_entries))
    }

    /// Maps a Tree-sitter / `nvim-treesitter` / Helix capture name to a `Style`.
    pub fn style_for_capture(&self, capture: &str) -> Style {
        // 1. Walk dot-separated hierarchy (e.g. "keyword.control.repeat" -> "keyword.control" -> "keyword")
        let mut cur = capture;
        loop {
            if let Some(style) = self.scopes.get(cur) {
                return *style;
            }
            match cur.rsplit_once('.') {
                Some((parent, _)) => cur = parent,
                None => break,
            }
        }

        // 2. Map vim-fugitive, diff, and nvim-treesitter capture names to Helix equivalents
        let exact_fallback: &[&str] = match capture {
            "fugitive.header" | "fugitive.help_header" => &["label", "keyword"],
            "fugitive.help_tag" => &["tag", "attribute"],
            "fugitive.heading" => &["keyword.directive", "attribute", "function"],
            "fugitive.heading.untracked" => &["keyword.control", "keyword", "diff.minus"],
            "fugitive.heading.unstaged" => &["function.macro", "diff.delta", "constant"],
            "fugitive.heading.staged" => &["keyword.control.import", "diff.plus", "function"],
            "fugitive.modifier" => &["type"],
            "fugitive.modifier.untracked" => &["keyword.storage", "diff.minus", "keyword"],
            "fugitive.modifier.unstaged" => &["type", "diff.delta"],
            "fugitive.modifier.staged" => &["diff.plus", "string", "type"],
            "fugitive.instruction" => &["type", "keyword"],
            "fugitive.done" => &["comment"],
            "fugitive.stop" => &["function", "diagnostic.warning"],
            "fugitive.hash" => &["constant", "variable.parameter", "attribute"],
            "fugitive.symbolic_ref" => &["function", "namespace"],
            "fugitive.count" => &["constant.numeric", "constant"],
            "fugitive.blame.hash.0" => &["constant", "attribute"],
            "fugitive.blame.hash.1" => &["function", "string"],
            "fugitive.blame.hash.2" => &["type", "constant.numeric"],
            "fugitive.blame.hash.3" => &["keyword", "label"],
            "fugitive.blame.hash.4" => &["variable.parameter", "property"],
            "fugitive.blame.hash.5" => &["tag", "operator"],
            "diff.hunk" => &["function.macro", "diff.delta", "attribute"],
            "diff.header" => &["keyword.directive", "label", "comment"],
            "variable.member" => &["variable.other.member", "property"],
            "keyword.import" => &["keyword.control.import", "keyword"],
            "string.escape" | "string.regexp" => &["string.special", "constant.character"],
            "character.special" => &["string.special", "constant.character"],
            "constant.macro" => &["function.macro", "constant"],
            "module.builtin" => &["variable.builtin", "namespace"],
            _ => &[],
        };
        for scope in exact_fallback {
            if let Some(style) = self.scopes.get(*scope) {
                return *style;
            }
        }

        let root = capture.split('.').next().unwrap_or(capture);
        let fallback_scopes: &[&str] = match root {
            "repeat" | "conditional" | "exception" => &["keyword.control", "keyword"],
            "include" => &["keyword.control.import", "keyword"],
            "method" => &["function.method", "function"],
            "number" | "float" => &["constant.numeric", "constant"],
            "boolean" => &["constant.builtin", "constant"],
            "character" => &["constant.character", "string"],
            "field" | "property" => &["variable.other.member", "property"],
            "parameter" => &["variable.parameter", "variable"],
            "module" => &["namespace"],
            _ => &[],
        };
        for scope in fallback_scopes {
            if let Some(style) = self.scopes.get(*scope) {
                return *style;
            }
        }

        self.normal
    }
}

fn builtin_toml(name: &str) -> Option<&'static str> {
    match name {
        "gruvbox" => Some(BUILTIN_GRUVBOX),
        "gruvbox-transparent" => Some(BUILTIN_GRUVBOX_TRANSPARENT),
        "default" | "tokyonight" => Some(BUILTIN_DEFAULT),
        _ => None,
    }
}

fn load_chain(
    name: &str,
    themes_dir: Option<&Path>,
    depth: usize,
    palette: &mut HashMap<String, Color>,
    entries: &mut HashMap<String, PartialStyle>,
) -> Result<()> {
    if depth > 8 {
        tracing::warn!(
            target: "vee_ui::theme",
            theme = %name,
            "theme inheritance depth exceeded"
        );
        return Err(anyhow!("theme inheritance depth exceeded for '{name}'"));
    }

    if let Some(dir) = themes_dir {
        let candidate = dir.join(format!("{name}.toml"));
        if candidate.is_file() {
            let content = std::fs::read_to_string(&candidate)
                .with_context(|| format!("reading theme {}", candidate.display()))?;
            return parse_toml_into(&content, themes_dir, depth, palette, entries);
        }
    }

    if let Some(builtin) = builtin_toml(name) {
        return parse_toml_into(builtin, themes_dir, depth, palette, entries);
    }

    tracing::warn!(target: "vee_ui::theme", theme = %name, "theme not found");
    Err(anyhow!("theme '{name}' not found"))
}

fn parse_toml_into(
    toml_str: &str,
    themes_dir: Option<&Path>,
    depth: usize,
    palette: &mut HashMap<String, Color>,
    entries: &mut HashMap<String, PartialStyle>,
) -> Result<()> {
    let table: toml::Table = toml::from_str(toml_str).context("parsing theme TOML")?;

    // 1. Resolve parent theme first if `inherits` is present
    if let Some(parent_name) = table.get("inherits").and_then(|v| v.as_str()) {
        load_chain(parent_name, themes_dir, depth + 1, palette, entries)?;
    }

    // 2. Merge `[palette]` colors (child overrides parent palette entries)
    if let Some(pal_tbl) = table.get("palette").and_then(|v| v.as_table()) {
        for (k, v) in pal_tbl {
            if let Some(s) = v.as_str()
                && let Some(c) = parse_color(s, palette)
            {
                palette.insert(k.clone(), c);
            }
        }
    }

    // 3. Parse all scope entries
    for (key, val) in &table {
        if key == "inherits" || key == "palette" {
            continue;
        }
        if let Some(ps) = parse_style_value(val, palette) {
            entries
                .entry(key.clone())
                .and_modify(|existing| existing.merge(ps.clone()))
                .or_insert(ps);
        }
    }

    Ok(())
}

fn parse_style_value(val: &toml::Value, palette: &HashMap<String, Color>) -> Option<PartialStyle> {
    match val {
        toml::Value::String(s) => {
            let fg = parse_color(s, palette)?;
            Some(PartialStyle {
                fg: Some(fg),
                ..Default::default()
            })
        }
        toml::Value::Table(tbl) => {
            if tbl.is_empty() {
                // Helix convention: `"ui.background" = {}` resets background (transparent)
                return Some(PartialStyle {
                    reset_bg: true,
                    ..Default::default()
                });
            }
            let mut ps = PartialStyle::default();
            if let Some(fg_str) = tbl.get("fg").and_then(|v| v.as_str()) {
                ps.fg = parse_color(fg_str, palette);
            }
            if let Some(bg_str) = tbl.get("bg").and_then(|v| v.as_str()) {
                ps.bg = parse_color(bg_str, palette);
            }
            if let Some(mods) = tbl.get("modifiers").and_then(|v| v.as_array()) {
                for m in mods {
                    if let Some(ms) = m.as_str() {
                        match ms {
                            "bold" => ps.bold = Some(true),
                            "italic" => ps.italic = Some(true),
                            "underlined" | "underline" => ps.underline = Some(true),
                            "reversed" | "reverse" => ps.reverse = Some(true),
                            _ => {}
                        }
                    }
                }
            }
            if tbl.get("underline").is_some() {
                ps.underline = Some(true);
            }
            Some(ps)
        }
        _ => None,
    }
}

fn color_to_rgb(c: Color) -> Option<(u8, u8, u8)> {
    match c {
        Color::Rgb { r, g, b } => Some((r, g, b)),
        Color::Black => Some((0, 0, 0)),
        Color::DarkRed => Some((180, 40, 40)),
        Color::Red => Some((248, 81, 73)),
        Color::DarkGreen => Some((40, 140, 60)),
        Color::Green => Some((46, 160, 67)),
        Color::DarkYellow => Some((180, 140, 40)),
        Color::Yellow => Some((230, 190, 70)),
        Color::DarkBlue => Some((50, 90, 160)),
        Color::Blue => Some((88, 166, 255)),
        Color::DarkMagenta => Some((160, 70, 160)),
        Color::Magenta => Some((210, 120, 210)),
        Color::DarkCyan => Some((50, 140, 150)),
        Color::Cyan => Some((90, 190, 200)),
        Color::Grey | Color::DarkGrey => Some((130, 130, 130)),
        Color::White => Some((235, 235, 235)),
        _ => None,
    }
}

/// Alpha-blends `tint` over `base` (`alpha` in `0.0..=1.0`) to produce a subtle terminal
/// "alpha" background color. When `base` is `Color::Reset` (transparent theme), blends over
/// pure dark `#000000`.
pub fn alpha_blend_bg(tint: Color, base: Color, alpha: f32) -> Color {
    let (tr, tg, tb) = color_to_rgb(tint).unwrap_or((128, 128, 128));
    let (br, bg, bb) = color_to_rgb(base).unwrap_or((0, 0, 0));
    let a = alpha.clamp(0.0, 1.0);
    let inv = 1.0 - a;
    Color::Rgb {
        r: (f32::from(tr) * a + f32::from(br) * inv).round() as u8,
        g: (f32::from(tg) * a + f32::from(bg) * inv).round() as u8,
        b: (f32::from(tb) * a + f32::from(bb) * inv).round() as u8,
    }
}

fn parse_color(s: &str, palette: &HashMap<String, Color>) -> Option<Color> {
    let trimmed = s.trim();
    if let Some(&c) = palette.get(trimmed) {
        return Some(c);
    }
    if let Some(hex) = trimmed.strip_prefix('#')
        && hex.len() == 6
    {
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        return Some(Color::Rgb { r, g, b });
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "default" | "none" | "reset" => Some(Color::Reset),
        "black" => Some(Color::Black),
        "red" => Some(Color::DarkRed),
        "green" => Some(Color::DarkGreen),
        "yellow" => Some(Color::DarkYellow),
        "blue" => Some(Color::DarkBlue),
        "magenta" => Some(Color::DarkMagenta),
        "cyan" => Some(Color::DarkCyan),
        "gray" | "grey" => Some(Color::Grey),
        "light-red" => Some(Color::Red),
        "light-green" => Some(Color::Green),
        "light-yellow" => Some(Color::Yellow),
        "light-blue" => Some(Color::Blue),
        "light-magenta" => Some(Color::Magenta),
        "light-cyan" => Some(Color::Cyan),
        "white" => Some(Color::White),
        _ => None,
    }
}

fn build_theme(name: &str, entries: &HashMap<String, PartialStyle>) -> Theme {
    let mut normal = Style::default();
    if let Some(bg_entry) = entries.get("ui.background") {
        normal = bg_entry.apply_over(normal);
    }
    if let Some(text_entry) = entries.get("ui.text") {
        // Apply ui.text fg/modifiers, but if ui.background explicitly reset bg, keep Color::Reset
        let reset_bg = entries.get("ui.background").is_some_and(|e| e.reset_bg);
        let mut applied = text_entry.apply_over(normal);
        if reset_bg {
            applied.bg = Color::Reset;
        }
        normal = applied;
    }

    let bg_is_reset = normal.bg == Color::Reset;
    let resolve = |keys: &[&str], fallback: Style| -> Style {
        let mut st = fallback;
        for k in keys {
            if let Some(ps) = entries.get(*k) {
                st = ps.apply_over(st);
            }
        }
        st
    };
    let resolve_on_normal = |keys: &[&str], fallback: Style| -> Style {
        let mut st = resolve(keys, fallback);
        if bg_is_reset {
            // If parent theme had explicit bg matching normal, reset when ui.background = {}
            let explicitly_has_distinct_bg = keys.iter().any(|k| {
                entries
                    .get(*k)
                    .and_then(|ps| ps.bg)
                    .is_some_and(|c| c != Color::Rgb { r: 0, g: 0, b: 0 } && c != Color::Reset)
            });
            if !explicitly_has_distinct_bg {
                st.bg = Color::Reset;
            }
        }
        st
    };

    let line_nr = resolve_on_normal(&["ui.linenr"], normal);
    let line_nr_active = resolve_on_normal(&["ui.linenr", "ui.linenr.selected"], line_nr.bold());
    let cursor_primary = resolve(
        &["ui.cursor", "ui.cursor.primary"],
        Style::default().fg(normal.bg).bg(normal.fg).bold(),
    );
    let cursor_secondary = resolve(&["ui.cursor", "ui.cursor.secondary"], cursor_primary);
    let selection = if let Some(ps) = entries.get("ui.selection") {
        ps.apply_over(normal)
    } else {
        normal.reverse()
    };

    let statusline = resolve_on_normal(&["ui.statusline"], normal);
    let statusline_mode_normal = resolve(&["ui.statusline.normal"], cursor_primary);
    let statusline_mode_insert = resolve(&["ui.statusline.insert"], cursor_primary);
    let statusline_mode_visual = resolve(&["ui.statusline.select"], cursor_primary);
    let statusline_mode_command = resolve(&["ui.statusline.command"], cursor_primary);
    let statusline_mode_replace = resolve(&["ui.statusline.replace"], cursor_primary);

    let cmdline = resolve_on_normal(&["ui.cmdline"], normal);
    let float_bg = resolve_on_normal(&["ui.popup"], normal);
    let float_border = resolve_on_normal(&["ui.window"], float_bg);
    let float_selected = if let Some(ps) = entries.get("ui.menu.selected") {
        ps.apply_over(normal)
    } else {
        selection.bold()
    };

    let finder_bg = resolve_on_normal(&["ui.popup", "ui.finder.bg"], float_bg);
    let finder_border = resolve_on_normal(&["ui.window", "ui.finder.border"], float_border);
    let finder_title = resolve_on_normal(
        &["ui.window", "ui.finder.border", "ui.finder.title"],
        finder_border.bold(),
    );
    let finder_prompt = resolve_on_normal(
        &["ui.popup", "ui.finder.bg", "ui.finder.prompt"],
        finder_bg.bold(),
    );
    let finder_selected = if let Some(ps) = entries.get("ui.finder.selected") {
        ps.apply_over(normal)
    } else {
        float_selected
    };
    let finder_preview = resolve_on_normal(
        &["ui.popup", "ui.finder.bg", "ui.finder.preview"],
        finder_bg,
    );
    let finder_match = if let Some(ps) = entries.get("ui.finder.match") {
        ps.apply_over(normal)
    } else {
        Style {
            fg: cursor_secondary.fg,
            bg: cursor_secondary.bg,
            bold: false,
            italic: false,
            underline: false,
            reverse: false,
            undercurl_color: None,
        }
    };

    let git_add = resolve_on_normal(&["diff.plus"], normal);
    let git_change = resolve_on_normal(&["diff.delta"], normal);
    let git_delete = resolve_on_normal(&["diff.minus"], normal);
    let resolve_diff_bg = |keys: &[&str], fallback: Color| -> Color {
        for k in keys {
            if let Some(ps) = entries.get(*k)
                && let Some(bg) = ps.bg
                && bg != Color::Reset
            {
                return bg;
            }
        }
        fallback
    };
    let diff_add_bg = resolve_diff_bg(
        &["ui.diff.add", "diff.plus.bg"],
        alpha_blend_bg(git_add.fg, normal.bg, 0.16),
    );
    let diff_add_emphasis_bg = resolve_diff_bg(
        &["ui.diff.add.emphasis", "diff.plus.emphasis"],
        alpha_blend_bg(git_add.fg, normal.bg, 0.34),
    );
    let diff_delete_bg = resolve_diff_bg(
        &["ui.diff.delete", "diff.minus.bg"],
        alpha_blend_bg(git_delete.fg, normal.bg, 0.16),
    );
    let diff_delete_emphasis_bg = resolve_diff_bg(
        &["ui.diff.delete.emphasis", "diff.minus.emphasis"],
        alpha_blend_bg(git_delete.fg, normal.bg, 0.34),
    );
    let diff_hunk_bg = resolve_diff_bg(
        &["ui.diff.hunk", "diff.hunk.bg"],
        alpha_blend_bg(git_change.fg, normal.bg, 0.14),
    );
    let directory = resolve_on_normal(&["directory", "ui.directory"], git_add.bold());
    let hidden = if entries.contains_key("ui.hidden") {
        resolve_on_normal(&["ui.hidden"], normal)
    } else {
        resolve_on_normal(
            &["comment"],
            Style {
                fg: Color::Rgb {
                    r: 0x92,
                    g: 0x83,
                    b: 0x74,
                },
                bg: normal.bg,
                ..Style::default()
            },
        )
    };

    let diag_error = resolve_on_normal(&["error", "diagnostic.error"], normal.bold());
    let diag_warn = resolve_on_normal(&["warning", "diagnostic.warning"], normal.bold());
    let diag_info = resolve_on_normal(&["info", "diagnostic.info"], normal);
    let diag_hint = resolve_on_normal(&["hint", "diagnostic.hint"], normal);
    let search_match_bg = resolve_diff_bg(
        &["ui.search", "ui.search.match"],
        alpha_blend_bg(diag_info.fg, normal.bg, 0.28),
    );

    // Hop.nvim styles (mirrors hop.lua: RedBold, OrangeBold, YellowBold, Comment)
    let hop_next_key = resolve_on_normal(
        &["ui.hop.next_key"],
        Style {
            fg: Color::Rgb {
                r: 0xfb,
                g: 0x49,
                b: 0x34,
            },
            bg: normal.bg,
            bold: true,
            ..Style::default()
        },
    );
    let hop_next_key1 = resolve_on_normal(
        &["ui.hop.next_key1"],
        Style {
            fg: Color::Rgb {
                r: 0xfe,
                g: 0x80,
                b: 0x19,
            },
            bg: normal.bg,
            bold: true,
            ..Style::default()
        },
    );
    let hop_next_key2 = resolve_on_normal(
        &["ui.hop.next_key2"],
        Style {
            fg: Color::Rgb {
                r: 0xfa,
                g: 0xbd,
                b: 0x2f,
            },
            bg: normal.bg,
            bold: true,
            ..Style::default()
        },
    );
    let hop_unmatched = resolve_on_normal(
        &["ui.hop.unmatched", "comment"],
        Style {
            fg: Color::Rgb {
                r: 0x92,
                g: 0x83,
                b: 0x74,
            },
            bg: normal.bg,
            ..Style::default()
        },
    );

    // Indent guide styles (Helix `ui.virtual.indent-guide` + active scope highlight,
    // matching snacks.indent: NonText/dark2 for regular guides, Special/bright_orange for active scope)
    let indent_guide = resolve_on_normal(&["ui.virtual.indent-guide"], line_nr);
    let indent_guide_scope = resolve_on_normal(
        &[
            "ui.virtual.indent-guide.active",
            "ui.virtual.indent-guide.scope",
        ],
        Style {
            fg: Color::Rgb {
                r: 0xfe,
                g: 0x80,
                b: 0x19,
            },
            bg: normal.bg,
            ..Style::default()
        },
    );

    // Quickfix styles (matching quicker.nvim + gruvbox.nvim screenshot:
    // yellow bold filenames, purple/pink bold active line filename, orange ┃ borders, dim linenrs)
    let quickfix_filename = resolve_on_normal(
        &["ui.quickfix.filename"],
        Style {
            fg: Color::Rgb {
                r: 0xfa,
                g: 0xbd,
                b: 0x2f,
            },
            bg: normal.bg,
            bold: true,
            ..Style::default()
        },
    );
    let quickfix_filename_active = resolve_on_normal(
        &["ui.quickfix.filename.active"],
        Style {
            fg: Color::Rgb {
                r: 0xd3,
                g: 0x86,
                b: 0x9b,
            },
            bg: normal.bg,
            bold: true,
            ..Style::default()
        },
    );
    let quickfix_border = resolve_on_normal(
        &["ui.quickfix.border", "punctuation.delimiter"],
        Style {
            fg: Color::Rgb {
                r: 0xfe,
                g: 0x80,
                b: 0x19,
            },
            bg: normal.bg,
            ..Style::default()
        },
    );
    let quickfix_linenr = resolve_on_normal(&["ui.quickfix.linenr", "ui.linenr"], line_nr);
    let quickfix_invalid =
        resolve_on_normal(&["ui.quickfix.invalid", "ui.hidden", "comment"], hidden);

    let linked_bg = match float_bg.bg {
        Color::Reset => statusline.bg,
        bg => bg,
    };
    let linked_header = resolve_on_normal(
        &["ui.linked.header"],
        Style {
            fg: quickfix_filename.fg,
            bg: linked_bg,
            bold: true,
            ..Style::default()
        },
    );
    let linked_header_active = resolve_on_normal(
        &["ui.linked.header.active"],
        Style {
            fg: quickfix_filename_active.fg,
            bg: linked_bg,
            bold: true,
            ..Style::default()
        },
    );
    let linked_header_rule = resolve_on_normal(
        &["ui.linked.rule"],
        Style {
            fg: line_nr.fg,
            bg: linked_bg,
            ..Style::default()
        },
    );

    // Populate syntax scopes
    let mut scopes = HashMap::new();
    for (k, ps) in entries {
        if !k.starts_with("ui.") {
            let mut st = ps.apply_over(normal);
            if ps.bg.is_none() && !ps.reset_bg {
                st.bg = normal.bg;
            }
            scopes.insert(k.clone(), st);
        }
    }

    Theme {
        name: name.to_string(),
        normal,
        line_nr,
        line_nr_active,
        cursor_primary,
        cursor_secondary,
        selection,
        search_match_bg,
        statusline,
        statusline_mode_normal,
        statusline_mode_insert,
        statusline_mode_visual,
        statusline_mode_command,
        statusline_mode_replace,
        cmdline,
        float_bg,
        float_border,
        float_selected,
        finder_bg,
        finder_border,
        finder_title,
        finder_prompt,
        finder_selected,
        finder_preview,
        finder_match,
        directory,
        hidden,
        git_add,
        git_change,
        git_delete,
        diff_add_bg,
        diff_add_emphasis_bg,
        diff_delete_bg,
        diff_delete_emphasis_bg,
        diff_hunk_bg,
        diag_error,
        diag_warn,
        diag_info,
        diag_hint,
        hop_next_key,
        hop_next_key1,
        hop_next_key2,
        hop_unmatched,
        indent_guide,
        indent_guide_scope,
        quickfix_filename,
        quickfix_filename_active,
        quickfix_border,
        quickfix_linenr,
        quickfix_invalid,
        linked_header,
        linked_header_active,
        linked_header_rule,
        scopes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gruvbox_has_black_background_and_no_italics() {
        let theme = Theme::gruvbox();
        assert_eq!(theme.name, "gruvbox");
        assert_eq!(theme.normal.bg, Color::Rgb { r: 0, g: 0, b: 0 });
        assert_eq!(
            theme.normal.fg,
            Color::Rgb {
                r: 235,
                g: 219,
                b: 178
            }
        );
        // No italics for comments or keywords (matching Neovim gruvbox.lua)
        assert!(!theme.style_for_capture("comment").italic);
        assert!(!theme.style_for_capture("keyword").italic);
        assert!(!theme.style_for_capture("string").italic);
        // Delimiters are bright orange (#fe8019)
        assert_eq!(
            theme.style_for_capture("punctuation.delimiter").fg,
            Color::Rgb {
                r: 254,
                g: 128,
                b: 25
            }
        );
        // Selection & finder_selected must NOT inherit `reverse: true` (which swaps fg/bg to white!)
        assert!(!theme.selection.reverse);
        assert!(!theme.float_selected.reverse);
        assert!(!theme.finder_selected.reverse);
        assert!(!theme.finder_selected.bold);
        assert_eq!(
            theme.finder_selected.bg,
            Color::Rgb {
                r: 0x50,
                g: 0x49,
                b: 0x45
            }
        );
    }

    #[test]
    fn helix_style_inheritance_and_transparent_bg() {
        let theme = Theme::gruvbox_transparent();
        assert_eq!(theme.normal.bg, Color::Reset);
        // Inherits foreground and syntax scopes from gruvbox
        assert_eq!(
            theme.normal.fg,
            Color::Rgb {
                r: 235,
                g: 219,
                b: 178
            }
        );
        assert_eq!(
            theme.style_for_capture("keyword.control.repeat").fg,
            Color::Rgb {
                r: 251,
                g: 73,
                b: 52
            }
        );
        assert_eq!(theme.style_for_capture("keyword").bg, Color::Reset);
        assert_eq!(
            theme.hidden.fg,
            Color::Rgb {
                r: 0x92,
                g: 0x83,
                b: 0x74
            }
        );
        assert_eq!(theme.hidden.bg, Color::Reset);
    }

    #[test]
    fn custom_user_theme_file_overrides_and_inherits() {
        let dir = std::env::temp_dir().join("vee_theme_test_custom");
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(
            dir.join("my-gruvbox.toml"),
            r##"
inherits = "gruvbox"
"keyword" = { fg = "custom_pink", modifiers = ["bold"] }

[palette]
custom_pink = "#ff00ff"
"##,
        )
        .unwrap();

        let theme = Theme::load("my-gruvbox", Some(&dir)).unwrap();
        assert_eq!(theme.normal.bg, Color::Rgb { r: 0, g: 0, b: 0 });
        let kw = theme.style_for_capture("keyword");
        assert_eq!(
            kw.fg,
            Color::Rgb {
                r: 255,
                g: 0,
                b: 255
            }
        );
        assert!(kw.bold);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn diff_alpha_backgrounds_resolved_and_inherited_in_transparent_theme() {
        let gruv = Theme::gruvbox();
        assert_ne!(gruv.diff_add_bg, gruv.normal.bg);
        assert_ne!(gruv.diff_delete_bg, gruv.normal.bg);
        assert_ne!(gruv.diff_hunk_bg, gruv.normal.bg);
        assert_ne!(gruv.diff_add_emphasis_bg, gruv.diff_add_bg);
        assert_ne!(gruv.diff_delete_emphasis_bg, gruv.diff_delete_bg);

        // Transparent theme inherits explicit tinted diff backgrounds while normal.bg stays Reset
        let trans = Theme::gruvbox_transparent();
        assert_eq!(trans.normal.bg, Color::Reset);
        assert_eq!(trans.diff_add_bg, gruv.diff_add_bg);
        assert_eq!(trans.diff_delete_bg, gruv.diff_delete_bg);
        assert_eq!(trans.diff_hunk_bg, gruv.diff_hunk_bg);

        // Custom theme without ui.diff.* keys gets automatic alpha-blended fallbacks
        let custom = Theme::from_toml(
            "minimal",
            r##"
"ui.background" = { bg = "#101010" }
"ui.text" = { fg = "#eeeeee" }
"diff.plus" = { fg = "#00ff00" }
"diff.minus" = { fg = "#ff0000" }
"diff.delta" = { fg = "#0088ff" }
"##,
            None,
        )
        .unwrap();
        assert_ne!(custom.diff_add_bg, custom.normal.bg);
        assert_ne!(custom.diff_delete_bg, custom.normal.bg);
        assert_ne!(custom.diff_add_emphasis_bg, custom.diff_add_bg);
        assert_ne!(custom.diff_delete_emphasis_bg, custom.diff_delete_bg);
    }

    #[test]
    fn search_match_alpha_bg_resolved_inherited_and_blended() {
        let gruv = Theme::gruvbox();
        assert_ne!(gruv.search_match_bg, gruv.normal.bg);
        assert_ne!(gruv.search_match_bg, gruv.statusline_mode_visual.bg);
        assert_eq!(
            gruv.search_match_bg,
            Color::Rgb {
                r: 0x26,
                g: 0x3c,
                b: 0x42
            }
        );

        let trans = Theme::gruvbox_transparent();
        assert_eq!(trans.search_match_bg, gruv.search_match_bg);

        let def = Theme::tokyonight();
        assert_eq!(
            def.search_match_bg,
            Color::Rgb {
                r: 0x23,
                g: 0x43,
                b: 0x4e
            }
        );

        let custom = Theme::from_toml(
            "minimal-search",
            r##"
"ui.background" = { bg = "#000000" }
"ui.text" = { fg = "#eeeeee" }
"diagnostic.info" = { fg = "#83a598" }
"##,
            None,
        )
        .unwrap();
        assert_eq!(
            custom.search_match_bg,
            alpha_blend_bg(
                Color::Rgb {
                    r: 0x83,
                    g: 0xa5,
                    b: 0x98
                },
                Color::Rgb { r: 0, g: 0, b: 0 },
                0.28
            )
        );
    }
}
