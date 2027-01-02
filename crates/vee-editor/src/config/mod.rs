pub mod defaults;
pub mod keyboard;
pub mod keymap;
pub mod lsp_roots;
mod nvim_lsp_registry {
    include!(concat!(env!("OUT_DIR"), "/nvim_lsp_registry.rs"));
}

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use vee_core::DiagnosticSeverity;
use vee_format::FormatterSpec;
use vee_ui::{
    BorderStyle, FinderLayout, IndentGuidesOptions, ListCharsOptions, LualineOptions,
    PreviewPosition, PromptPosition, ResultsOrder, Theme, VirtualTextOptions, VirtualTextSource,
};

use crate::config::keymap::KeysConfig;
pub use crate::config::lsp_roots::{
    BuiltinLspRootSpec, FileContentCheck, InRootGate, PathGate, RootExclusion, RootFallback,
    RootMarkerEntry, RootPostProcess, RootResolver, StaticMarker, lookup_builtin_lsp_root,
    resolve_root_dir,
};

/// Quickfix list configuration (`[quickfix]` in `config.toml`),
/// taking inspiration from `quicker.nvim`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct QuickfixConfig {
    /// Maximum width of the filename column (left-truncated with `..`).
    pub max_filename_width: usize,
    /// Height fraction of the bottom quickfix horizontal split (`0.1..=0.8`).
    pub height_ratio: f32,
    /// Vertical separator character between filename, line number, and code (`┃`).
    pub vert_border: String,
    /// How to trim leading whitespace from result lines (`"common"` | `"all"` | `"none"`).
    pub trim_leading_whitespace: String,
    /// Autosave strategy when applying magic quickfix edits (`"unmodified"` | `"always"` | `"never"`).
    pub autosave: String,
    /// Default file path used by `:qexport` / `:qimport` (and `<leader>Qs` / `<leader>Ql`) when no path is given.
    pub export_path: String,
}

impl Default for QuickfixConfig {
    fn default() -> Self {
        Self {
            max_filename_width: 30,
            height_ratio: 0.30,
            vert_border: "┃".to_string(),
            trim_leading_whitespace: "common".to_string(),
            autosave: "unmodified".to_string(),
            export_path: ".vee-quickfix".to_string(),
        }
    }
}

impl QuickfixConfig {
    pub fn vert_border_char(&self) -> char {
        self.vert_border.chars().next().unwrap_or('┃')
    }
}

/// Configurable layout & appearance for the floating Finder popup (`[finder]` in `config.toml`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FinderConfig {
    pub width: f32,
    pub height: f32,
    pub prompt: String,
    pub pointer: String,
    pub show_line_numbers: bool,
    pub prompt_position: String,
    pub results_order: String,
    pub preview_position: String,
    pub preview_size: f32,
    pub flex_size: u16,
    pub border: String,
}

impl Default for FinderConfig {
    fn default() -> Self {
        Self {
            width: 1.0,
            height: 1.0,
            prompt: "> ".to_string(),
            pointer: String::new(),
            show_line_numbers: false,
            prompt_position: "bottom".to_string(),
            results_order: "bottom_to_top".to_string(),
            preview_position: "right".to_string(),
            preview_size: 0.4,
            flex_size: 100,
            border: "rounded".to_string(),
        }
    }
}

impl FinderConfig {
    pub fn to_layout(&self) -> FinderLayout {
        FinderLayout {
            width: self.width,
            height: self.height,
            prompt_prefix: self.prompt.clone(),
            pointer: self.pointer.clone(),
            nerd_font: true,
            show_line_numbers: self.show_line_numbers,
            prompt_position: PromptPosition::parse(&self.prompt_position),
            results_order: ResultsOrder::parse(&self.results_order),
            preview_position: PreviewPosition::parse(&self.preview_position),
            preview_size: self.preview_size,
            flex_size: self.flex_size,
            border: BorderStyle::parse(&self.border),
        }
    }
}

/// Zen mode configuration (`[zen]` in `config.toml`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ZenConfig {
    /// Whether to start with zen mode enabled.
    pub start_enabled: bool,
    /// Show line numbers while in zen mode (`false` in `zen.lua`).
    pub show_line_numbers: bool,
    /// Keep left virtual text / signcolumn (git status signs & diagnostic icons) visible in zen mode.
    pub show_signcolumn: bool,
    /// Show invisible whitespace symbols (`listchars`) while in zen mode (`false` hides them).
    pub show_listchars: bool,
}

impl Default for ZenConfig {
    fn default() -> Self {
        Self {
            start_enabled: true,
            show_line_numbers: false,
            show_signcolumn: true,
            show_listchars: false,
        }
    }
}

/// `nvim-spider` subword motion configuration (`[spider]` in `config.toml`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SpiderConfig {
    /// When `true`, `w`/`e`/`b`/`ge` in normal/visual/operator-pending modes use spider motions.
    pub enabled: bool,
    pub skip_insignificant_punctuation: bool,
    pub consistent_operator_pending: bool,
    pub subword_movement: bool,
}

impl Default for SpiderConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            skip_insignificant_punctuation: false,
            consistent_operator_pending: false,
            subword_movement: true,
        }
    }
}

impl SpiderConfig {
    pub fn to_options(&self) -> vee_core::motion::SpiderOptions {
        vee_core::motion::SpiderOptions {
            skip_insignificant_punctuation: self.skip_insignificant_punctuation,
            consistent_operator_pending: self.consistent_operator_pending,
            subword_movement: self.subword_movement,
        }
    }
}

/// `hop.nvim` jump motion configuration (`[hop]` in `config.toml`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct HopConfig {
    pub enabled: bool,
    /// Hint key alphabet (inferred from `hop.lua`: `'qazwsxedcrfvtgbyhnujmikolp'`).
    pub keys: String,
    pub jump_on_sole_occurrence: bool,
    pub case_insensitive: bool,
    pub dim_unmatched: bool,
}

impl Default for HopConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            keys: "qazwsxedcrfvtgbyhnujmikolp".to_string(),
            jump_on_sole_occurrence: false,
            case_insensitive: true,
            dim_unmatched: true,
        }
    }
}

/// `lualine.nvim`-style statusline configuration (`[lualine]` in `config.toml`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LualineConfig {
    pub enabled: bool,
    pub icons_enabled: bool,
    pub section_sep_left: String,
    pub section_sep_right: String,
    pub component_sep_left: String,
    pub component_sep_right: String,
    pub mode_single_char: bool,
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

impl Default for LualineConfig {
    fn default() -> Self {
        let d = LualineOptions::default();
        Self {
            enabled: d.enabled,
            icons_enabled: d.icons_enabled,
            section_sep_left: d.section_sep_left,
            section_sep_right: d.section_sep_right,
            component_sep_left: d.component_sep_left,
            component_sep_right: d.component_sep_right,
            mode_single_char: d.mode_single_char,
            filename_path: d.filename_path,
            modified_symbol: d.modified_symbol,
            readonly_symbol: d.readonly_symbol,
            lsp_icon: d.lsp_icon,
            lsp_done_symbol: d.lsp_done_symbol,
            ignore_lsp: d.ignore_lsp,
            diff_added_symbol: d.diff_added_symbol,
            diff_modified_symbol: d.diff_modified_symbol,
            diff_removed_symbol: d.diff_removed_symbol,
            section_a: d.section_a,
            section_b: d.section_b,
            section_c: d.section_c,
            section_x: d.section_x,
            section_y: d.section_y,
            section_z: d.section_z,
        }
    }
}

impl LualineConfig {
    pub fn to_options(&self) -> LualineOptions {
        LualineOptions {
            enabled: self.enabled,
            icons_enabled: self.icons_enabled,
            section_sep_left: self.section_sep_left.clone(),
            section_sep_right: self.section_sep_right.clone(),
            component_sep_left: self.component_sep_left.clone(),
            component_sep_right: self.component_sep_right.clone(),
            mode_single_char: self.mode_single_char,
            filename_path: self.filename_path,
            modified_symbol: self.modified_symbol.clone(),
            readonly_symbol: self.readonly_symbol.clone(),
            lsp_icon: self.lsp_icon.clone(),
            lsp_done_symbol: self.lsp_done_symbol.clone(),
            ignore_lsp: self.ignore_lsp.clone(),
            diff_added_symbol: self.diff_added_symbol.clone(),
            diff_modified_symbol: self.diff_modified_symbol.clone(),
            diff_removed_symbol: self.diff_removed_symbol.clone(),
            section_a: self.section_a.clone(),
            section_b: self.section_b.clone(),
            section_c: self.section_c.clone(),
            section_x: self.section_x.clone(),
            section_y: self.section_y.clone(),
            section_z: self.section_z.clone(),
        }
    }
}

/// Terminal cursor shape (mirrors Neovim `guicursor` shapes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorShape {
    Block,
    Bar,
    Underline,
    BlinkingBlock,
    BlinkingBar,
    BlinkingUnderline,
}

impl CursorShape {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "bar" | "line" | "beam" | "ver" | "steady_bar" => Self::Bar,
            "underline" | "hor" | "steady_underline" => Self::Underline,
            "blinking_block" | "blink_block" => Self::BlinkingBlock,
            "blinking_bar" | "blinking_line" | "blink_bar" | "blink_line" => Self::BlinkingBar,
            "blinking_underline" | "blink_underline" => Self::BlinkingUnderline,
            _ => Self::Block,
        }
    }

    pub fn is_block(self) -> bool {
        matches!(self, Self::Block | Self::BlinkingBlock)
    }

    pub fn to_crossterm(self) -> crossterm::cursor::SetCursorStyle {
        use crossterm::cursor::SetCursorStyle;
        match self {
            Self::Block => SetCursorStyle::SteadyBlock,
            Self::Bar => SetCursorStyle::SteadyBar,
            Self::Underline => SetCursorStyle::SteadyUnderScore,
            Self::BlinkingBlock => SetCursorStyle::BlinkingBlock,
            Self::BlinkingBar => SetCursorStyle::BlinkingBar,
            Self::BlinkingUnderline => SetCursorStyle::BlinkingUnderScore,
        }
    }
}

/// Per-mode terminal cursor shapes (`[cursor]` in `config.toml`), like Neovim's `guicursor`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CursorShapeConfig {
    pub normal: String,
    pub insert: String,
    pub visual: String,
    pub replace: String,
    pub command: String,
}

impl Default for CursorShapeConfig {
    fn default() -> Self {
        Self {
            normal: "block".to_string(),
            insert: "bar".to_string(),
            visual: "block".to_string(),
            replace: "underline".to_string(),
            command: "bar".to_string(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct EditorOverrides {
    show_line_numbers: Option<bool>,
    relative_line_numbers: Option<bool>,
    linked_line_numbers: Option<bool>,
    linked_relative_line_numbers: Option<bool>,
    show_signcolumn: Option<bool>,
    nerd_font: Option<bool>,
    scrolloff: Option<usize>,
    tab_size: Option<usize>,
    leader: Option<char>,
    trim_trailing_whitespace: Option<bool>,
    enable_lsp: Option<bool>,
    wrap: Option<bool>,
    highlight_yank: Option<bool>,
    highlight_yank_timeout_ms: Option<u64>,
    hide_cmdline: Option<bool>,
    cmdline_completion_delay_ms: Option<u64>,
    clipboard: Option<String>,
    undofile: Option<bool>,
    undodir: Option<PathBuf>,
    ignorecase: Option<bool>,
    smartcase: Option<bool>,
    hlsearch: Option<bool>,
    center_on_half_page_scroll: Option<bool>,
    virtual_text: Option<VirtualTextConfig>,
}

/// Diagnostic source display mode in inline virtual text
/// (maps Neovim's `virtual_text.source = false | true | "if_many"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VirtualTextSourceConfig {
    #[default]
    Never,
    Always,
    IfMany,
}

impl<'de> Deserialize<'de> for VirtualTextSourceConfig {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum RawSource {
            Bool(bool),
            Str(String),
        }

        match RawSource::deserialize(deserializer)? {
            RawSource::Bool(false) => Ok(Self::Never),
            RawSource::Bool(true) => Ok(Self::Always),
            RawSource::Str(s) => match s.trim().to_ascii_lowercase().as_str() {
                "never" | "false" | "off" | "none" => Ok(Self::Never),
                "always" | "true" | "on" => Ok(Self::Always),
                "if_many" | "ifmany" => Ok(Self::IfMany),
                other => Err(serde::de::Error::custom(format!(
                    "invalid virtual_text.source '{other}' (expected false, true, \"never\", \"always\", or \"if_many\")"
                ))),
            },
        }
    }
}

impl VirtualTextSourceConfig {
    pub fn to_ui(self) -> VirtualTextSource {
        match self {
            Self::Never => VirtualTextSource::Never,
            Self::Always => VirtualTextSource::Always,
            Self::IfMany => VirtualTextSource::IfMany,
        }
    }
}

/// Inline diagnostic virtual text configuration (`virtual_text` under `[editor]` or `[virtual_text]`),
/// mapping Neovim's `vim.diagnostic.config({ virtual_text = ... })`.
///
/// Accepts either a boolean (`virtual_text = false` / `true`) or a table:
/// ```toml
/// [editor.virtual_text]
/// enabled = true
/// current_line = true
/// prefix = "■"
/// spacing = 2
/// # severity = "warning" # optional minimum severity: "error" | "warn" | "info" | "hint"
/// # source = "if_many"   # false | true | "never" | "always" | "if_many"
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VirtualTextConfig {
    /// Master toggle for inline virtual diagnostic text (default `true`).
    pub enabled: bool,
    /// Only show virtual text on the cursor's current line (`virtual_text = { current_line = true }`).
    pub current_line: bool,
    /// Prefix glyph/string drawn before the diagnostic message (default `"■"`).
    pub prefix: String,
    /// Number of spaces inserted between end-of-line text and virtual text (default `2`).
    pub spacing: usize,
    /// Optional minimum severity to display (`"error"` | `"warn"` | `"warning"` | `"info"` | `"hint"`).
    pub severity: Option<String>,
    /// Whether to include the diagnostic source label (`false` | `true` | `"never"` | `"always"` | `"if_many"`).
    pub source: VirtualTextSourceConfig,
}

impl Default for VirtualTextConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            current_line: false,
            prefix: "■".to_string(),
            spacing: 2,
            severity: None,
            source: VirtualTextSourceConfig::Never,
        }
    }
}

