use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::{Value, json};

const PROJECT_CONFIG_NAMES: &[&str] = &[
    "cspell.json",
    ".cspell.json",
    ".cSpell.json",
    "cSpell.json",
    "cspell.config.json",
];

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawCspellJson {
    #[serde(default)]
    words: Vec<String>,
    #[serde(default)]
    ignore_words: Vec<String>,
    #[serde(default)]
    flag_words: Vec<String>,
    #[serde(default)]
    dictionaries: Vec<String>,
}

/// Parsed workspace `cspell.json` configuration.
#[derive(Debug, Clone, Default)]
pub struct CspellProjectConfig {
    pub path: Option<PathBuf>,
    pub words: HashSet<String>,
    pub flag_words: HashSet<String>,
    pub dictionaries: Vec<String>,
}

impl CspellProjectConfig {
    /// Searches `root` (and parent directories up to filesystem root) for a CSpell JSON config file.
    pub fn discover(root: &Path) -> Self {
        let mut dir = Some(root);
        while let Some(d) = dir {
            for name in PROJECT_CONFIG_NAMES {
                let candidate = d.join(name);
                if candidate.is_file() {
                    match Self::load_from_file(&candidate) {
                        Ok(cfg) => return cfg,
                        Err(err) => {
                            crate::log::log_warn(format!(
                                "failed to load project cspell config {}: {err:#}",
                                candidate.display()
                            ));
                        }
                    }
                }
            }
            dir = d.parent();
        }
        Self::default()
    }

    pub fn load_from_file(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        let parsed: RawCspellJson = serde_json::from_str(&raw)
            .with_context(|| format!("failed to parse {}", path.display()))?;
        let mut words = HashSet::new();
        for w in parsed.words.into_iter().chain(parsed.ignore_words) {
            let trimmed = w.trim();
            if !trimmed.is_empty() {
                words.insert(trimmed.to_lowercase());
            }
        }
        let mut flag_words = HashSet::new();
        for w in parsed.flag_words {
            let trimmed = w.trim();
            if !trimmed.is_empty() {
                flag_words.insert(trimmed.to_lowercase());
            }
        }
        Ok(Self {
            path: Some(path.to_path_buf()),
            words,
            flag_words,
            dictionaries: parsed.dictionaries,
        })
    }
}

/// Appends `word` to the user dictionary file (one word per line, deduplicated).
pub fn add_word_to_user_dict(path: &Path, word: &str) -> Result<()> {
    let trimmed = word.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let existing = fs::read_to_string(path).unwrap_or_default();
    let mut lines: Vec<String> = existing
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect();
    if !lines.iter().any(|l| l.eq_ignore_ascii_case(trimmed)) {
        lines.push(trimmed.to_string());
        lines.sort_by_key(|a| a.to_lowercase());
        let mut out = lines.join("\n");
        out.push('\n');
        fs::write(path, out)?;
    }
    Ok(())
}

/// Adds `word` to a workspace `cspell.json` (creating `cspell.json` in `workspace_root` if none exists).
pub fn add_word_to_project_config(
    existing_path: Option<&Path>,
    workspace_root: &Path,
    word: &str,
) -> Result<PathBuf> {
    let trimmed = word.trim();
    let target = existing_path
        .map(Path::to_path_buf)
        .unwrap_or_else(|| workspace_root.join("cspell.json"));

    let mut root_val: Value = if target.is_file() {
        let raw = fs::read_to_string(&target)?;
        serde_json::from_str(&raw).unwrap_or_else(|_| json!({ "version": "0.2", "words": [] }))
    } else {
        json!({ "version": "0.2", "words": [] })
    };

    if let Some(obj) = root_val.as_object_mut() {
        let words_val = obj.entry("words").or_insert_with(|| json!([]));
        if let Some(arr) = words_val.as_array_mut()
            && !arr
                .iter()
                .any(|v| v.as_str().is_some_and(|s| s.eq_ignore_ascii_case(trimmed)))
        {
            arr.push(Value::String(trimmed.to_string()));
        }
    }

    let formatted = serde_json::to_string_pretty(&root_val)?;
    fs::write(&target, format!("{formatted}\n"))?;
    Ok(target)
}
