use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use vee_format::FormatterSpec;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct EditorConfig {
    pub show_line_numbers: bool,
    pub relative_line_numbers: bool,
    pub show_signcolumn: bool,
    pub tab_size: usize,
    pub leader: char,
    pub format_on_save: bool,
    pub enable_lsp: bool,
}

impl Default for EditorConfig {
    fn default() -> Self {
        Self {
            show_line_numbers: true,
            relative_line_numbers: true,
            show_signcolumn: true,
            tab_size: 4,
            leader: ' ',
            format_on_save: false,
            enable_lsp: true,
        }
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

pub fn load_config() -> (EditorConfig, LanguagesConfig) {
    let Some(dir) = config_dir() else {
        return (EditorConfig::default(), LanguagesConfig::default());
    };
    let editor_cfg = std::fs::read_to_string(dir.join("config.toml"))
        .ok()
        .and_then(|s| toml::from_str(&s).ok())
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