impl<'de> Deserialize<'de> for VirtualTextConfig {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(default)]
        struct RawVirtualTextTable {
            enabled: bool,
            current_line: bool,
            prefix: String,
            spacing: usize,
            severity: Option<String>,
            source: VirtualTextSourceConfig,
        }

        impl Default for RawVirtualTextTable {
            fn default() -> Self {
                let d = VirtualTextConfig::default();
                Self {
                    enabled: d.enabled,
                    current_line: d.current_line,
                    prefix: d.prefix,
                    spacing: d.spacing,
                    severity: d.severity,
                    source: d.source,
                }
            }
        }

        #[derive(Deserialize)]
        #[serde(untagged)]
        enum RawVirtualText {
            Bool(bool),
            Table(RawVirtualTextTable),
        }

        match RawVirtualText::deserialize(deserializer)? {
            RawVirtualText::Bool(enabled) => Ok(Self {
                enabled,
                ..Self::default()
            }),
            RawVirtualText::Table(t) => Ok(Self {
                enabled: t.enabled,
                current_line: t.current_line,
                prefix: t.prefix,
                spacing: t.spacing,
                severity: t.severity,
                source: t.source,
            }),
        }
    }
}

impl VirtualTextConfig {
    pub fn parsed_min_severity(&self) -> Option<DiagnosticSeverity> {
        let raw = self.severity.as_deref()?.trim().to_ascii_lowercase();
        match raw.as_str() {
            "error" | "err" | "e" => Some(DiagnosticSeverity::Error),
            "warn" | "warning" | "w" => Some(DiagnosticSeverity::Warning),
            "info" | "information" | "i" => Some(DiagnosticSeverity::Info),
            "hint" | "h" => Some(DiagnosticSeverity::Hint),
            _ => None,
        }
    }

    pub fn to_options(&self) -> VirtualTextOptions {
        VirtualTextOptions {
            enabled: self.enabled,
            current_line: self.current_line,
            prefix: self.prefix.clone(),
            spacing: self.spacing,
            min_severity: self.parsed_min_severity(),
            source: self.source.to_ui(),
        }
    }
}

/// Invisible whitespace symbol configuration (`[listchars]` in `config.toml`),
/// replicating Neovim `vim.o.list = true` and `vim.o.listchars = 'tab:· ,trail:·,nbsp:+,space:·'`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ListCharsConfig {
    pub enabled: bool,
    pub space: String,
    pub tab: String,
    pub trail: String,
    pub nbsp: String,
}

impl Default for ListCharsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            space: "·".to_string(),
            tab: "·".to_string(),
            trail: "·".to_string(),
            nbsp: "+".to_string(),
        }
    }
}

impl ListCharsConfig {
    pub fn to_options(&self) -> ListCharsOptions {
        ListCharsOptions {
            enabled: self.enabled,
            space: self.space.chars().next().unwrap_or('·'),
            tab: self.tab.chars().next().unwrap_or('·'),
            trail: self.trail.chars().next().unwrap_or('·'),
            nbsp: self.nbsp.chars().next().unwrap_or('+'),
        }
    }
}

/// Vertical indent guide configuration (`[indent]` in `config.toml`),
/// inspired by `snacks.indent`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct IndentGuidesConfig {
    /// Enable vertical indent guides.
    pub enabled: bool,
    /// Character drawn for regular indent guides (default `"│"`).
    pub char: String,
    /// Highlight the active/focused scope's indent guide in a distinct color.
    pub scope_enabled: bool,
    /// Character drawn for the active scope's indent guide (default `"│"`).
    pub scope_char: String,
    /// Only highlight the active scope in the focused split window.
    pub scope_only_current: bool,
}

impl Default for IndentGuidesConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            char: "│".to_string(),
            scope_enabled: true,
            scope_char: "│".to_string(),
            scope_only_current: true,
        }
    }
}

impl IndentGuidesConfig {
    pub fn to_options(&self, default_tab_size: usize) -> IndentGuidesOptions {
        IndentGuidesOptions {
            enabled: self.enabled,
            ch: self.char.chars().next().unwrap_or('│'),
            scope_enabled: self.scope_enabled,
            scope_ch: self.scope_char.chars().next().unwrap_or('│'),
            scope_only_current: self.scope_only_current,
            indent_width: default_tab_size.max(1),
            active_scope: None,
        }
    }
}

/// `nvim-surround` configuration (`[surround]` in `config.toml`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SurroundConfig {
    /// Enable built-in `nvim-surround` operations (`ys`, `ds`, `cs`, visual `s`, insert `<C-g>s`).
    pub enabled: bool,
    /// Custom surround aliases mapping a single key (e.g. `"j"`) to candidate delimiters.
    pub aliases: HashMap<String, Vec<String>>,
}

impl Default for SurroundConfig {
    fn default() -> Self {
        let mut aliases = HashMap::new();
        // Matches `surround.lua`: `aliases = { ['j'] = { '"', "'", '`' } }`
        aliases.insert(
            "j".to_string(),
            vec!["\"".to_string(), "'".to_string(), "`".to_string()],
        );
        Self {
            enabled: true,
            aliases,
        }
    }
}

impl SurroundConfig {
    pub fn char_aliases(&self) -> HashMap<char, Vec<char>> {
        self.aliases
            .iter()
            .filter_map(|(k, vals)| {
                let mut chars = k.chars();
                let key = chars.next()?;
                if chars.next().is_some() {
                    return None;
                }
                let list: Vec<char> = vals.iter().filter_map(|v| v.chars().next()).collect();
                if list.is_empty() {
                    None
                } else {
                    Some((key, list))
                }
            })
            .collect()
    }
}

/// Tree-sitter configuration (`[treesitter]` in `config.toml`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TreeSitterConfig {
    /// Languages whose parsers/queries should be auto-installed on startup when missing from
    /// `parser_dirs`. Never acts as an allowlist: any parser already present in `parser_dirs`
    /// is used even if not listed here.
    pub ensure_installed: Vec<String>,
    /// Extra directories searched for compiled `<lang>.{so,dylib,dll}` parsers (supports `~/...`).
    pub parser_dirs: Vec<PathBuf>,
    /// Extra directories searched for `<lang>/<query>.scm` files (supports `~/...`).
    pub query_dirs: Vec<PathBuf>,
    /// GitHub `owner/repo` hosting Tree-sitter queries & `parsers.lua` catalog.
    pub queries_repo: String,
    /// Branch/ref in `queries_repo` (default `"main"`).
    pub queries_branch: String,
}

impl Default for TreeSitterConfig {
    fn default() -> Self {
        Self {
            ensure_installed: Vec::new(),
            parser_dirs: Vec::new(),
            query_dirs: Vec::new(),
            queries_repo: vee_syntax::DEFAULT_QUERIES_REPO.to_string(),
            queries_branch: vee_syntax::DEFAULT_QUERIES_BRANCH.to_string(),
        }
    }
}

impl TreeSitterConfig {
    /// All directories searched for compiled Tree-sitter parsers (configured `parser_dirs`
    /// followed by `vee`'s default parser install directory).
    pub fn effective_parser_dirs(&self) -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> = self
            .parser_dirs
            .iter()
            .map(|p| expand_path_vars(p))
            .collect();
        for d in vee_syntax::default_parser_dirs() {
            if !dirs.contains(&d) {
                dirs.push(d);
            }
        }
        dirs
    }

    /// Returns languages listed in `self.ensure_installed` whose compiled parser is not yet present in
    /// any directory in `effective_parser_dirs()`.
    pub fn missing_languages(&self) -> Vec<String> {
        vee_syntax::missing_parsers(&self.ensure_installed, &self.effective_parser_dirs())
    }

    pub fn to_syntax_config(&self) -> vee_syntax::SyntaxConfig {
        vee_syntax::SyntaxConfig {
            ensure_installed: self.ensure_installed.clone(),
            parser_dirs: self
                .parser_dirs
                .iter()
                .map(|p| expand_path_vars(p))
                .collect(),
            query_dirs: self
                .query_dirs
                .iter()
                .map(|p| expand_path_vars(p))
                .collect(),
        }
    }
}

/// Default CSpell configuration filenames used as root markers (covering all official CSpell
/// config flavours: JSON/JSONC, YAML/YML, TOML, JS/TS, dot-variants, `.vscode/`, `.config/`).
pub const DEFAULT_CSPELL_ROOT_MARKERS: &[&str] = vee_spell::CSPELL_ROOT_MARKERS;

/// CSpell-compatible spell checker configuration (`[spell]` in `config.toml` or `config/spell.toml`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SpellConfig {
    /// Master switch for the built-in `vee-spell` LSP server (default `true`).
    pub enabled: bool,
    /// Only attach `vee-spell` when a CSpell root marker exists in the buffer or workspace
    /// ancestor directories (matching Neovim's `h.require_config 'cspell'`). Default `false`.
    pub require_root_markers: bool,
    /// Root marker filenames searched when `require_root_markers = true`.
    pub root_markers: Vec<String>,
    /// Filetypes/languages that always attach `vee-spell` even when `require_root_markers = true`
    /// and no root marker is present (e.g. `["markdown"]`).
    pub always_enabled_filetypes: Vec<String>,
    /// Automatically install missing starter-pack dictionaries (`en_US`, `software-terms`,
    /// `companies`, `filetypes`) in the background when launching `vee` (default `true`).
    pub auto_install_starter_pack: bool,
    /// Optional override for the directory where `:spell install` stores downloaded dictionaries
    /// (supports `~/...` and `%VAR%`). Defaults to `~/.local/share/vee/spell/dictionaries`.
    pub dict_dir: Option<PathBuf>,
    /// Optional extra directories searched for CSpell dictionaries (e.g. Mason's `@cspell` folder).
    pub dict_dirs: Vec<PathBuf>,
    /// Dictionaries to auto-install on startup when missing from `dict_dir`/`dict_dirs`.
    /// Never acts as an allowlist: any dictionary already present in `dict_dir`/`dict_dirs`
    /// is loaded and used even if not listed here.
    pub ensure_installed: Vec<String>,
    /// Minimum word length to spell-check (default `4`).
    pub min_word_length: usize,
    /// Diagnostic severity emitted by `vee-spell`: `"hint"` | `"info"` | `"warning"` | `"error"`.
    pub severity: String,
    /// GitHub `owner/repo` hosting CSpell dictionaries (default `"streetsidesoftware/cspell-dicts"`).
    pub dicts_repo: String,
    /// Branch/ref in `dicts_repo` (default `"main"`).
    pub dicts_branch: String,
}

impl Default for SpellConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            require_root_markers: false,
            root_markers: DEFAULT_CSPELL_ROOT_MARKERS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            always_enabled_filetypes: Vec::new(),
            auto_install_starter_pack: true,
            dict_dir: None,
            dict_dirs: Vec::new(),
            ensure_installed: Vec::new(),
            min_word_length: 4,
            severity: "hint".to_string(),
            dicts_repo: vee_spell::DEFAULT_DICTS_REPO.to_string(),
            dicts_branch: vee_spell::DEFAULT_DICTS_BRANCH.to_string(),
        }
    }
}

impl SpellConfig {
    /// Resolved install directory where `:spell install` writes dictionaries.
    pub fn effective_install_dir(&self) -> Option<PathBuf> {
        self.dict_dir
            .as_deref()
            .map(expand_path_vars)
            .or_else(vee_spell::default_dict_install_dir)
    }

    /// All directories searched for installed CSpell dictionaries (install dir first, then `dict_dirs`).
    pub fn effective_search_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        if let Some(install) = self.effective_install_dir() {
            dirs.push(install);
        }
        for extra in &self.dict_dirs {
            let expanded = expand_path_vars(extra);
            if !dirs.contains(&expanded) {
                dirs.push(expanded);
            }
        }
        dirs
    }

    /// Returns starter-pack dictionaries that should be auto-installed on editor launch.
    pub fn missing_starter_dictionaries(&self) -> Vec<&'static str> {
        if !self.enabled || !self.auto_install_starter_pack {
            return Vec::new();
        }
        vee_spell::missing_starter_dictionaries(&self.effective_search_dirs())
    }

    /// Returns all dictionaries that should be auto-installed on editor launch: missing
    /// starter-pack dictionaries (when `auto_install_starter_pack` is enabled) plus any
    /// dictionaries listed in `self.ensure_installed` that are not yet present in `effective_search_dirs()`.
    pub fn missing_dictionaries_to_install(&self) -> Vec<String> {
        if !self.enabled {
            return Vec::new();
        }
        let mut desired: Vec<String> = Vec::new();
        if self.auto_install_starter_pack {
            desired.extend(
                vee_spell::DEFAULT_BUNDLE_DICTS
                    .iter()
                    .map(|s| (*s).to_string()),
            );
        }
        desired.extend(self.ensure_installed.iter().cloned());
        vee_spell::missing_dictionaries(&desired, &self.effective_search_dirs())
    }

    /// Returns `true` if any configured root marker exists in `file_path`'s parent directory
    /// ancestors or `workspace_root`'s ancestors.
    pub fn has_root_marker(&self, file_path: &Path, workspace_root: &Path) -> bool {
        if self.root_markers.is_empty() {
            return false;
        }
        let check_package_json = self
            .root_markers
            .iter()
            .any(|m| m == "package.json" || m == "cspell.json");
        let check_ancestors = |start: &Path| {
            for dir in start.ancestors() {
                if self.root_markers.iter().any(|m| {
                    if m == "package.json" {
                        vee_spell::package_json_has_cspell_config(&dir.join(m))
                    } else {
                        dir.join(m).exists()
                    }
                }) {
                    return true;
                }
                if check_package_json
                    && vee_spell::package_json_has_cspell_config(&dir.join("package.json"))
                {
                    return true;
                }
            }
            false
        };
        if let Some(parent) = file_path.parent()
            && !parent.as_os_str().is_empty()
            && check_ancestors(parent)
        {
            return true;
        }
        check_ancestors(workspace_root)
    }

    /// Returns whether `vee-spell` should attach to a buffer at `file_path` with `language`.
    pub fn should_attach_to_buffer(
        &self,
        file_path: &Path,
        language: Option<&str>,
        workspace_root: &Path,
    ) -> bool {
        if !self.enabled {
            return false;
        }
        if !self.require_root_markers {
            return true;
        }
        if let Some(lang) = language
            && self
                .always_enabled_filetypes
                .iter()
                .any(|ft| ft.eq_ignore_ascii_case(lang))
        {
            return true;
        }
        self.has_root_marker(file_path, workspace_root)
    }

    /// Builds a `ResolvedLspServer` for the built-in `vee-spell` LSP when enabled and at least one
    /// dictionary is installed in `effective_search_dirs()`.
    pub fn resolved_lsp_server(&self, exe: PathBuf) -> Option<ResolvedLspServer> {
        if !self.enabled {
            return None;
        }
        let search_dirs = self.effective_search_dirs();
        if !vee_spell::has_any_installed_dictionary(&search_dirs) {
            return None;
        }
        self.build_resolved_lsp_server(exe, search_dirs)
    }

    /// Like [`Self::resolved_lsp_server`], using a caller-provided cached check for whether any
    /// dictionary is installed in `effective_search_dirs()`.
    pub fn resolved_lsp_server_with_has_dicts(
        &self,
        exe: PathBuf,
        has_dicts: impl FnOnce(&[PathBuf]) -> bool,
    ) -> Option<ResolvedLspServer> {
        if !self.enabled {
            return None;
        }
        let search_dirs = self.effective_search_dirs();
        if !has_dicts(&search_dirs) {
            return None;
        }
        self.build_resolved_lsp_server(exe, search_dirs)
    }

    fn build_resolved_lsp_server(
        &self,
        exe: PathBuf,
        search_dirs: Vec<PathBuf>,
    ) -> Option<ResolvedLspServer> {
        let mut args = vec!["--spell-lsp".to_string()];
        for dir in search_dirs {
            args.push("--dict-dir".to_string());
            args.push(dir.to_string_lossy().into_owned());
        }
        args.push("--min-word-length".to_string());
        args.push(self.min_word_length.max(1).to_string());
        args.push("--severity".to_string());
        args.push(self.severity.clone());

        let root_markers = if self.root_markers.is_empty() {
            Vec::new()
        } else {
            vec![RootMarkerEntry::Group(self.root_markers.clone())]
        };

        Some(ResolvedLspServer {
            id: "vee-spell".to_string(),
            command: exe,
            display_name: "vee-spell".to_string(),
            args,
            root_resolver: RootResolver::Custom(root_markers),
            // Attachment gating (including `always_enabled_filetypes`) is handled by
            // `SpellConfig::should_attach_to_buffer` before calling `resolve_root_dir`.
            require_root_markers: false,
        })
    }
}

