use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use vee_format::FormatterSpec;
use vee_ui::{BorderStyle, FinderLayout, PreviewPosition, PromptPosition, Theme};

use crate::keymap::KeysConfig;

/// Configurable layout & appearance for the floating Finder popup (`[finder]` in `config.toml`).
/// Defaults replicate `~/.configs/configs/nvim` (`fff.lua` + `telescope.lua`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FinderConfig {
    pub width: f32,
    pub height: f32,
    pub prompt: String,
    pub prompt_position: String,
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
            prompt_position: "bottom".to_string(),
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
            prompt_position: PromptPosition::parse(&self.prompt_position),
            preview_position: PreviewPosition::parse(&self.preview_position),
            preview_size: self.preview_size,
            flex_size: self.flex_size,
            border: BorderStyle::parse(&self.border),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct EditorOverrides {
    show_line_numbers: Option<bool>,
    relative_line_numbers: Option<bool>,
    show_signcolumn: Option<bool>,
    scrolloff: Option<usize>,
    tab_size: Option<usize>,
    leader: Option<char>,
    format_on_save: Option<bool>,
    enable_lsp: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct EditorConfig {
    pub theme: String,
    pub show_line_numbers: bool,
    pub relative_line_numbers: bool,
    pub show_signcolumn: bool,
    pub scrolloff: usize,
    pub tab_size: usize,
    pub leader: char,
    pub format_on_save: bool,
    pub enable_lsp: bool,
    /// Optional Helix-style `[editor]` table (overrides top-level fields if present).
    #[serde(default, skip_serializing)]
    editor: Option<EditorOverrides>,
    /// User keybindings under `[keys.normal]`, `[keys.insert]`, `[keys.visual]`, `[keys.oil]`.
    #[serde(default)]
    pub keys: KeysConfig,
    /// Finder popup size, layout, and border settings (`[finder]`).
    #[serde(default)]
    pub finder: FinderConfig,
}

impl Default for EditorConfig {
    fn default() -> Self {
        Self {
            theme: "gruvbox".to_string(),
            show_line_numbers: true,
            relative_line_numbers: true,
            show_signcolumn: true,
            scrolloff: 8,
            tab_size: 4,
            leader: ' ',
            format_on_save: false,
            enable_lsp: true,
            editor: None,
            keys: KeysConfig::default(),
            finder: FinderConfig::default(),
        }
    }
}

impl EditorConfig {
    /// Parses `config.toml` supporting both flat fields and Helix-style `[editor]` + `[keys.*]`.
    pub fn from_toml_str(s: &str) -> anyhow::Result<Self> {
        let mut cfg: Self = toml::from_str(s)?;
        if let Some(ov) = cfg.editor.take() {
            if let Some(v) = ov.show_line_numbers {
                cfg.show_line_numbers = v;
            }
            if let Some(v) = ov.relative_line_numbers {
                cfg.relative_line_numbers = v;
            }
            if let Some(v) = ov.show_signcolumn {
                cfg.show_signcolumn = v;
            }
            if let Some(v) = ov.scrolloff {
                cfg.scrolloff = v;
            }
            if let Some(v) = ov.tab_size {
                cfg.tab_size = v;
            }
            if let Some(v) = ov.leader {
                cfg.leader = v;
            }
            if let Some(v) = ov.format_on_save {
                cfg.format_on_save = v;
            }
            if let Some(v) = ov.enable_lsp {
                cfg.enable_lsp = v;
            }
        }
        Ok(cfg)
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
        Some(FormatterSpec {
            command: cmd.clone(),
            args: entry.formatter_args.clone(),
        })
    }
}

pub fn config_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .map(|h| h.join(".config/vee"))
}

pub fn themes_dir() -> Option<PathBuf> {
    config_dir().map(|d| d.join("themes"))
}

pub fn load_theme(name: &str) -> Theme {
    let dir = themes_dir();
    Theme::load(name, dir.as_deref()).unwrap_or_else(|_| Theme::gruvbox())
}

pub fn load_config() -> (EditorConfig, LanguagesConfig) {
    let Some(dir) = config_dir() else {
        return (EditorConfig::default(), LanguagesConfig::default());
    };
    let editor_cfg = std::fs::read_to_string(dir.join("config.toml"))
        .ok()
        .and_then(|s| EditorConfig::from_toml_str(&s).ok())
        .unwrap_or_default();

    let mut langs = LanguagesConfig::default();
    if let Ok(s) = std::fs::read_to_string(dir.join("languages.toml")) {
        if let Ok(user_langs) = toml::from_str::<LanguagesConfig>(&s) {
            for (k, v) in user_langs.languages {
                langs.languages.insert(k, v);
            }
        }
    }
    (editor_cfg, langs)
}