fn default_true() -> bool {
    true
}

/// Returns the user's home directory (`$HOME`, falling back to `%USERPROFILE%` on Windows).
pub fn home_dir() -> Option<PathBuf> {
    vee_core::path::home_dir()
}

/// Expands a leading `~`, `~/`, or `~\` to the user's home directory.
pub fn expand_tilde(path: &Path) -> PathBuf {
    let Some(s) = path.to_str() else {
        return path.to_path_buf();
    };
    if s == "~" {
        if let Some(home) = home_dir() {
            return home;
        }
    } else if let Some(rest) = s.strip_prefix("~/").or_else(|| s.strip_prefix("~\\"))
        && let Some(home) = home_dir()
    {
        return vee_core::path::join_path(&home, rest);
    }
    vee_core::path::normalize_path(path)
}

/// Looks up an environment variable by exact name, falling back to ASCII
/// case-insensitive matching on non-Windows platforms for Windows-style `%VAR%` references.
fn lookup_env_var_ci(name: &str) -> Option<String> {
    if let Ok(val) = std::env::var(name)
        && !val.is_empty()
    {
        return Some(val);
    }
    #[cfg(not(windows))]
    {
        std::env::vars().find_map(|(k, v)| {
            if k.eq_ignore_ascii_case(name) && !v.is_empty() {
                Some(v)
            } else {
                None
            }
        })
    }
    #[cfg(windows)]
    {
        None
    }
}

/// Expands `%VAR%`, `${VAR}`, and `$VAR` environment variables in `s` when set and non-empty.
/// Unknown or unset variables are preserved verbatim.
fn expand_env_vars(s: &str) -> String {
    if !s.contains('%') && !s.contains('$') {
        return s.to_string();
    }
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if let Some(rel_end) = s[i + 1..].find('%') {
                let name = &s[i + 1..i + 1 + rel_end];
                if !name.is_empty()
                    && !name.contains('/')
                    && !name.contains('\\')
                    && let Some(val) = lookup_env_var_ci(name)
                {
                    out.push_str(&val);
                    i += rel_end + 2;
                    continue;
                }
            }
        } else if bytes[i] == b'$' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'{' {
                if let Some(rel_end) = s[i + 2..].find('}') {
                    let name = &s[i + 2..i + 2 + rel_end];
                    if !name.is_empty()
                        && let Ok(val) = std::env::var(name)
                        && !val.is_empty()
                    {
                        out.push_str(&val);
                        i += rel_end + 3;
                        continue;
                    }
                }
            } else if i + 1 < bytes.len()
                && (bytes[i + 1].is_ascii_alphabetic() || bytes[i + 1] == b'_')
            {
                let start = i + 1;
                let mut end = start + 1;
                while end < bytes.len()
                    && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_')
                {
                    end += 1;
                }
                let name = &s[start..end];
                if let Ok(val) = std::env::var(name)
                    && !val.is_empty()
                {
                    out.push_str(&val);
                    i = end;
                    continue;
                }
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Expands leading `~` and environment variables (`%VAR%`, `$VAR`, `${VAR}`),
/// returning a normalized forward-slash path.
pub fn expand_path_vars(path: &Path) -> PathBuf {
    let tilde_expanded = expand_tilde(path);
    let Some(s) = tilde_expanded.to_str() else {
        return tilde_expanded;
    };
    let expanded = expand_env_vars(s);
    let expanded_path = if expanded.starts_with('~') {
        expand_tilde(Path::new(&expanded))
    } else {
        PathBuf::from(expanded)
    };
    vee_core::path::normalize_path(&expanded_path)
}

fn resolve_binary_in_dirs(command: &str, bin_dirs: &[PathBuf]) -> PathBuf {
    let expanded = expand_path_vars(Path::new(command));
    // If user provided an explicit path (absolute or relative with separator), honor it directly.
    if expanded.is_absolute() || command.contains('/') || command.contains('\\') {
        return expanded;
    }
    // Search configured bin_dirs (e.g. Mason bin) in order.
    for dir in bin_dirs {
        let base_dir = expand_path_vars(dir);
        // On Windows, prefer executable extensions (.exe/.cmd/.bat) before an extensionless
        // file (e.g. a POSIX shell shim sitting beside a .cmd wrapper).
        #[cfg(windows)]
        if Path::new(command).extension().is_none() {
            for ext in ["exe", "cmd", "bat"] {
                let win_candidate =
                    vee_core::path::join_path(&base_dir, format!("{command}.{ext}"));
                if win_candidate.is_file() {
                    return win_candidate;
                }
            }
        }
        let candidate = vee_core::path::join_path(&base_dir, command);
        if candidate.is_file() {
            return candidate;
        }
    }
    // Fall back to PATH lookup by returning the bare command name.
    PathBuf::from(command)
}

/// Single language server entry under `[lsp.servers.<lang>]`, `[[lsp.servers.<lang>]]`,
/// or `[lsp.servers.<name>]` (with `filetypes = [...]`) in `config.toml` / `lsp.toml`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LspServerConfig {
    /// Optional explicit server identifier (defaults to named table key or binary basename).
    #[serde(default)]
    pub name: Option<String>,
    /// Optional display label shown in lualine, `:LspInfo`, and `:LspRestart` (defaults to binary basename).
    #[serde(default)]
    pub display_name: Option<String>,
    /// Binary name (resolved via `lsp.bin_dirs` then `PATH`) or explicit path (supports `~/...`).
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Optional root markers searched upward from the buffer's directory to determine `rootUri`.
    /// Supports both flat entries (`[".luarc.json", ".git"]`) and Neovim 0.11+ tiered priority
    /// groups (`[[".luarc.json", ".luarc.jsonc"], [".stylua.toml"], [".git"]]`).
    /// When omitted, inherits the built-in Neovim `nvim-lspconfig` root markers for this server.
    #[serde(default)]
    pub root_markers: Vec<RootMarkerEntry>,
    /// When `true`, the server only attaches if a root marker matches (matching Neovim's
    /// `workspace_required = true`). When omitted, inherits the built-in Neovim default.
    #[serde(default)]
    pub require_root_markers: Option<bool>,
    /// Optional list of filetypes/languages this server attaches to (supports `"*"` for all buffers).
    /// When omitted under `[lsp.servers.<key>]`, `<key>` is treated as the language name.
    #[serde(default)]
    pub filetypes: Vec<String>,
}

/// Configuration value under `[lsp.servers.<key>]`: either a single table or an array of tables
/// (`[[lsp.servers.<lang>]]`) to attach multiple concurrent servers to the same language.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LspServerEntry {
    One(LspServerConfig),
    Many(Vec<LspServerConfig>),
}

impl LspServerEntry {
    pub fn as_slice(&self) -> &[LspServerConfig] {
        match self {
            Self::One(single) => std::slice::from_ref(single),
            Self::Many(list) => list.as_slice(),
        }
    }
}

/// Resolved LSP server ready to bind to a buffer's project root and spawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedLspServer {
    /// Stable logical server identifier (e.g. `lua-language-server`, `rust-analyzer`).
    pub id: String,
    /// Resolved executable path (from explicit path, `bin_dirs` such as Mason, or bare command for `PATH`).
    pub command: PathBuf,
    /// Display name (configured `display_name`, or basename of the binary, e.g. `rust-analyzer`).
    pub display_name: String,
    pub args: Vec<String>,
    pub root_resolver: RootResolver,
    pub require_root_markers: bool,
}

impl ResolvedLspServer {
    /// Resolves the project `root_dir` for `file_path` using this server's root resolver.
    /// Returns `None` if the server should not attach to `file_path`.
    pub fn resolve_root_dir(&self, file_path: &Path, workspace_root: &Path) -> Option<PathBuf> {
        resolve_root_dir(
            file_path,
            workspace_root,
            &self.root_resolver,
            self.require_root_markers,
        )
    }
}

/// `which-key.nvim` live keybinding guide configuration (`[which_key]` in `config.toml`),
/// defaulting to the compact `"helix"` preset.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WhichKeyConfig {
    pub enabled: bool,
    /// Delay in milliseconds before showing the guide popup (`0` shows immediately as keys are typed).
    pub delay_ms: u64,
    /// Layout preset: `"helix"` (bottom-right compact popup) or `"classic"` (bottom multi-column).
    pub preset: String,
    /// Border style: `"rounded"` | `"plain"` | `"double"` | `"none"`.
    pub border: String,
    /// Group labels shown in which-key popups for key prefixes (e.g. `"<leader>s" = "Search"`).
    pub groups: HashMap<String, String>,
}

impl Default for WhichKeyConfig {
    fn default() -> Self {
        let groups = crate::config::defaults::bundled_default_settings_table()
            .get("which_key")
            .and_then(|v| v.get("groups"))
            .and_then(|v| v.as_table())
            .map(|tbl| {
                tbl.iter()
                    .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                    .collect()
            })
            .unwrap_or_default();
        Self {
            enabled: true,
            delay_ms: 200,
            preset: "helix".to_string(),
            border: "rounded".to_string(),
            groups,
        }
    }
}

/// `grapple.nvim` per-branch quick list configuration (`[grapple]` in `config.toml`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct GrappleConfig {
    /// Scope used to partition quick lists (`"git_branch"` | `"git"` | `"cwd"` | `"global"`).
    pub scope: String,
    /// Quick-select keys shown and bound in the Grapple menu (default `"123456789"`).
    pub quick_select: String,
    /// Popup width fraction (`0.2..=1.0`, matching `win_opts.width = 0.95`).
    pub width: f32,
    /// Popup height fraction (`0.2..=1.0`, matching `win_opts.height = 0.8`).
    pub height: f32,
    /// Popup border style (`"rounded"` | `"plain"` | `"double"` | `"none"`).
    pub border: String,
    /// Optional custom save directory (defaults to `~/.local/share/vee/grapple`).
    #[serde(default)]
    pub save_path: Option<PathBuf>,
}

impl Default for GrappleConfig {
    fn default() -> Self {
        Self {
            scope: "git_branch".to_string(),
            quick_select: "123456789".to_string(),
            width: 0.95,
            height: 0.8,
            border: "rounded".to_string(),
            save_path: None,
        }
    }
}

/// Display style for LSP `textDocument/documentColor` previews (`[lsp.document_color].style`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DocumentColorStyleConfig {
    /// Inline virtual text swatch before each color token (matches `vim.lsp.document_color` `'virtual'`).
    #[default]
    Virtual,
    /// Color token background fill with luminance-contrasting foreground.
    Background,
    /// Color token foreground tint.
    Foreground,
}

/// Configuration for LSP `textDocument/documentColor` previews (`[lsp.document_color]`).
///
/// Accepts either a boolean shorthand (`document_color = false`) or a table:
/// ```toml
/// [lsp.document_color]
/// enabled = true
/// style = "virtual"   # "virtual" | "background" | "foreground"
/// symbol = "■ "
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DocumentColorConfig {
    pub enabled: bool,
    pub style: DocumentColorStyleConfig,
    pub symbol: String,
}

impl Default for DocumentColorConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            style: DocumentColorStyleConfig::Virtual,
            symbol: vee_ui::DEFAULT_DOCUMENT_COLOR_SYMBOL.to_string(),
        }
    }
}

impl<'de> Deserialize<'de> for DocumentColorConfig {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(default)]
        struct RawTable {
            enabled: bool,
            style: DocumentColorStyleConfig,
            symbol: String,
        }

        impl Default for RawTable {
            fn default() -> Self {
                let d = DocumentColorConfig::default();
                Self {
                    enabled: d.enabled,
                    style: d.style,
                    symbol: d.symbol,
                }
            }
        }

        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Bool(bool),
            Table(RawTable),
        }

        match Raw::deserialize(deserializer)? {
            Raw::Bool(enabled) => Ok(Self {
                enabled,
                ..Self::default()
            }),
            Raw::Table(t) => Ok(Self {
                enabled: t.enabled,
                style: t.style,
                symbol: t.symbol,
            }),
        }
    }
}

impl DocumentColorConfig {
    pub fn to_options(&self) -> vee_ui::DocumentColorOptions {
        vee_ui::DocumentColorOptions {
            enabled: self.enabled,
            style: match self.style {
                DocumentColorStyleConfig::Virtual => vee_ui::DocumentColorStyle::Virtual,
                DocumentColorStyleConfig::Background => vee_ui::DocumentColorStyle::Background,
                DocumentColorStyleConfig::Foreground => vee_ui::DocumentColorStyle::Foreground,
            },
            symbol: self.symbol.clone(),
        }
    }
}

/// LSP configuration (`[lsp]` in `config.toml`).
/// Optional extra binary directories (e.g. Mason) can be configured via `bin_dirs`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LspConfig {
    /// Master switch for LSP (combined with `editor.enable_lsp`).
    pub enabled: bool,
    /// Extra directories searched for LSP binaries before falling back to `PATH` (supports `~/...`).
    pub bin_dirs: Vec<PathBuf>,
    /// Inline color preview configuration (`textDocument/documentColor`).
    pub document_color: DocumentColorConfig,
    /// Per-language or named server definitions under `[lsp.servers.<key>]` or `[[lsp.servers.<lang>]]`.
    /// Merged on top of built-in defaults.
    pub servers: HashMap<String, LspServerEntry>,
}

impl Default for LspConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            bin_dirs: Vec::new(),
            document_color: DocumentColorConfig::default(),
            servers: HashMap::new(),
        }
    }
}

impl LspConfig {
    /// Built-in default language server definitions.
    pub fn default_servers() -> HashMap<String, LspServerConfig> {
        let mut s = HashMap::new();
        let mut add = |lang: &str, cmd: &str, args: &[&str]| {
            s.insert(
                lang.to_string(),
                LspServerConfig {
                    name: None,
                    display_name: None,
                    command: cmd.to_string(),
                    args: args.iter().map(|a| (*a).to_string()).collect(),
                    enabled: true,
                    root_markers: Vec::new(),
                    require_root_markers: None,
                    filetypes: Vec::new(),
                },
            );
        };
        add("rust", "rust-analyzer", &[]);
        add("python", "pyright-langserver", &["--stdio"]);
        add("lua", "lua-language-server", &[]);
        add("go", "gopls", &[]);
        add("bash", "bash-language-server", &["start"]);
        add("css", "vscode-css-language-server", &["--stdio"]);
        add("html", "vscode-html-language-server", &["--stdio"]);
        add("json", "vscode-json-language-server", &["--stdio"]);
        add("yaml", "yaml-language-server", &["--stdio"]);
        add("toml", "taplo", &["lsp", "stdio"]);
        add("typst", "tinymist", &[]);
        add("typescript", "tsgo", &["--lsp", "--stdio"]);
        add("tsx", "tsgo", &["--lsp", "--stdio"]);
        add("javascript", "tsgo", &["--lsp", "--stdio"]);
        add("jsx", "tsgo", &["--lsp", "--stdio"]);
        add("svelte", "svelteserver", &["--stdio"]);
        add("odin", "ols", &[]);
        add("elixir", "expert", &[]);
        add("c", "clangd", &[]);
        add("cpp", "clangd", &[]);
        add("zig", "zls", &[]);
        add("c3", "c3-lsp", &[]);
        add("nu", "nu", &["--lsp"]);
        add("gleam", "gleam", &["lsp"]);
        s
    }

    /// Resolves a binary name or explicit path against `bin_dirs` (with `~` expansion) and `PATH`.
    pub fn resolve_binary(&self, command: &str) -> PathBuf {
        resolve_binary_in_dirs(command, &self.bin_dirs)
    }

    fn build_resolved(
        &self,
        spec: &LspServerConfig,
        named_key: Option<&str>,
        lang: Option<&str>,
    ) -> ResolvedLspServer {
        let resolved_cmd = self.resolve_binary(&spec.command);
        let binary_name = resolved_cmd
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&spec.command)
            .to_string();
        let display_name = spec
            .display_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| binary_name.clone());
        let id = spec
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| named_key.map(str::to_string))
            .unwrap_or_else(|| binary_name.clone());

        let builtin = lookup_builtin_lsp_root(
            spec.name.as_deref().or(named_key),
            &binary_name,
            &spec.args,
            lang,
        );
        let root_resolver = if !spec.root_markers.is_empty() {
            RootResolver::Custom(spec.root_markers.clone())
        } else if let Some(b) = builtin {
            RootResolver::Builtin(b)
        } else {
            RootResolver::Custom(vec![RootMarkerEntry::single(".git")])
        };
        let require_root_markers = spec
            .require_root_markers
            .unwrap_or_else(|| builtin.is_some_and(|b| b.workspace_required));

        ResolvedLspServer {
            id,
            command: resolved_cmd,
            display_name,
            args: spec.args.clone(),
            root_resolver,
            require_root_markers,
        }
    }

    fn filetype_matches(ft: &str, lang: Option<&str>) -> bool {
        let trimmed = ft.trim();
        if trimmed == "*" {
            return true;
        }
        let Some(lang) = lang else {
            return false;
        };
        if trimmed.eq_ignore_ascii_case(lang) {
            return true;
        }
        vee_core::language::normalize_language_id(trimmed)
            == vee_core::language::normalize_language_id(lang)
    }

    /// Resolves ALL LSP servers configured to attach to a buffer with optional language `lang`.
    ///
    /// Supports:
    /// - `[lsp.servers.<lang>]` (single table overriding the built-in default for `<lang>`)
    /// - `[[lsp.servers.<lang>]]` (array of tables attaching multiple servers to `<lang>`)
    /// - `[lsp.servers.<name>]` with `filetypes = ["html", "tsx"]` or `filetypes = ["*"]`
    pub fn resolve_servers_for_buffer(
        &self,
        lang: Option<&str>,
        fallback_langs: &LanguagesConfig,
    ) -> Vec<ResolvedLspServer> {
        if !self.enabled {
            return Vec::new();
        }
        let mut out: Vec<ResolvedLspServer> = Vec::new();
        let mut seen_ids: HashSet<String> = HashSet::new();
        let mut push_unique = |server: ResolvedLspServer| {
            if seen_ids.insert(server.id.clone()) {
                out.push(server);
            }
        };

        // 1. Primary language-keyed servers (user override -> built-in default -> languages.toml)
        if let Some(lang_str) = lang {
            if let Some(entry) = self.servers.get(lang_str) {
                for spec in entry.as_slice() {
                    if !spec.enabled || spec.command.trim().is_empty() {
                        continue;
                    }
                    if !spec.filetypes.is_empty()
                        && !spec
                            .filetypes
                            .iter()
                            .any(|ft| Self::filetype_matches(ft, Some(lang_str)))
                    {
                        continue;
                    }
                    push_unique(self.build_resolved(spec, None, Some(lang_str)));
                }
            } else if let Some(default_spec) = Self::default_servers().remove(lang_str) {
                push_unique(self.build_resolved(&default_spec, None, Some(lang_str)));
            } else if let Some(entry) = fallback_langs.languages.get(lang_str)
                && let Some(cmd) = entry.lsp_command.as_ref()
                && !cmd.trim().is_empty()
            {
                let spec = LspServerConfig {
                    name: None,
                    display_name: None,
                    command: cmd.clone(),
                    args: entry.lsp_args.clone(),
                    enabled: true,
                    root_markers: Vec::new(),
                    require_root_markers: None,
                    filetypes: Vec::new(),
                };
                push_unique(self.build_resolved(&spec, None, Some(lang_str)));
            }
        }

        // 2. Named / multi-filetype / wildcard (`"*"`) servers under `[lsp.servers.<name>]`
        let mut keys: Vec<&String> = self.servers.keys().collect();
        keys.sort();
        for key in keys {
            if lang.is_some_and(|l| key == l) {
                continue;
            }
            let entry = &self.servers[key];
            let is_many = matches!(entry, LspServerEntry::Many(_));
            for spec in entry.as_slice() {
                if !spec.enabled || spec.command.trim().is_empty() || spec.filetypes.is_empty() {
                    continue;
                }
                if spec
                    .filetypes
                    .iter()
                    .any(|ft| Self::filetype_matches(ft, lang))
                {
                    let named_key = if is_many { None } else { Some(key.as_str()) };
                    push_unique(self.build_resolved(spec, named_key, lang));
                }
            }
        }

        out
    }

    /// Resolves all LSP servers configured for `lang`.
    pub fn resolve_servers(
        &self,
        lang: &str,
        fallback_langs: &LanguagesConfig,
    ) -> Vec<ResolvedLspServer> {
        self.resolve_servers_for_buffer(Some(lang), fallback_langs)
    }

    /// Resolves the primary LSP server configuration and executable path for `lang`.
    /// Priority: `[lsp.servers.<lang>]` in `config.toml` -> built-in Mason defaults -> `languages.toml`.
    pub fn resolve_server(
        &self,
        lang: &str,
        fallback_langs: &LanguagesConfig,
    ) -> Option<ResolvedLspServer> {
        self.resolve_servers(lang, fallback_langs)
            .into_iter()
            .next()
    }
}

/// Single formatter entry under `[format.formatters.<lang>]` in `config.toml`,
/// mirroring `[lsp.servers.<lang>]`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FormatterEntryConfig {
    /// Binary name (resolved via `format.bin_dirs` then `PATH`) or explicit path (supports `~/...`).
    pub command: String,
    /// Arguments passed to the formatter. Supports `{path}` and `$FILENAME` placeholders.
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Optional per-language override of `format.on_save`.
    #[serde(default)]
    pub on_save: Option<bool>,
    /// Optional per-language timeout override in milliseconds.
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

/// Resolved formatter ready to execute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedFormatter {
    pub command: PathBuf,
    pub display_name: String,
    pub args: Vec<String>,
    pub timeout_ms: u64,
    pub on_save: Option<bool>,
}

/// Formatter configuration (`[format]` in `config.toml`), mirroring `[lsp]`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FormatConfig {
    /// Master switch for external + LSP formatting.
    pub enabled: bool,
    /// Format buffers automatically before writing on `:w`.
    pub on_save: bool,
    /// Default timeout in milliseconds for external formatters.
    pub timeout_ms: u64,
    /// Fall back to LSP `textDocument/formatting` if no external formatter is configured or it fails.
    pub lsp_fallback: bool,
    /// Extra directories searched for formatter binaries before falling back to `PATH` (supports `~/...`).
    pub bin_dirs: Vec<PathBuf>,
    /// Per-language overrides under `[format.formatters.<lang>]`. Merged on top of built-in defaults.
    pub formatters: HashMap<String, FormatterEntryConfig>,
}

impl Default for FormatConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            on_save: true,
            timeout_ms: 5_000,
            lsp_fallback: true,
            bin_dirs: Vec::new(),
            formatters: HashMap::new(),
        }
    }
}

impl FormatConfig {
    /// Built-in default external formatter definitions.
    pub fn default_formatters() -> HashMap<String, FormatterEntryConfig> {
        let mut f = HashMap::new();
        let mut add = |lang: &str, cmd: &str, args: &[&str]| {
            f.insert(
                lang.to_string(),
                FormatterEntryConfig {
                    command: cmd.to_string(),
                    args: args.iter().map(|a| (*a).to_string()).collect(),
                    enabled: true,
                    on_save: None,
                    timeout_ms: None,
                },
            );
        };
        add("rust", "rustfmt", &["--edition", "2024"]);
        add("lua", "stylua", &["--stdin-filepath", "{path}", "-"]);
        add(
            "python",
            "black",
            &["-q", "--stdin-filename", "{path}", "-"],
        );
        add("javascript", "oxfmt", &["--stdin-filepath", "{path}"]);
        add("typescript", "oxfmt", &["--stdin-filepath", "{path}"]);
        add("tsx", "oxfmt", &["--stdin-filepath", "{path}"]);
        add("jsx", "oxfmt", &["--stdin-filepath", "{path}"]);
        add("json", "oxfmt", &["--stdin-filepath", "{path}"]);
        add("yaml", "oxfmt", &["--stdin-filepath", "{path}"]);
        add("html", "oxfmt", &["--stdin-filepath", "{path}"]);
        add("css", "oxfmt", &["--stdin-filepath", "{path}"]);
        add("markdown", "oxfmt", &["--stdin-filepath", "{path}"]);
        add("svelte", "oxfmt", &["--stdin-filepath", "{path}"]);
        add("bash", "shfmt", &[]);
        add("sh", "shfmt", &[]);
        add("go", "gofmt", &[]);
        add("c", "clang-format", &["--assume-filename={path}"]);
        add("cpp", "clang-format", &["--assume-filename={path}"]);
        add("toml", "taplo", &["format", "-"]);
        add("typst", "prettypst", &[]);
        add("elixir", "mix", &["format", "-"]);
        add("kotlin", "ktlint", &["--format", "--stdin"]);
        add("sql", "sqruff", &["fix", "-"]);
        f
    }

    /// Resolves a binary name or explicit path against `bin_dirs` (with `~` expansion) and `PATH`.
    pub fn resolve_binary(&self, command: &str) -> PathBuf {
        resolve_binary_in_dirs(command, &self.bin_dirs)
    }

    /// Returns whether format-on-save should run for `lang`.
    pub fn should_format_on_save(&self, lang: &str) -> bool {
        if !self.enabled {
            return false;
        }
        if let Some(user_spec) = self.formatters.get(lang) {
            if !user_spec.enabled {
                return false;
            }
            if let Some(override_on_save) = user_spec.on_save {
                return override_on_save;
            }
        }
        self.on_save
    }

    /// Resolves the external formatter configuration and executable path for `lang`.
    /// Priority: `[format.formatters.<lang>]` in `config.toml` -> built-in Mason defaults -> `languages.toml`.
    pub fn resolve_formatter(
        &self,
        lang: &str,
        fallback_langs: &LanguagesConfig,
    ) -> Option<ResolvedFormatter> {
        if !self.enabled {
            return None;
        }
        let spec = if let Some(user_spec) = self.formatters.get(lang) {
            if !user_spec.enabled || user_spec.command.trim().is_empty() {
                return None;
            }
            user_spec.clone()
        } else if let Some(default_spec) = Self::default_formatters().remove(lang) {
            default_spec
        } else {
            let entry = fallback_langs.languages.get(lang)?;
            let cmd = entry.formatter_command.as_ref()?;
            if cmd.trim().is_empty() {
                return None;
            }
            FormatterEntryConfig {
                command: cmd.clone(),
                args: entry.formatter_args.clone(),
                enabled: true,
                on_save: None,
                timeout_ms: None,
            }
        };

        let resolved_cmd = self.resolve_binary(&spec.command);
        let display_name = resolved_cmd
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&spec.command)
            .to_string();

        Some(ResolvedFormatter {
            command: resolved_cmd,
            display_name,
            args: spec.args,
            timeout_ms: spec.timeout_ms.unwrap_or(self.timeout_ms),
            on_save: spec.on_save,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct EditorConfig {
    pub theme: String,
    pub show_line_numbers: bool,
    pub relative_line_numbers: bool,
    pub linked_line_numbers: bool,
    pub linked_relative_line_numbers: bool,
    pub show_signcolumn: bool,
    pub nerd_font: bool,
    pub scrolloff: usize,
    pub tab_size: usize,
    pub leader: char,
    pub trim_trailing_whitespace: bool,
    pub enable_lsp: bool,
    pub wrap: bool,
    pub highlight_yank: bool,
    pub highlight_yank_timeout_ms: u64,
    pub hide_cmdline: bool,
    /// Debounce delay in milliseconds before showing `:` Ex command completion popup (0 = instant).
    pub cmdline_completion_delay_ms: u64,
    /// System clipboard sync mode (`"unnamedplus"` | `"unnamed"` | `"none"`).
    /// Defaults to `"unnamedplus"`.
    pub clipboard: String,
    /// Persist compressed non-linear undo history across restarts (Neovim `vim.o.undofile = true`).
    pub undofile: bool,
    /// Optional override directory for persisted undo files (defaults to `~/.local/state/vee/undo`).
    #[serde(default)]
    pub undodir: Option<PathBuf>,
    /// Case-insensitive buffer search (`/` and `?`), matching Neovim `vim.o.ignorecase = true`.
    pub ignorecase: bool,
    /// Override `ignorecase` when search pattern contains an uppercase letter (`vim.o.smartcase = true`).
    pub smartcase: bool,
    /// Keep all search matches highlighted in the buffer after confirming a search (`vim.o.hlsearch`).
    /// Defaults to `false` (no persistent search highlight; live incsearch while typing still highlights).
    pub hlsearch: bool,
    /// Center cursor vertically (`zz`) after `half_page_up` / `half_page_down`.
    pub center_on_half_page_scroll: bool,
    /// Inline diagnostic virtual text settings (`virtual_text` / `[editor.virtual_text]` / `[virtual_text]`).
    #[serde(default)]
    pub virtual_text: VirtualTextConfig,
    /// Optional Helix-style `[editor]` table (overrides top-level fields if present).
    #[serde(default, skip_serializing)]
    editor: Option<EditorOverrides>,
    /// User keybindings under `[keys.normal]`, `[keys.insert]`, `[keys.visual]`, `[keys.oil]`.
    #[serde(default)]
    pub keys: KeysConfig,
    /// Finder popup size, layout, and border settings (`[finder]`).
    #[serde(default)]
    pub finder: FinderConfig,
    /// Quickfix list settings (`[quickfix]`).
    #[serde(default)]
    pub quickfix: QuickfixConfig,
    /// Zen mode settings (`[zen]`).
    #[serde(default)]
    pub zen: ZenConfig,
    /// `nvim-spider` subword motion settings (`[spider]`).
    #[serde(default)]
    pub spider: SpiderConfig,
    /// `hop.nvim` jump motion settings (`[hop]`).
    #[serde(default)]
    pub hop: HopConfig,
    /// `lualine.nvim`-style statusline settings (`[lualine]`).
    #[serde(default)]
    pub lualine: LualineConfig,
    /// Per-mode terminal cursor shapes (`[cursor]`).
    #[serde(default)]
    pub cursor: CursorShapeConfig,
    /// Invisible whitespace symbols (`[listchars]`).
    #[serde(default)]
    pub listchars: ListCharsConfig,
    /// Vertical indent guides & focused scope highlighting (`[indent]`).
    #[serde(default)]
    pub indent: IndentGuidesConfig,
    /// Tree-sitter languages, parser search dirs, and query search dirs (`[treesitter]`).
    #[serde(default)]
    pub treesitter: TreeSitterConfig,
    /// CSpell-compatible spell checker dictionaries and LSP settings (`[spell]`).
    #[serde(default)]
    pub spell: SpellConfig,
    /// `nvim-surround` settings & aliases (`[surround]`).
    #[serde(default)]
    pub surround: SurroundConfig,
    /// LSP server binary paths & Mason piggyback settings (`[lsp]`).
    #[serde(default)]
    pub lsp: LspConfig,
    /// Per-language formatter configuration & format-on-save settings (`[format]`).
    #[serde(default)]
    pub format: FormatConfig,
    /// `which-key.nvim` live keybinding guide popup (`[which_key]`).
    #[serde(default)]
    pub which_key: WhichKeyConfig,
    /// `grapple.nvim` per-branch quick list (`[grapple]`).
    #[serde(default)]
    pub grapple: GrappleConfig,
    /// `nvim-cmp` inline code completion settings & sources (`[cmp]`).
    #[serde(default)]
    pub cmp: CmpConfig,
    /// `nvim-autopairs` auto-closing brackets/quotes and smart `<CR>` indentation (`[autopairs]`).
    #[serde(default)]
    pub autopairs: AutopairsConfig,
    /// Auto-closing markup/JSX tags when typing `>` (`[autotag]`).
    #[serde(default)]
    pub autotag: AutotagConfig,
    /// Automatic buffer saving configuration (`[auto_save]`).
    #[serde(default)]
    pub auto_save: AutoSaveConfig,
    /// Persistent file logging configuration (`[log]`).
    #[serde(default)]
    pub log: LogConfig,
}

/// Persistent file logging configuration (`[log]` in `config.toml`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct LogConfig {
    /// Log verbosity (`"off"` | `"error"` | `"warning"` / `"warn"` | `"info"` | `"debug"` | `"trace"`).
    pub level: String,
    /// Optional custom log file path (defaults to `~/.local/share/vee/vee.log` or `%LOCALAPPDATA%\vee\vee.log`).
    #[serde(default)]
    pub file: Option<PathBuf>,
    /// Maximum size in bytes before rotating to `<file>.old` (default 5 MiB).
    pub max_size_bytes: u64,
}

impl Default for LogConfig {
    fn default() -> Self {
        Self {
            level: "info".to_string(),
            file: None,
            max_size_bytes: vee_core::logging::DEFAULT_MAX_LOG_BYTES,
        }
    }
}

impl LogConfig {
    /// Parses `self.level`, returning `(resolved_level, was_valid)`.
    pub fn parse_level(&self) -> (vee_core::LogLevel, bool) {
        match vee_core::LogLevel::parse(&self.level) {
            Some(lvl) => (lvl, true),
            None => (vee_core::LogLevel::Info, false),
        }
    }

    pub fn resolved_level(&self) -> vee_core::LogLevel {
        let (lvl, valid) = self.parse_level();
        if !valid {
            tracing::warn!(
                target: "vee_editor::config",
                configured = %self.level,
                "invalid [log].level value; falling back to 'info'"
            );
        }
        lvl
    }

    pub fn resolved_log_path(&self) -> Option<PathBuf> {
        self.file
            .as_deref()
            .map(expand_path_vars)
            .or_else(vee_core::default_log_path)
    }
}

/// Trigger policy for automatic file saving (`[auto_save].mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AutoSaveMode {
    #[default]
    Off,
    OnFocusLost,
    OnInsertLeave,
    OnModeChange,
    OnBufferSwitch,
    AfterDelay,
}

impl AutoSaveMode {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "off" | "none" | "false" => Some(Self::Off),
            "on_focus_lost" | "focus_lost" => Some(Self::OnFocusLost),
            "on_insert_leave" | "insert_leave" => Some(Self::OnInsertLeave),
            "on_mode_change" | "mode_change" => Some(Self::OnModeChange),
            "on_buffer_switch" | "buffer_switch" => Some(Self::OnBufferSwitch),
            "after_delay" | "delay" => Some(Self::AfterDelay),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::OnFocusLost => "on_focus_lost",
            Self::OnInsertLeave => "on_insert_leave",
            Self::OnModeChange => "on_mode_change",
            Self::OnBufferSwitch => "on_buffer_switch",
            Self::AfterDelay => "after_delay",
        }
    }
}

/// Configuration for automatic file saving (`[auto_save]`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct AutoSaveConfig {
    pub mode: AutoSaveMode,
    /// Debounce delay in milliseconds used when `mode = "after_delay"`.
    pub delay_ms: u64,
    /// Run configured formatter on auto-save (skipped while in Insert mode).
    pub format_on_auto_save: bool,
}

impl Default for AutoSaveConfig {
    fn default() -> Self {
        Self {
            mode: AutoSaveMode::Off,
            delay_ms: 1000,
            format_on_auto_save: false,
        }
    }
}

/// Configuration for built-in `nvim-autopairs` (`[autopairs]`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct AutopairsConfig {
    pub enabled: bool,
    pub map_cr: bool,
    pub map_bs: bool,
    pub enable_moveright: bool,
    pub enable_check_bracket_line: bool,
    pub enable_bracket_in_quote: bool,
    pub check_ts: bool,
    pub cmp_confirm_parens: bool,
    pub disable_in_oil: bool,
}

impl Default for AutopairsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            map_cr: true,
            map_bs: true,
            enable_moveright: true,
            enable_check_bracket_line: true,
            enable_bracket_in_quote: true,
            check_ts: true,
            cmp_confirm_parens: true,
            disable_in_oil: true,
        }
    }
}

/// Configuration for automatic closing tags (`[autotag]`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct AutotagConfig {
    pub enabled: bool,
    /// Filetypes / extensions where autotag is active (e.g. `html`, `xml`, `svg`, `tsx`, `jsx`).
    pub filetypes: Vec<String>,
}

impl Default for AutotagConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            filetypes: vec![
                "html".into(),
                "xml".into(),
                "svg".into(),
                "tsx".into(),
                "jsx".into(),
                "svelte".into(),
                "vue".into(),
                "astro".into(),
                "heex".into(),
                "php".into(),
            ],
        }
    }
}

impl AutotagConfig {
    /// Returns `true` if autotag is enabled and applies to a buffer with `language` / `path`.
    pub fn applies_to(&self, language: Option<&str>, path: Option<&Path>) -> bool {
        if !self.enabled {
            return false;
        }
        let ext = path
            .and_then(|p| p.extension())
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        let lang = language.map(str::to_ascii_lowercase);

        self.filetypes.iter().any(|raw| {
            let ft = raw.trim().to_ascii_lowercase();
            if ft.is_empty() {
                return false;
            }
            if ext.as_deref() == Some(ft.as_str()) {
                return true;
            }
            if lang.as_deref() == Some(ft.as_str()) {
                return true;
            }
            // Allow normalized aliases (e.g. `typescriptreact` -> `tsx`, `svg` -> `xml`),
            // except keep `jsx` scoped to `.jsx` / explicit `jsx` rather than all plain `.js` files.
            if ft != "jsx" {
                let norm = vee_core::normalize_language_id(&ft);
                if lang.as_deref() == Some(norm.as_ref()) {
                    return true;
                }
            }
            false
        })
    }
}

/// Configuration for a single `nvim-cmp` completion source (`[[cmp.sources]]`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct CmpSourceConfig {
    /// Built-in source name: `"lsp"`, `"path"`, `"buffer"`, `"spell"`.
    pub name: String,
    /// Source group index (lower = higher priority, matching `nvim-cmp`).
    pub group_index: usize,
    /// Relative priority within the same group (higher = ranked first).
    pub priority: i32,
    /// Optional override for minimum keyword length before auto-triggering this source.
    pub keyword_length: Option<usize>,
    /// Optional cap on items contributed by this source.
    pub max_item_count: Option<usize>,
    /// Enable/disable this source without removing it from config.
    pub enabled: bool,
}

impl Default for CmpSourceConfig {
    fn default() -> Self {
        Self {
            name: "buffer".to_string(),
            group_index: 2,
            priority: 500,
            keyword_length: None,
            max_item_count: None,
            enabled: true,
        }
    }
}

/// `nvim-cmp` style inline completion configuration (`[cmp]` in `config.toml`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct CmpConfig {
    pub enabled: bool,
    pub auto_trigger: bool,
    pub min_keyword_length: usize,
    pub max_items: usize,
    pub sources: Vec<CmpSourceConfig>,
}

impl Default for CmpConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            auto_trigger: true,
            min_keyword_length: 1,
            max_items: 20,
            sources: vec![
                CmpSourceConfig {
                    name: "lsp".to_string(),
                    group_index: 1,
                    priority: 1000,
                    keyword_length: Some(1),
                    max_item_count: None,
                    enabled: true,
                },
                CmpSourceConfig {
                    name: "path".to_string(),
                    group_index: 2,
                    priority: 700,
                    keyword_length: Some(0),
                    max_item_count: None,
                    enabled: true,
                },
                CmpSourceConfig {
                    name: "buffer".to_string(),
                    group_index: 2,
                    priority: 500,
                    keyword_length: Some(2),
                    max_item_count: None,
                    enabled: true,
                },
                CmpSourceConfig {
                    name: "spell".to_string(),
                    group_index: 3,
                    priority: 300,
                    keyword_length: Some(3),
                    max_item_count: Some(5),
                    enabled: true,
                },
            ],
        }
    }
}

impl Default for EditorConfig {
    fn default() -> Self {
        Self {
            theme: "gruvbox".to_string(),
            show_line_numbers: true,
            relative_line_numbers: true,
            linked_line_numbers: false,
            linked_relative_line_numbers: false,
            show_signcolumn: true,
            nerd_font: true,
            scrolloff: 8,
            tab_size: 4,
            leader: ' ',
            trim_trailing_whitespace: true,
            enable_lsp: true,
            wrap: true,
            highlight_yank: true,
            highlight_yank_timeout_ms: 200,
            hide_cmdline: true,
            cmdline_completion_delay_ms: 500,
            clipboard: "unnamedplus".to_string(),
            undofile: true,
            undodir: None,
            ignorecase: true,
            smartcase: true,
            hlsearch: false,
            center_on_half_page_scroll: true,
            virtual_text: VirtualTextConfig::default(),
            editor: None,
            keys: KeysConfig::default(),
            finder: FinderConfig::default(),
            quickfix: QuickfixConfig::default(),
            zen: ZenConfig::default(),
            spider: SpiderConfig::default(),
            hop: HopConfig::default(),
            lualine: LualineConfig::default(),
            cursor: CursorShapeConfig::default(),
            listchars: ListCharsConfig::default(),
            indent: IndentGuidesConfig::default(),
            treesitter: TreeSitterConfig::default(),
            spell: SpellConfig::default(),
            surround: SurroundConfig::default(),
            lsp: LspConfig::default(),
            format: FormatConfig::default(),
            which_key: WhichKeyConfig::default(),
            grapple: GrappleConfig::default(),
            cmp: CmpConfig::default(),
            autopairs: AutopairsConfig::default(),
            autotag: AutotagConfig::default(),
            auto_save: AutoSaveConfig::default(),
            log: LogConfig::default(),
        }
    }
}

impl EditorConfig {
    fn apply_editor_overrides(&mut self) {
        if let Some(ov) = self.editor.take() {
            if let Some(v) = ov.show_line_numbers {
                self.show_line_numbers = v;
            }
            if let Some(v) = ov.relative_line_numbers {
                self.relative_line_numbers = v;
            }
            if let Some(v) = ov.linked_line_numbers {
                self.linked_line_numbers = v;
            }
            if let Some(v) = ov.linked_relative_line_numbers {
                self.linked_relative_line_numbers = v;
            }
            if let Some(v) = ov.show_signcolumn {
                self.show_signcolumn = v;
            }
            if let Some(v) = ov.nerd_font {
                self.nerd_font = v;
            }
            if let Some(v) = ov.scrolloff {
                self.scrolloff = v;
            }
            if let Some(v) = ov.tab_size {
                self.tab_size = v;
            }
            if let Some(v) = ov.leader {
                self.leader = v;
            }
            if let Some(v) = ov.trim_trailing_whitespace {
                self.trim_trailing_whitespace = v;
            }
            if let Some(v) = ov.enable_lsp {
                self.enable_lsp = v;
            }
            if let Some(v) = ov.wrap {
                self.wrap = v;
            }
            if let Some(v) = ov.highlight_yank {
                self.highlight_yank = v;
            }
            if let Some(v) = ov.highlight_yank_timeout_ms {
                self.highlight_yank_timeout_ms = v;
            }
            if let Some(v) = ov.hide_cmdline {
                self.hide_cmdline = v;
            }
            if let Some(v) = ov.cmdline_completion_delay_ms {
                self.cmdline_completion_delay_ms = v;
            }
            if let Some(v) = ov.clipboard {
                self.clipboard = v;
            }
            if let Some(v) = ov.undofile {
                self.undofile = v;
            }
            if let Some(v) = ov.undodir {
                self.undodir = Some(v);
            }
            if let Some(v) = ov.ignorecase {
                self.ignorecase = v;
            }
            if let Some(v) = ov.smartcase {
                self.smartcase = v;
            }
            if let Some(v) = ov.hlsearch {
                self.hlsearch = v;
            }
            if let Some(v) = ov.center_on_half_page_scroll {
                self.center_on_half_page_scroll = v;
            }
            if let Some(v) = ov.virtual_text {
                self.virtual_text = v;
            }
        }
    }

    /// Parses `config.toml` supporting both flat fields and Helix-style `[editor]` + `[keys.*]`.
    pub fn from_toml_str(s: &str) -> anyhow::Result<Self> {
        let overlay: toml::Table = toml::from_str(s)?;
        Self::from_toml_table(overlay)
    }

    /// Deserializes an `EditorConfig` from a merged `toml::Table`, overlaying user settings
    /// on top of the bundled `defaults/` settings table.
    fn from_toml_table(table: toml::Table) -> anyhow::Result<Self> {
        let mut base = crate::config::defaults::bundled_default_settings_table().clone();
        if table.contains_key("virtual_text")
            && !table
                .get("editor")
                .and_then(|v| v.as_table())
                .is_some_and(|e| e.contains_key("virtual_text"))
            && let Some(toml::Value::Table(ed)) = base.get_mut("editor")
        {
            ed.remove("virtual_text");
        }
        merge_toml_tables(&mut base, table);
        let mut cfg: Self = toml::Value::Table(base).try_into()?;
        cfg.apply_editor_overrides();
        Ok(cfg)
    }

    /// Loads `config.toml` from `path`, recursively resolving any top-level `imports = [...]`.
    /// Imported files are merged in order; the importing file's own keys override imported ones.
    pub fn from_file(path: &Path) -> anyhow::Result<Self> {
        let mut visited = HashSet::new();
        let merged = load_toml_table_with_imports(path, &mut visited)?;
        Self::from_toml_table(merged)
    }

    /// Loads `config.toml` (and any `imports`) from a configuration directory.
    pub fn from_dir(dir: &Path) -> anyhow::Result<Self> {
        Self::from_file(&dir.join("config.toml"))
    }

    pub fn uses_system_clipboard(&self) -> bool {
        crate::editor::clipboard::ClipboardMode::parse(&self.clipboard).uses_system_by_default()
    }

    pub fn resolved_undo_dir(&self) -> Option<PathBuf> {
        if let Some(dir) = &self.undodir {
            return Some(expand_tilde(dir));
        }
        state_dir().map(|d| d.join("undo"))
    }

    pub fn resolved_grapple_dir(&self) -> Option<PathBuf> {
        if let Some(dir) = &self.grapple.save_path {
            return Some(expand_tilde(dir));
        }
        data_dir().map(|d| d.join("grapple"))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LanguageEntry {
    pub lsp_command: Option<String>,
    #[serde(default)]
    pub lsp_args: Vec<String>,
    pub formatter_command: Option<String>,
    #[serde(default)]
    pub formatter_args: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LanguagesConfig {
    #[serde(default)]
    pub languages: HashMap<String, LanguageEntry>,
}

impl Default for LanguagesConfig {
    fn default() -> Self {
        let mut languages = HashMap::new();
        languages.insert(
            "rust".into(),
            LanguageEntry {
                lsp_command: Some("rust-analyzer".into()),
                lsp_args: vec![],
                formatter_command: Some("rustfmt".into()),
                formatter_args: vec!["--edition".into(), "2024".into()],
            },
        );
        languages.insert(
            "python".into(),
            LanguageEntry {
                lsp_command: Some("pyright-langserver".into()),
                lsp_args: vec!["--stdio".into()],
                formatter_command: Some("ruff".into()),
                formatter_args: vec!["format".into(), "-".into()],
            },
        );
        languages.insert(
            "javascript".into(),
            LanguageEntry {
                lsp_command: Some("typescript-language-server".into()),
                lsp_args: vec!["--stdio".into()],
                formatter_command: Some("prettier".into()),
                formatter_args: vec!["--parser".into(), "babel".into()],
            },
        );
        languages.insert(
            "typescript".into(),
            LanguageEntry {
                lsp_command: Some("typescript-language-server".into()),
                lsp_args: vec!["--stdio".into()],
                formatter_command: Some("prettier".into()),
                formatter_args: vec!["--parser".into(), "typescript".into()],
            },
        );
        languages.insert(
            "c".into(),
            LanguageEntry {
                lsp_command: Some("clangd".into()),
                lsp_args: vec![],
                formatter_command: Some("clang-format".into()),
                formatter_args: vec![],
            },
        );
        languages.insert(
            "bash".into(),
            LanguageEntry {
                lsp_command: Some("bash-language-server".into()),
                lsp_args: vec!["start".into()],
                formatter_command: Some("shfmt".into()),
                formatter_args: vec![],
            },
        );
        languages.insert(
            "json".into(),
            LanguageEntry {
                lsp_command: None,
                lsp_args: vec![],
                formatter_command: Some("prettier".into()),
                formatter_args: vec!["--parser".into(), "json".into()],
            },
        );
        Self { languages }
    }
}

impl LanguagesConfig {
    pub fn formatter_for(&self, lang: &str) -> Option<FormatterSpec> {
        let entry = self.languages.get(lang)?;
        let cmd = entry.formatter_command.as_ref()?;
        Some(FormatterSpec::new(
            cmd.clone(),
            entry.formatter_args.clone(),
        ))
    }
}

pub(crate) fn merge_toml_tables(base: &mut toml::Table, overlay: toml::Table) {
    for (k, v) in overlay {
        match (base.get_mut(&k), v) {
            (Some(toml::Value::Table(base_tbl)), toml::Value::Table(overlay_tbl)) => {
                merge_toml_tables(base_tbl, overlay_tbl);
            }
            (_, val) => {
                base.insert(k, val);
            }
        }
    }
}

fn load_toml_table_with_imports(
    path: &Path,
    visited: &mut HashSet<PathBuf>,
) -> anyhow::Result<toml::Table> {
    let canon = vee_core::path::canonicalize_path(path);
    if !visited.insert(canon) {
        tracing::warn!(
            target: "vee_editor::config",
            path = %path.display(),
            "detected cyclic config import; skipping"
        );
        return Ok(toml::Table::new());
    }

    let raw = std::fs::read_to_string(path)?;
    let mut own: toml::Table = toml::from_str(&raw)?;
    let mut merged = toml::Table::new();

    if let Some(toml::Value::Array(items)) = own.remove("imports") {
        let base_dir = path.parent().unwrap_or_else(|| Path::new("."));
        for item in items {
            let Some(rel) = item.as_str() else {
                tracing::warn!(
                    target: "vee_editor::config",
                    path = %path.display(),
                    "ignoring non-string entry in config imports array"
                );
                continue;
            };
            let expanded = expand_tilde(Path::new(rel));
            let target = if expanded.is_absolute() {
                expanded
            } else {
                base_dir.join(expanded)
            };
            if target.is_dir() {
                let mut entries: Vec<PathBuf> = std::fs::read_dir(&target)?
                    .filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| {
                        p.is_file() && p.extension().and_then(|s| s.to_str()) == Some("toml")
                    })
                    .collect();
                entries.sort();
                for entry in entries {
                    let child = load_toml_table_with_imports(&entry, visited)?;
                    merge_toml_tables(&mut merged, child);
                }
            } else {
                let child = load_toml_table_with_imports(&target, visited)?;
                merge_toml_tables(&mut merged, child);
            }
        }
    }

    merge_toml_tables(&mut merged, own);
    Ok(merged)
}

fn config_dir_from(xdg_config_home: Option<&OsStr>, home: Option<&OsStr>) -> Option<PathBuf> {
    if let Some(xdg) = xdg_config_home
        && !xdg.is_empty()
    {
        return Some(PathBuf::from(xdg).join("vee"));
    }
    home.map(PathBuf::from).map(|h| h.join(".config/vee"))
}

pub fn config_dir() -> Option<PathBuf> {
    if let Some(xdg) = vee_core::path::env_path("XDG_CONFIG_HOME") {
        return Some(vee_core::path::join_path(xdg, "vee"));
    }
    #[cfg(windows)]
    if let Some(appdata) = vee_core::path::env_path("APPDATA") {
        return Some(vee_core::path::join_path(appdata, "vee"));
    }
    config_dir_from(None, home_dir().as_deref().map(Path::as_os_str))
        .map(vee_core::path::normalize_path)
}

pub fn state_dir() -> Option<PathBuf> {
    if let Some(xdg) = vee_core::path::env_path("XDG_STATE_HOME") {
        return Some(vee_core::path::join_path(xdg, "vee"));
    }
    #[cfg(windows)]
    if let Some(local) = vee_core::path::env_path("LOCALAPPDATA") {
        return Some(vee_core::path::join_path(local, "vee/state"));
    }
    home_dir().map(|h| vee_core::path::join_path(h, ".local/state/vee"))
}

pub fn data_dir() -> Option<PathBuf> {
    vee_core::vee_data_dir()
}

pub fn themes_dir() -> Option<PathBuf> {
    config_dir().map(|d| d.join("themes"))
}

pub fn load_theme(name: &str) -> Theme {
    let dir = themes_dir();
    Theme::load(name, dir.as_deref()).unwrap_or_else(|err| {
        tracing::warn!(
            target: "vee_editor::config",
            theme = %name,
            error = %err,
            "failed to load theme; falling back to built-in 'gruvbox'"
        );
        Theme::gruvbox()
    })
}

pub fn try_load_config_from_dir(dir: &Path) -> anyhow::Result<(EditorConfig, LanguagesConfig)> {
    let config_path = dir.join("config.toml");
    let editor_cfg = if config_path.exists() {
        EditorConfig::from_file(&config_path)?
    } else {
        EditorConfig::default()
    };

    let mut langs = LanguagesConfig::default();
    let langs_path = dir.join("languages.toml");
    if langs_path.exists() {
        let s = std::fs::read_to_string(&langs_path)?;
        let user_langs: LanguagesConfig = toml::from_str(&s)?;
        for (k, v) in user_langs.languages {
            langs.languages.insert(k, v);
        }
    }
    Ok((editor_cfg, langs))
}

pub fn try_load_config() -> anyhow::Result<(EditorConfig, LanguagesConfig)> {
    let Some(dir) = config_dir() else {
        return Ok((EditorConfig::default(), LanguagesConfig::default()));
    };
    try_load_config_from_dir(&dir)
}

pub fn load_config() -> (EditorConfig, LanguagesConfig) {
    try_load_config().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lsp_config_resolves_from_bin_dirs_and_explicit_paths() {
        let dir = tempfile::tempdir().unwrap();
        let fake_bin = dir.path().join("rust-analyzer");
        std::fs::write(&fake_bin, "#!/bin/sh\n").unwrap();

        let toml_str = format!(
            r#"
[lsp]
bin_dirs = ['{}']

[lsp.servers.python]
command = "/opt/custom/bin/pyright-langserver"
args = ["--stdio"]

[lsp.servers.bash]
command = "bash-language-server"
enabled = false
"#,
            dir.path().display()
        );

        let cfg = EditorConfig::from_toml_str(&toml_str).unwrap();
        let langs = LanguagesConfig::default();

        // Default server (rust) is preserved and resolved from bin_dirs (Mason piggyback)
        let rust = cfg.lsp.resolve_server("rust", &langs).unwrap();
        assert_eq!(rust.command, fake_bin);
        assert_eq!(rust.display_name, "rust-analyzer");

        // User-provided explicit path is honored directly
        let py = cfg.lsp.resolve_server("python", &langs).unwrap();
        assert_eq!(
            py.command,
            PathBuf::from("/opt/custom/bin/pyright-langserver")
        );
        assert_eq!(py.display_name, "pyright-langserver");
        assert_eq!(py.args, vec!["--stdio"]);

        // Disabled server returns None
        assert!(cfg.lsp.resolve_server("bash", &langs).is_none());

        // Unconfigured binary not in bin_dirs falls back to bare command for PATH
        let go = cfg.lsp.resolve_server("go", &langs).unwrap();
        assert_eq!(go.command, PathBuf::from("gopls"));
        assert_eq!(go.display_name, "gopls");
    }

    fn assert_all_keymaps_valid(table: &toml::Table, leader: char, context: &str) {
        for (k, v) in table {
            crate::config::keymap::parse_key_sequence(k, leader)
                .unwrap_or_else(|e| panic!("invalid key sequence '{k}' in {context}: {e}"));
            match v {
                toml::Value::Table(sub)
                    if crate::config::keymap::KeyAction::from_toml_value(v).is_err() =>
                {
                    assert_all_keymaps_valid(sub, leader, &format!("{context}.{k}"));
                }
                other => {
                    crate::config::keymap::KeyAction::from_toml_value(other).unwrap_or_else(|e| {
                        panic!("invalid keymap action for '{k}' in {context}: {e}")
                    });
                }
            }
        }
    }

    #[test]
    fn runtime_config_toml_parses_cleanly() {
        let defaults_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../defaults");
        let path = defaults_root.join("config.toml");
        let cfg = EditorConfig::from_file(&path).expect("defaults/config.toml must parse");
        let defaults = EditorConfig::default();

        // Drop-in defaults: no machine-specific or Neovim/Mason paths configured
        assert!(cfg.lsp.enabled);
        assert!(cfg.lsp.bin_dirs.is_empty());
        assert!(cfg.format.enabled);
        assert!(cfg.format.on_save);
        assert!(cfg.format.bin_dirs.is_empty());
        assert!(cfg.treesitter.ensure_installed.is_empty());
        assert!(cfg.treesitter.parser_dirs.is_empty());
        assert!(cfg.treesitter.query_dirs.is_empty());
        assert!(cfg.spell.enabled);
        assert!(cfg.spell.auto_install_starter_pack);
        assert!(cfg.spell.ensure_installed.is_empty());
        assert!(cfg.spell.dict_dir.is_none());
        assert!(cfg.spell.dict_dirs.is_empty());
        assert!(cfg.undodir.is_none());
        assert!(cfg.grapple.save_path.is_none());
        assert!(cfg.log.file.is_none());

        // Core defaults stay actualized with EditorConfig::default()
        assert_eq!(cfg.theme, defaults.theme);
        assert_eq!(cfg.relative_line_numbers, defaults.relative_line_numbers);
        assert_eq!(cfg.linked_line_numbers, defaults.linked_line_numbers);
        assert_eq!(
            cfg.linked_relative_line_numbers,
            defaults.linked_relative_line_numbers
        );
        assert_eq!(
            cfg.cmdline_completion_delay_ms,
            defaults.cmdline_completion_delay_ms
        );
        assert_eq!(cfg.auto_save, defaults.auto_save);
        assert_eq!(cfg.log, defaults.log);
        assert_eq!(cfg.cmp, defaults.cmp);
        assert_eq!(cfg.autopairs, defaults.autopairs);
        assert_eq!(cfg.autotag, defaults.autotag);
        assert_eq!(cfg.indent, defaults.indent);
        assert!(cfg.surround.char_aliases().contains_key(&'j'));

        // All built-in default LSP servers and formatters are represented in bundled defaults
        for lang in LspConfig::default_servers().keys() {
            assert!(
                cfg.lsp.servers.contains_key(lang),
                "defaults/config/lsp.toml missing default server for '{lang}'"
            );
        }
        for lang in FormatConfig::default_formatters().keys() {
            assert!(
                cfg.format.formatters.contains_key(lang),
                "defaults/config/format.toml missing default formatter for '{lang}'"
            );
        }

        // Every keybinding entry in defaults/config/keymaps.toml parses cleanly
        assert!(cfg.keys.normal.contains_key("H"));
        for (mode_name, tbl) in cfg.keys.all_sections() {
            assert_all_keymaps_valid(tbl, cfg.leader, mode_name);
        }

        // Ensure no personal/machine-specific references remain anywhere in defaults/
        let forbidden = [
            "~/.configs",
            "/home/",
            "nvim/mason",
            "nvim-data",
            "site/parser",
            "lazy/nvim-treesitter",
            "inferred from",
            "restack",
        ];
        let mut toml_files = vec![path];
        for entry in std::fs::read_dir(defaults_root.join("config")).unwrap() {
            let p = entry.unwrap().path();
            if p.extension().and_then(|s| s.to_str()) == Some("toml") {
                toml_files.push(p);
            }
        }
        for file in toml_files {
            let content = std::fs::read_to_string(&file).unwrap();
            let lower = content.to_ascii_lowercase();
            for pat in forbidden {
                assert!(
                    !lower.contains(pat),
                    "{} should not contain personal/machine-specific reference '{pat}'",
                    file.display()
                );
            }
        }
    }

    #[test]
    fn default_configs_have_no_hardcoded_neovim_paths() {
        let cfg = EditorConfig::default();
        assert!(cfg.lsp.bin_dirs.is_empty());
        assert!(cfg.format.bin_dirs.is_empty());
        assert!(cfg.treesitter.ensure_installed.is_empty());
        assert!(cfg.treesitter.parser_dirs.is_empty());
        assert!(cfg.treesitter.query_dirs.is_empty());
    }

    #[test]
    fn workspace_sources_have_no_hardcoded_user_or_neovim_paths() {
        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let forbidden = [
            concat!("/home/", "david"),
            concat!("users\\", "david"),
            concat!(".configs/", "configs/nvim"),
            concat!(".local/share/", "nvim/site/parser"),
            concat!(".local/share/", "nvim/mason"),
            concat!("nvim-data/", "mason"),
        ];
        let mut stack = vec![
            repo_root.join("src"),
            repo_root.join("crates"),
            repo_root.join("defaults"),
            repo_root.join("scripts"),
            repo_root.join("tests"),
        ];
        let mut files = vec![repo_root.join("build.rs")];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    if path.file_name().and_then(|n| n.to_str()) == Some("target") {
                        continue;
                    }
                    stack.push(path);
                } else if matches!(
                    path.extension().and_then(|e| e.to_str()),
                    Some("rs" | "toml" | "sh")
                ) {
                    files.push(path);
                }
            }
        }
        for file in files {
            let content = std::fs::read_to_string(&file).unwrap();
            let lower = content.to_ascii_lowercase();
            for pat in forbidden {
                assert!(
                    !lower.contains(pat),
                    "{} should not contain hardcoded user/Neovim path '{pat}'",
                    file.display()
                );
            }
        }
    }

    #[test]
    fn treesitter_and_spell_parse_ensure_installed_only() {
        let parsed: EditorConfig = toml::from_str(
            r#"
[treesitter]
ensure_installed = ["rust", "lua"]

[spell]
ensure_installed = ["rust", "python"]
"#,
        )
        .unwrap();
        assert_eq!(parsed.treesitter.ensure_installed, vec!["rust", "lua"]);
        assert_eq!(parsed.spell.ensure_installed, vec!["rust", "python"]);

        let legacy: EditorConfig = toml::from_str(
            r#"
[treesitter]
languages = ["zig"]

[spell]
languages = ["golang"]
"#,
        )
        .unwrap();
        assert!(legacy.treesitter.ensure_installed.is_empty());
        assert!(legacy.spell.ensure_installed.is_empty());
    }

    #[test]
    fn treesitter_config_missing_languages_respects_parser_dirs() {
        let dir = tempfile::tempdir().unwrap();
        let ext = vee_syntax::parser_lib_extension();
        std::fs::write(dir.path().join(format!("__vee_ts_present.{ext}")), b"").unwrap();

        let ts = TreeSitterConfig {
            ensure_installed: vec![
                "__vee_ts_present".into(),
                "__vee_ts_missing_a".into(),
                "__vee_ts_missing_b".into(),
                "__vee_ts_missing_a".into(),
            ],
            parser_dirs: vec![dir.path().to_path_buf()],
            ..TreeSitterConfig::default()
        };
        assert_eq!(
            ts.missing_languages(),
            vec![
                "__vee_ts_missing_a".to_string(),
                "__vee_ts_missing_b".to_string()
            ]
        );
    }

    #[test]
    fn spell_config_missing_dictionaries_combines_starter_pack_and_configured_languages() {
        let dir = tempfile::tempdir().unwrap();
        let rust_dir = dir.path().join("rust");
        std::fs::create_dir_all(&rust_dir).unwrap();
        std::fs::write(rust_dir.join("rust.txt"), "println\n").unwrap();

        let en_dir = dir.path().join("dict-en_us");
        std::fs::create_dir_all(&en_dir).unwrap();
        std::fs::write(en_dir.join("en.txt"), "hello\n").unwrap();

        // Both starter pack and configured dictionaries are checked, deduplicated, and already-installed ones skipped.
        let mut spell = SpellConfig {
            enabled: true,
            auto_install_starter_pack: true,
            dict_dir: Some(dir.path().to_path_buf()),
            ensure_installed: vec!["en_US".into(), "rust".into(), "golang".into(), "zig".into()],
            ..SpellConfig::default()
        };
        assert_eq!(
            spell.missing_dictionaries_to_install(),
            vec![
                "software-terms".to_string(),
                "companies".to_string(),
                "filetypes".to_string(),
                "golang".to_string(),
                "zig".to_string(),
            ]
        );

        // `auto_install_starter_pack = false` still installs missing configured `ensure_installed`.
        spell.auto_install_starter_pack = false;
        assert_eq!(
            spell.missing_dictionaries_to_install(),
            vec!["golang".to_string(), "zig".to_string()]
        );

        // `resolved_lsp_server` never passes `--language` allowlist flags.
        let resolved = spell
            .resolved_lsp_server(PathBuf::from("/usr/bin/vee"))
            .expect("spell LSP should resolve when at least one dictionary exists");
        assert!(!resolved.args.contains(&"--language".to_string()));

        // `enabled = false` disables all auto-installation.
        spell.enabled = false;
        assert!(spell.missing_dictionaries_to_install().is_empty());
    }

    #[test]
    fn config_dir_respects_xdg_config_home() {
        assert_eq!(
            config_dir_from(Some(OsStr::new("/tmp/xdg")), Some(OsStr::new("/home/u"))),
            Some(PathBuf::from("/tmp/xdg/vee"))
        );
        assert_eq!(
            config_dir_from(Some(OsStr::new("")), Some(OsStr::new("/home/u"))),
            Some(PathBuf::from("/home/u/.config/vee"))
        );
        assert_eq!(
            config_dir_from(None, Some(OsStr::new("/home/u"))),
            Some(PathBuf::from("/home/u/.config/vee"))
        );
        assert_eq!(config_dir_from(None, None), None);
    }

    #[test]
    fn from_file_merges_imports_directories_and_breaks_cycles() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("conf.d");
        std::fs::create_dir_all(&sub).unwrap();

        std::fs::write(
            sub.join("01-lsp.toml"),
            r#"
[lsp]
enabled = true

[lsp.servers.rust]
command = "rust-analyzer"

[keys.normal]
H = "goto_first_nonwhitespace"
"#,
        )
        .unwrap();

        std::fs::write(
            sub.join("02-extra.toml"),
            r#"
imports = ["../config.toml"]

[lsp.servers.lua]
command = "lua-language-server"

[keys.normal]
L = "goto_line_end"
"#,
        )
        .unwrap();

        std::fs::write(
            dir.path().join("config.toml"),
            r#"
imports = ["conf.d"]
theme = "default"

[editor]
tab_size = 2

[keys.normal]
H = "no_op"
"#,
        )
        .unwrap();

        let cfg = EditorConfig::from_dir(dir.path()).unwrap();
        assert_eq!(cfg.theme, "default");
        assert_eq!(cfg.tab_size, 2);
        assert!(cfg.lsp.servers.contains_key("rust"));
        assert!(cfg.lsp.servers.contains_key("lua"));
        // Deep-merged [keys.normal]: L from 02-extra.toml preserved, H overridden by config.toml
        assert!(cfg.keys.normal.contains_key("L"));
        assert_eq!(
            cfg.keys.normal.get("H").and_then(|v| v.as_str()),
            Some("no_op")
        );
    }

    #[test]
    fn format_config_resolves_from_bin_dirs_explicit_paths_and_on_save_overrides() {
        let dir = tempfile::tempdir().unwrap();
        let fake_stylua = dir.path().join("stylua");
        std::fs::write(&fake_stylua, "#!/bin/sh\n").unwrap();

        let toml_str = format!(
            r#"
[format]
on_save = true
timeout_ms = 3000
lsp_fallback = true
bin_dirs = ['{}']

[format.formatters.python]
command = "/opt/custom/bin/ruff"
args = ["format", "--stdin-filename", "{{path}}", "-"]
timeout_ms = 8000

[format.formatters.bash]
command = "shfmt"
enabled = false

[format.formatters.rust]
command = "rustfmt"
on_save = false
"#,
            dir.path().display()
        );

        let cfg = EditorConfig::from_toml_str(&toml_str).unwrap();
        let langs = LanguagesConfig::default();

        // Default formatter (lua -> stylua) resolved from bin_dirs (Mason piggyback)
        let lua = cfg.format.resolve_formatter("lua", &langs).unwrap();
        assert_eq!(lua.command, fake_stylua);
        assert_eq!(lua.display_name, "stylua");
        assert_eq!(lua.timeout_ms, 3000);
        assert!(cfg.format.should_format_on_save("lua"));

        // Explicit custom path + custom timeout
        let py = cfg.format.resolve_formatter("python", &langs).unwrap();
        assert_eq!(py.command, PathBuf::from("/opt/custom/bin/ruff"));
        assert_eq!(py.timeout_ms, 8000);
        assert!(cfg.format.should_format_on_save("python"));

        // Disabled formatter returns None and skips format_on_save
        assert!(cfg.format.resolve_formatter("bash", &langs).is_none());
        assert!(!cfg.format.should_format_on_save("bash"));

        // Per-language on_save = false disables save formatting while keeping manual :Format working
        assert!(cfg.format.resolve_formatter("rust", &langs).is_some());
        assert!(!cfg.format.should_format_on_save("rust"));
    }

    #[test]
    fn expand_tilde_handles_forward_and_backslash_separators() {
        let Some(home) = home_dir() else {
            return;
        };
        assert_eq!(expand_tilde(Path::new("~")), home);
        assert_eq!(expand_tilde(Path::new("~/sub/file")), home.join("sub/file"));
        assert_eq!(
            expand_tilde(Path::new("~\\sub\\file")),
            home.join("sub\\file")
        );
    }

    #[test]
    fn lsp_config_resolves_multiple_concurrent_servers_per_language_and_wildcards() {
        let toml_src = r#"
[lsp]
enabled = true

[[lsp.servers.html]]
command = "vscode-html-language-server"
args = ["--stdio"]

[[lsp.servers.html]]
command = "emmet-language-server"
args = ["--stdio"]

[lsp.servers.cspell]
command = "cspell-lsp"
args = ["--stdio"]
filetypes = ["*"]

[lsp.servers.tailwind]
command = "tailwindcss-language-server"
args = ["--stdio"]
filetypes = ["html", "tsx"]

[lsp.servers.go]
command = "gopls"
enabled = false
"#;
        let cfg = EditorConfig::from_toml_str(toml_src).unwrap();
        let langs = LanguagesConfig::default();

        // html gets BOTH array servers + named tailwind + wildcard cspell
        let html_servers = cfg.lsp.resolve_servers("html", &langs);
        let html_names: Vec<&str> = html_servers
            .iter()
            .map(|s| s.display_name.as_str())
            .collect();
        assert_eq!(
            html_names,
            vec![
                "vscode-html-language-server",
                "emmet-language-server",
                "cspell-lsp",
                "tailwindcss-language-server",
            ]
        );

        // rust gets built-in default rust-analyzer + wildcard cspell
        let rust_servers = cfg.lsp.resolve_servers("rust", &langs);
        let rust_names: Vec<&str> = rust_servers
            .iter()
            .map(|s| s.display_name.as_str())
            .collect();
        assert_eq!(rust_names, vec!["rust-analyzer", "cspell-lsp"]);

        // go disabled explicitly -> does NOT fall back to default gopls, still gets wildcard cspell
        let go_servers = cfg.lsp.resolve_servers("go", &langs);
        let go_names: Vec<&str> = go_servers.iter().map(|s| s.display_name.as_str()).collect();
        assert_eq!(go_names, vec!["cspell-lsp"]);

        // Buffer with no detected filetype still gets wildcard servers
        let plain_servers = cfg.lsp.resolve_servers_for_buffer(None, &langs);
        assert_eq!(plain_servers.len(), 1);
        assert_eq!(plain_servers[0].id, "cspell");
    }

    #[test]
    fn lsp_config_custom_display_name_preserves_server_id() {
        let toml_src = r#"
[lsp.servers.rust]
command = "rust-analyzer"
display_name = "  ra  "

[lsp.servers.lua]
command = "lua-language-server"
display_name = "   "

[[lsp.servers.html]]
command = "vscode-html-language-server"
args = ["--stdio"]
display_name = "html-ls"

[[lsp.servers.html]]
command = "emmet-language-server"
args = ["--stdio"]
display_name = "emmet"

[lsp.servers.cspell]
command = "cspell-lsp"
args = ["--stdio"]
filetypes = ["*"]
display_name = "spell"
"#;
        let cfg = EditorConfig::from_toml_str(toml_src).unwrap();
        let langs = LanguagesConfig::default();

        // Single server: trimmed custom display_name, id stays binary basename
        let rust = cfg.lsp.resolve_server("rust", &langs).unwrap();
        assert_eq!(rust.display_name, "ra");
        assert_eq!(rust.id, "rust-analyzer");

        // Blank/whitespace display_name falls back to binary basename
        let lua = cfg.lsp.resolve_server("lua", &langs).unwrap();
        assert_eq!(lua.display_name, "lua-language-server");
        assert_eq!(lua.id, "lua-language-server");

        // Multi-server array + named wildcard server
        let html_servers = cfg.lsp.resolve_servers("html", &langs);
        let pairs: Vec<(&str, &str)> = html_servers
            .iter()
            .map(|s| (s.id.as_str(), s.display_name.as_str()))
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("vscode-html-language-server", "html-ls"),
                ("emmet-language-server", "emmet"),
                ("cspell", "spell"),
            ]
        );
    }

    #[cfg(windows)]
    #[test]
    fn resolve_binary_finds_windows_extensions_in_bin_dirs() {
        let dir = tempfile::tempdir().unwrap();
        let fake_exe = dir.path().join("my-lsp.exe");
        let fake_cmd = dir.path().join("my-fmt.cmd");
        std::fs::write(&fake_exe, b"").unwrap();
        std::fs::write(&fake_cmd, b"").unwrap();

        let lsp = LspConfig {
            bin_dirs: vec![dir.path().to_path_buf()],
            ..LspConfig::default()
        };
        assert_eq!(lsp.resolve_binary("my-lsp"), fake_exe);
        assert_eq!(lsp.resolve_binary("my-fmt"), fake_cmd);
    }

    #[cfg(windows)]
    #[test]
    fn resolve_binary_prefers_windows_extensions_over_extensionless_shim() {
        let dir = tempfile::tempdir().unwrap();
        let posix_shim = dir.path().join("prettier");
        let win_shim = dir.path().join("prettier.cmd");
        std::fs::write(&posix_shim, b"#!/bin/sh\n").unwrap();
        std::fs::write(&win_shim, b"@echo off\r\n").unwrap();

        let fmt = FormatConfig {
            bin_dirs: vec![dir.path().to_path_buf()],
            ..FormatConfig::default()
        };
        assert_eq!(fmt.resolve_binary("prettier"), win_shim);
    }

    #[cfg(windows)]
    #[test]
    fn resolve_binary_handles_forward_slash_bin_dirs_on_windows() {
        let dir = tempfile::tempdir().unwrap();
        let fake_cmd = dir.path().join("stylua.cmd");
        std::fs::write(&fake_cmd, b"@echo off\r\n").unwrap();

        let fwd_dir = PathBuf::from(dir.path().to_string_lossy().replace('\\', "/"));
        let fmt = FormatConfig {
            bin_dirs: vec![fwd_dir],
            ..FormatConfig::default()
        };
        let resolved = fmt.resolve_binary("stylua");
        assert_eq!(resolved, fake_cmd);
        assert!(
            !resolved.to_string_lossy().contains('\\'),
            "expected normalized forward-slash internal path, got {}",
            resolved.display()
        );
        assert!(
            !vee_core::path::to_os_path_string(&resolved).contains('/'),
            "expected native Windows separators at OS output boundary, got {}",
            vee_core::path::to_os_path_string(&resolved)
        );
    }

    #[test]
    fn expand_path_vars_expands_env_vars_and_preserves_unknown() {
        let (var_name, expected_val) = if let Ok(v) = std::env::var("LOCALAPPDATA") {
            ("LOCALAPPDATA", v)
        } else if let Ok(v) = std::env::var("HOME") {
            ("HOME", v)
        } else {
            return;
        };

        let win_style = format!("%{var_name}%/tools/lsp/bin");
        let posix_style = format!("${var_name}/tools/lsp/bin");
        let braced_style = format!("${{{var_name}}}/tools/lsp/bin");
        let expected = PathBuf::from(&expected_val)
            .join("tools")
            .join("lsp")
            .join("bin");

        assert_eq!(expand_path_vars(Path::new(&win_style)), expected);
        assert_eq!(expand_path_vars(Path::new(&posix_style)), expected);
        assert_eq!(expand_path_vars(Path::new(&braced_style)), expected);

        // Case-insensitive `%var%` lookup (Windows env var semantics)
        let lower_win_style = format!("%{}%/tools/lsp/bin", var_name.to_ascii_lowercase());
        assert_eq!(expand_path_vars(Path::new(&lower_win_style)), expected);

        // Unknown env vars are preserved verbatim
        let unknown = expand_path_vars(Path::new("%VEE_NONEXISTENT_ENV_VAR_XYZ%/bin"));
        assert!(
            unknown
                .to_string_lossy()
                .contains("%VEE_NONEXISTENT_ENV_VAR_XYZ%")
        );
    }

    #[test]
    fn expand_path_vars_expands_tilde_from_env_var_value() {
        let Some(home) = home_dir() else {
            return;
        };
        let var = "VEE_TEST_TILDE_ENV_VAR_7419";
        unsafe {
            std::env::set_var(var, "~/sub");
        }
        let expanded = expand_path_vars(Path::new(&format!("${var}/file.txt")));
        unsafe {
            std::env::remove_var(var);
        }
        assert_eq!(expanded, home.join("sub").join("file.txt"));
    }

    #[test]
    fn log_config_parses_warning_and_falls_back_on_invalid() {
        let cfg = EditorConfig::from_toml_str(
            r#"
[log]
level = "WARNING"
"#,
        )
        .unwrap();
        assert_eq!(cfg.log.parse_level(), (vee_core::LogLevel::Warn, true));

        let invalid = EditorConfig::from_toml_str(
            r#"
[log]
level = "super-verbose"
"#,
        )
        .unwrap();
        assert_eq!(invalid.log.parse_level(), (vee_core::LogLevel::Info, false));

        // File-loaded config parses cleanly with level = WARNING
        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("config.toml");
        std::fs::write(&cfg_path, "[log]\nlevel = \"WARNING\"\n").unwrap();
        let file_cfg = EditorConfig::from_file(&cfg_path).expect("config file must parse");
        assert_eq!(file_cfg.log.parse_level(), (vee_core::LogLevel::Warn, true));
    }

    #[test]
    fn spell_config_root_marker_gating_and_always_enabled_filetypes() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("src").join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        let rs_file = nested.join("main.rs");
        let md_file = nested.join("README.md");
        std::fs::write(&rs_file, "fn main() {}\n").unwrap();
        std::fs::write(&md_file, "# Hello\n").unwrap();

        // Default (`require_root_markers = false`) attaches to any file.
        let mut spell = SpellConfig::default();
        assert!(!spell.require_root_markers);
        assert!(spell.should_attach_to_buffer(&rs_file, Some("rust"), dir.path()));

        // With `require_root_markers = true` and no marker present, rust does not attach,
        // but `always_enabled_filetypes` (markdown) still attaches.
        spell.require_root_markers = true;
        spell.always_enabled_filetypes = vec!["markdown".to_string()];
        assert!(!spell.should_attach_to_buffer(&rs_file, Some("rust"), dir.path()));
        assert!(spell.should_attach_to_buffer(&md_file, Some("markdown"), dir.path()));

        // Adding a `.cspell.yaml` root marker in an ancestor enables attachment for rust too.
        std::fs::write(dir.path().join(".cspell.yaml"), "version: \"0.2\"\n").unwrap();
        assert!(spell.should_attach_to_buffer(&rs_file, Some("rust"), dir.path()));

        // Also check nested `.config/cspell.yml` and `package.json` with/without `"cspell"`.
        std::fs::remove_file(dir.path().join(".cspell.yaml")).unwrap();
        std::fs::write(
            dir.path().join("package.json"),
            r#"{ "name": "plain-pkg" }"#,
        )
        .unwrap();
        assert!(
            !spell.should_attach_to_buffer(&rs_file, Some("rust"), dir.path()),
            "plain package.json without 'cspell' key must not act as a cspell root marker"
        );
        std::fs::write(
            dir.path().join("package.json"),
            r#"{ "name": "with-cspell", "cspell": { "words": ["vee"] } }"#,
        )
        .unwrap();
        assert!(spell.should_attach_to_buffer(&rs_file, Some("rust"), dir.path()));
        std::fs::remove_file(dir.path().join("package.json")).unwrap();

        std::fs::create_dir_all(dir.path().join(".config")).unwrap();
        std::fs::write(dir.path().join(".config/cspell.yml"), "words: []\n").unwrap();
        assert!(spell.should_attach_to_buffer(&rs_file, Some("rust"), dir.path()));

        // Master `enabled = false` always disables attachment.
        spell.enabled = false;
        assert!(!spell.should_attach_to_buffer(&rs_file, Some("rust"), dir.path()));
        assert!(!spell.should_attach_to_buffer(&md_file, Some("markdown"), dir.path()));
    }

    #[test]
    fn virtual_text_config_parses_bool_and_table_forms() {
        let off = EditorConfig::from_toml_str(
            r#"
[editor]
virtual_text = false
"#,
        )
        .unwrap();
        assert!(!off.virtual_text.enabled);

        let table = EditorConfig::from_toml_str(
            r#"
[editor.virtual_text]
current_line = true
prefix = "●"
spacing = 4
severity = "warning"
source = "if_many"
"#,
        )
        .unwrap();
        let opts = table.virtual_text.to_options();
        assert!(opts.enabled);
        assert!(opts.current_line);
        assert_eq!(opts.prefix, "●");
        assert_eq!(opts.spacing, 4);
        assert_eq!(opts.min_severity, Some(DiagnosticSeverity::Warning));
        assert_eq!(opts.source, VirtualTextSource::IfMany);

        let top_level = EditorConfig::from_toml_str(
            r#"
[virtual_text]
current_line = true
source = true
"#,
        )
        .unwrap();
        assert!(top_level.virtual_text.current_line);
        assert_eq!(
            top_level.virtual_text.to_options().source,
            VirtualTextSource::Always
        );
    }
}
