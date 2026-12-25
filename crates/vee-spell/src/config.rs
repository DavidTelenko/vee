use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use regex::Regex;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::manager::normalize_dict_id;

/// Official CSpell configuration search places in discovery priority order
/// (matching upstream `cspell-lib` `configLocations.ts`).
///
/// `package.json` is only treated as a CSpell config when it contains a `"cspell"` object key.
pub const CSPELL_CONFIG_SEARCH_PLACES: &[&str] = &[
    "package.json",
    // Original JSON locations
    ".cspell.json",
    "cspell.json",
    ".cSpell.json",
    "cSpell.json",
    // Original JSONC locations
    ".cspell.jsonc",
    "cspell.jsonc",
    ".cSpell.jsonc",
    "cSpell.jsonc",
    // Alternate .vscode locations
    ".vscode/cspell.json",
    ".vscode/cSpell.json",
    ".vscode/.cspell.json",
    ".vscode/cspell.jsonc",
    ".vscode/.cspell.jsonc",
    // Standard *.config.* locations (dot and non-dot)
    ".cspell.config.json",
    ".cspell.config.jsonc",
    ".cspell.config.yaml",
    ".cspell.config.yml",
    ".cspell.config.toml",
    "cspell.config.json",
    "cspell.config.jsonc",
    "cspell.config.yaml",
    "cspell.config.yml",
    "cspell.config.toml",
    // Root YAML / YML / TOML shorthand locations
    ".cspell.yaml",
    ".cspell.yml",
    "cspell.yaml",
    "cspell.yml",
    ".cSpell.yaml",
    ".cSpell.yml",
    "cSpell.yaml",
    "cSpell.yml",
    ".cspell.toml",
    "cspell.toml",
    // `.config/` directory locations
    ".config/.cspell.json",
    ".config/cspell.json",
    ".config/.cSpell.json",
    ".config/cSpell.json",
    ".config/.cspell.jsonc",
    ".config/cspell.jsonc",
    ".config/cspell.config.json",
    ".config/cspell.config.jsonc",
    ".config/cspell.config.yaml",
    ".config/cspell.config.yml",
    ".config/cspell.config.toml",
    ".config/.cspell.config.json",
    ".config/.cspell.config.jsonc",
    ".config/.cspell.config.yaml",
    ".config/.cspell.config.yml",
    ".config/.cspell.config.toml",
    ".config/cspell.yaml",
    ".config/cspell.yml",
    ".config/.cspell.yaml",
    ".config/.cspell.yml",
    ".config/cspell.toml",
    ".config/.cspell.toml",
];

/// Dedicated CSpell configuration filenames used as project root markers
/// (excludes generic `package.json`, which is checked separately for a `"cspell"` key).
pub const CSPELL_ROOT_MARKERS: &[&str] = &[
    ".cspell.json",
    "cspell.json",
    ".cSpell.json",
    "cSpell.json",
    ".cspell.jsonc",
    "cspell.jsonc",
    ".cSpell.jsonc",
    "cSpell.jsonc",
    ".vscode/cspell.json",
    ".vscode/cSpell.json",
    ".vscode/.cspell.json",
    ".vscode/cspell.jsonc",
    ".vscode/.cspell.jsonc",
    ".cspell.config.json",
    ".cspell.config.jsonc",
    ".cspell.config.yaml",
    ".cspell.config.yml",
    ".cspell.config.toml",
    ".cspell.config.js",
    ".cspell.config.cjs",
    ".cspell.config.mjs",
    ".cspell.config.ts",
    ".cspell.config.cts",
    ".cspell.config.mts",
    "cspell.config.json",
    "cspell.config.jsonc",
    "cspell.config.yaml",
    "cspell.config.yml",
    "cspell.config.toml",
    "cspell.config.js",
    "cspell.config.cjs",
    "cspell.config.mjs",
    "cspell.config.ts",
    "cspell.config.cts",
    "cspell.config.mts",
    ".cspell.yaml",
    ".cspell.yml",
    "cspell.yaml",
    "cspell.yml",
    ".cSpell.yaml",
    ".cSpell.yml",
    "cSpell.yaml",
    "cSpell.yml",
    ".cspell.toml",
    "cspell.toml",
    ".config/.cspell.json",
    ".config/cspell.json",
    ".config/.cSpell.json",
    ".config/cSpell.json",
    ".config/.cspell.jsonc",
    ".config/cspell.jsonc",
    ".config/cspell.config.json",
    ".config/cspell.config.jsonc",
    ".config/cspell.config.yaml",
    ".config/cspell.config.yml",
    ".config/cspell.config.toml",
    ".config/cspell.config.js",
    ".config/cspell.config.cjs",
    ".config/cspell.config.mjs",
    ".config/cspell.config.ts",
    ".config/cspell.config.cts",
    ".config/cspell.config.mts",
    ".config/.cspell.config.json",
    ".config/.cspell.config.jsonc",
    ".config/.cspell.config.yaml",
    ".config/.cspell.config.yml",
    ".config/.cspell.config.toml",
    ".config/.cspell.config.js",
    ".config/.cspell.config.cjs",
    ".config/.cspell.config.mjs",
    ".config/.cspell.config.ts",
    ".config/.cspell.config.cts",
    ".config/.cspell.config.mts",
    ".config/cspell.yaml",
    ".config/cspell.yml",
    ".config/.cspell.yaml",
    ".config/.cspell.yml",
    ".config/cspell.toml",
    ".config/.cspell.toml",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CspellConfigFormat {
    Json,
    Yaml,
    Toml,
    PackageJson,
}

impl CspellConfigFormat {
    fn from_path(path: &Path) -> Self {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if name == "package.json" {
            return Self::PackageJson;
        }
        match path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            "yaml" | "yml" => Self::Yaml,
            "toml" => Self::Toml,
            _ => Self::Json,
        }
    }
}

/// Returns `true` if `path` is a readable `package.json` containing a non-null `"cspell"` config object.
pub fn package_json_has_cspell_config(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let Ok(raw) = fs::read_to_string(path) else {
        return false;
    };
    if !raw.contains("\"cspell\"") {
        return false;
    }
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return false;
    };
    val.get("cspell").is_some_and(Value::is_object)
}

/// Default file patterns skipped automatically to avoid spell-checking lockfiles and minified assets.
const DEFAULT_IGNORED_FILENAMES: &[&str] = &[
    "cargo.lock",
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "bun.lock",
    "bun.lockb",
    "composer.lock",
    "poetry.lock",
    "gemfile.lock",
    "flake.lock",
    "uv.lock",
];

const DEFAULT_IGNORED_SUFFIXES: &[&str] = &[".min.js", ".min.css", ".min.mjs", ".min.cjs", ".map"];

/// Strips JSONC `//` line comments, `/* ... */` block comments, and trailing commas
/// before `}` or `]` while preserving string literals intact.
pub fn strip_jsonc_comments(input: &str) -> String {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut no_comments = String::with_capacity(len);
    let mut i = 0;
    let mut in_string = false;
    let mut escaped = false;

    while i < len {
        let b = bytes[i];
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            let ch = input[i..].chars().next().unwrap();
            no_comments.push(ch);
            i += ch.len_utf8();
            continue;
        }

        if b == b'"' {
            in_string = true;
            no_comments.push('"');
            i += 1;
            continue;
        }

        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    no_comments.push('\n');
                }
                i += 1;
            }
            if i + 1 < len {
                i += 2;
            } else {
                i = len;
            }
            continue;
        }

        let ch = input[i..].chars().next().unwrap();
        no_comments.push(ch);
        i += ch.len_utf8();
    }

    // Second pass: remove trailing commas before `}` or `]`.
    let nb = no_comments.as_bytes();
    let nlen = nb.len();
    let mut out = String::with_capacity(nlen);
    let mut j = 0;
    let mut in_str = false;
    let mut esc = false;

    while j < nlen {
        let b = nb[j];
        if in_str {
            if esc {
                esc = false;
            } else if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_str = false;
            }
            let ch = no_comments[j..].chars().next().unwrap();
            out.push(ch);
            j += ch.len_utf8();
            continue;
        }

        if b == b'"' {
            in_str = true;
            out.push('"');
            j += 1;
            continue;
        }

        if b == b',' {
            let mut k = j + 1;
            while k < nlen && nb[k].is_ascii_whitespace() {
                k += 1;
            }
            if k < nlen && matches!(nb[k], b'}' | b']') {
                j += 1;
                continue;
            }
        }

        let ch = no_comments[j..].chars().next().unwrap();
        out.push(ch);
        j += ch.len_utf8();
    }

    out
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum StringOrVec {
    One(String),
    Many(Vec<String>),
}

impl StringOrVec {
    fn into_vec(self) -> Vec<String> {
        match self {
            Self::One(s) => vec![s],
            Self::Many(v) => v,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawPatternDef {
    name: String,
    pattern: StringOrVec,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawLanguageSetting {
    #[serde(default)]
    language_id: Option<StringOrVec>,
    #[serde(default)]
    dictionaries: Vec<String>,
    #[serde(default)]
    ignore_reg_exp_list: Vec<String>,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    min_word_length: Option<usize>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawDictionaryDef {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    file: Option<String>,
    #[serde(default)]
    add_words: Option<bool>,
    #[serde(default)]
    no_suggest: Option<bool>,
    #[serde(default)]
    words: Vec<String>,
    #[serde(default)]
    flag_words: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum RawCustomDictEntry {
    Flag(bool),
    Def(RawDictionaryDef),
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawCspellConfig {
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    words: Vec<String>,
    #[serde(default)]
    ignore_words: Vec<String>,
    #[serde(default)]
    flag_words: Vec<String>,
    #[serde(default)]
    dictionaries: Vec<String>,
    #[serde(default)]
    no_suggest_dictionaries: Vec<String>,
    #[serde(default)]
    dictionary_definitions: Vec<RawDictionaryDef>,
    #[serde(default)]
    custom_dictionaries: HashMap<String, RawCustomDictEntry>,
    #[serde(default)]
    ignore_paths: Vec<String>,
    #[serde(default)]
    ignore_reg_exp_list: Vec<String>,
    #[serde(default)]
    patterns: Vec<RawPatternDef>,
    #[serde(default)]
    min_word_length: Option<usize>,
    #[serde(default)]
    ignore_random_strings: Option<bool>,
    #[serde(default)]
    min_random_length: Option<usize>,
    #[serde(default)]
    max_number_of_problems: Option<usize>,
    #[serde(default)]
    max_duplicate_problems: Option<usize>,
    #[serde(default)]
    language_settings: Vec<RawLanguageSetting>,
}

/// A parsed custom/project dictionary entry from `dictionaryDefinitions` or `customDictionaries`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CspellDictionaryDefinition {
    pub name: String,
    pub path: Option<PathBuf>,
    pub add_words: bool,
    pub no_suggest: bool,
    pub inline_words: Vec<String>,
    pub inline_flag_words: Vec<String>,
    pub default_enabled: bool,
}

impl CspellDictionaryDefinition {
    /// Returns `true` when this dictionary is backed by a plain-text file and marked `addWords: true`.
    pub fn is_writable_file(&self) -> bool {
        if !self.add_words {
            return false;
        }
        let Some(p) = self.path.as_deref() else {
            return false;
        };
        let lower = p
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        !lower.ends_with(".trie") && !lower.ends_with(".gz") && !lower.ends_with(".btrie")
    }
}

/// Per-language overrides from `cspell.json`'s `languageSettings`.
#[derive(Debug, Clone, Default)]
pub struct CspellLanguageSettingConfig {
    pub language_ids: Vec<String>,
    pub dictionaries: Vec<String>,
    pub ignore_reg_exp_list: Vec<String>,
    pub enabled: Option<bool>,
    pub min_word_length: Option<usize>,
}

impl CspellLanguageSettingConfig {
    pub fn matches(&self, language_id: Option<&str>) -> bool {
        if self.language_ids.is_empty() || self.language_ids.iter().any(|l| l == "*") {
            return true;
        }
        let Some(lang) = language_id else {
            return false;
        };
        let lang_lower = lang.to_ascii_lowercase();
        let mut has_positive = false;
        for id in &self.language_ids {
            if let Some(excluded) = id.strip_prefix('!') {
                if excluded.eq_ignore_ascii_case(&lang_lower) {
                    return false;
                }
            } else {
                has_positive = true;
                if id.eq_ignore_ascii_case(&lang_lower) {
                    return true;
                }
            }
        }
        !has_positive
    }
}

/// Parsed workspace CSpell configuration (supports JSON/JSONC, YAML/YML, TOML, and `package.json`).
#[derive(Debug, Clone, Default)]
pub struct CspellProjectConfig {
    pub path: Option<PathBuf>,
    pub enabled: Option<bool>,
    pub words: HashSet<String>,
    pub flag_words: HashSet<String>,
    pub dictionaries: Vec<String>,
    pub no_suggest_dictionaries: Vec<String>,
    pub dictionary_definitions: Vec<CspellDictionaryDefinition>,
    pub ignore_paths: Vec<String>,
    pub ignore_reg_exp_list: Vec<String>,
    pub patterns: HashMap<String, Vec<String>>,
    pub min_word_length: Option<usize>,
    pub ignore_random_strings: Option<bool>,
    pub min_random_length: Option<usize>,
    pub max_number_of_problems: Option<usize>,
    pub max_duplicate_problems: Option<usize>,
    pub language_settings: Vec<CspellLanguageSettingConfig>,
}

impl CspellProjectConfig {
    /// Searches `root` (and parent directories up to filesystem root) for any supported CSpell
    /// configuration file (`cspell.json`, `.cspell.yaml`, `cspell.config.yml`, `.config/cspell.*`,
    /// `.vscode/cspell.json`, `cspell.config.toml`, `package.json` with `"cspell"`, etc.).
    pub fn discover(root: &Path) -> Self {
        let mut dir = Some(root);
        while let Some(d) = dir {
            for rel_name in CSPELL_CONFIG_SEARCH_PLACES {
                let candidate = d.join(rel_name);
                if !candidate.is_file() {
                    continue;
                }
                if *rel_name == "package.json" {
                    match Self::try_load_from_package_json(&candidate, Some(root)) {
                        Ok(Some(cfg)) => return cfg,
                        Ok(None) => continue,
                        Err(err) => {
                            crate::log::log_warn(format!(
                                "failed to load cspell section from {}: {err:#}",
                                candidate.display()
                            ));
                            continue;
                        }
                    }
                }
                match Self::load_from_file_with_workspace(&candidate, Some(root)) {
                    Ok(cfg) => return cfg,
                    Err(err) => {
                        crate::log::log_warn(format!(
                            "failed to load project cspell config {}: {err:#}",
                            candidate.display()
                        ));
                    }
                }
            }
            dir = d.parent();
        }
        Self::default()
    }

    pub fn load_from_file(path: &Path) -> Result<Self> {
        Self::load_from_file_with_workspace(path, path.parent())
    }

    fn try_load_from_package_json(
        path: &Path,
        workspace_root: Option<&Path>,
    ) -> Result<Option<Self>> {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        let val: Value = serde_json::from_str(&raw)
            .with_context(|| format!("failed to parse {}", path.display()))?;
        let Some(cspell_val) = val.get("cspell").filter(|v| v.is_object()) else {
            return Ok(None);
        };
        let parsed: RawCspellConfig = serde_json::from_value(cspell_val.clone())
            .with_context(|| format!("failed to parse cspell section in {}", path.display()))?;
        Ok(Some(Self::from_raw(path, workspace_root, parsed)))
    }

    fn load_from_file_with_workspace(path: &Path, workspace_root: Option<&Path>) -> Result<Self> {
        match CspellConfigFormat::from_path(path) {
            CspellConfigFormat::PackageJson => {
                Self::try_load_from_package_json(path, workspace_root)?
                    .ok_or_else(|| anyhow!("{} does not contain a 'cspell' object", path.display()))
            }
            CspellConfigFormat::Json => {
                let raw = fs::read_to_string(path)
                    .with_context(|| format!("failed to read {}", path.display()))?;
                let cleaned = strip_jsonc_comments(&raw);
                let parsed: RawCspellConfig = serde_json::from_str(&cleaned)
                    .with_context(|| format!("failed to parse JSON {}", path.display()))?;
                Ok(Self::from_raw(path, workspace_root, parsed))
            }
            CspellConfigFormat::Yaml => {
                let raw = fs::read_to_string(path)
                    .with_context(|| format!("failed to read {}", path.display()))?;
                if raw.trim().is_empty() {
                    return Ok(Self::from_raw(
                        path,
                        workspace_root,
                        RawCspellConfig::default(),
                    ));
                }
                let parsed: RawCspellConfig = serde_yaml_ng::from_str(&raw)
                    .with_context(|| format!("failed to parse YAML {}", path.display()))?;
                Ok(Self::from_raw(path, workspace_root, parsed))
            }
            CspellConfigFormat::Toml => {
                let raw = fs::read_to_string(path)
                    .with_context(|| format!("failed to read {}", path.display()))?;
                let parsed: RawCspellConfig = toml::from_str(&raw)
                    .with_context(|| format!("failed to parse TOML {}", path.display()))?;
                Ok(Self::from_raw(path, workspace_root, parsed))
            }
        }
    }

    fn from_raw(path: &Path, workspace_root: Option<&Path>, parsed: RawCspellConfig) -> Self {
        let config_dir = path.parent().unwrap_or_else(|| Path::new("."));
        let ws_root = workspace_root.unwrap_or(config_dir);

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
        let mut patterns = HashMap::new();
        for p in parsed.patterns {
            patterns.insert(p.name.to_ascii_lowercase(), p.pattern.into_vec());
        }

        let no_suggest_set: HashSet<String> = parsed
            .no_suggest_dictionaries
            .iter()
            .filter_map(|s| {
                let t = s.trim();
                (!t.is_empty() && !t.starts_with('!')).then(|| normalize_dict_id(t))
            })
            .collect();

        let mut dictionary_definitions: Vec<CspellDictionaryDefinition> = Vec::new();
        for raw_def in parsed.dictionary_definitions {
            if let Some(def) =
                resolve_dictionary_def(raw_def, None, config_dir, ws_root, false, &no_suggest_set)
            {
                dictionary_definitions.push(def);
            }
        }

        let mut dictionaries = parsed.dictionaries;
        let mut custom_entries: Vec<(String, RawCustomDictEntry)> =
            parsed.custom_dictionaries.into_iter().collect();
        custom_entries.sort_by(|a, b| a.0.cmp(&b.0));
        for (key, entry) in custom_entries {
            match entry {
                RawCustomDictEntry::Flag(true) => {
                    dictionaries.push(key);
                }
                RawCustomDictEntry::Flag(false) => {
                    dictionaries.push(format!("!{key}"));
                }
                RawCustomDictEntry::Def(raw_def) => {
                    if let Some(def) = resolve_dictionary_def(
                        raw_def,
                        Some(&key),
                        config_dir,
                        ws_root,
                        true,
                        &no_suggest_set,
                    ) {
                        dictionary_definitions.push(def);
                    }
                }
            }
        }

        let language_settings = parsed
            .language_settings
            .into_iter()
            .map(|ls| {
                let language_ids = ls
                    .language_id
                    .map(StringOrVec::into_vec)
                    .unwrap_or_default()
                    .into_iter()
                    .flat_map(|s| {
                        s.split([',', ';', '|'])
                            .map(|p| p.trim().to_string())
                            .filter(|p| !p.is_empty())
                            .collect::<Vec<_>>()
                    })
                    .collect();
                CspellLanguageSettingConfig {
                    language_ids,
                    dictionaries: ls.dictionaries,
                    ignore_reg_exp_list: ls.ignore_reg_exp_list,
                    enabled: ls.enabled,
                    min_word_length: ls.min_word_length,
                }
            })
            .collect();

        Self {
            path: Some(path.to_path_buf()),
            enabled: parsed.enabled,
            words,
            flag_words,
            dictionaries,
            no_suggest_dictionaries: parsed.no_suggest_dictionaries,
            dictionary_definitions,
            ignore_paths: parsed.ignore_paths,
            ignore_reg_exp_list: parsed.ignore_reg_exp_list,
            patterns,
            min_word_length: parsed.min_word_length,
            ignore_random_strings: parsed.ignore_random_strings,
            min_random_length: parsed.min_random_length,
            max_number_of_problems: parsed.max_number_of_problems,
            max_duplicate_problems: parsed.max_duplicate_problems,
            language_settings,
        }
    }

    /// Human-readable name for the project config file (e.g. `.cspell.yaml`, `cspell.json`).
    pub fn display_name(&self) -> String {
        self.path
            .as_deref()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .map(str::to_string)
            .unwrap_or_else(|| "cspell.json".to_string())
    }

    /// Returns project dictionaries configured with `addWords: true` and backed by a plain-text
    /// file that apply to `language_id`.
    ///
    /// Prefers dictionaries explicitly active for `language_id`; if none of the `addWords: true`
    /// definitions are explicitly listed in `dictionaries`, falls back to all non-negated
    /// `addWords: true` definitions.
    pub fn writable_dictionaries(
        &self,
        language_id: Option<&str>,
    ) -> Vec<&CspellDictionaryDefinition> {
        let mut enabled: HashSet<String> = HashSet::new();
        let mut disabled: HashSet<String> = HashSet::new();
        for raw in self.effective_dictionaries(language_id) {
            let trimmed = raw.trim();
            if let Some(neg) = trimmed.strip_prefix('!') {
                let norm = normalize_dict_id(neg);
                enabled.remove(&norm);
                disabled.insert(norm);
            } else if !trimmed.is_empty() {
                let norm = normalize_dict_id(trimmed);
                disabled.remove(&norm);
                enabled.insert(norm);
            }
        }

        let writable: Vec<&CspellDictionaryDefinition> = self
            .dictionary_definitions
            .iter()
            .filter(|d| d.is_writable_file() && !disabled.contains(&normalize_dict_id(&d.name)))
            .collect();

        let active: Vec<&CspellDictionaryDefinition> = writable
            .iter()
            .copied()
            .filter(|d| d.default_enabled || enabled.contains(&normalize_dict_id(&d.name)))
            .collect();

        if !active.is_empty() { active } else { writable }
    }

    /// Finds a writable `addWords: true` dictionary definition by name (case/separator insensitive).
    pub fn find_writable_dictionary(&self, name: &str) -> Option<&CspellDictionaryDefinition> {
        let target = normalize_dict_id(name);
        self.dictionary_definitions
            .iter()
            .find(|d| d.is_writable_file() && normalize_dict_id(&d.name) == target)
    }

    /// Returns whether spell checking is enabled for `language_id`.
    pub fn is_enabled_for_language(&self, language_id: Option<&str>) -> bool {
        if self.enabled == Some(false) {
            return false;
        }
        if let Some(lang) = language_id
            && matches!(
                lang.to_ascii_lowercase().as_str(),
                "map" | "image" | "binary"
            )
        {
            return false;
        }
        let mut enabled = true;
        for ls in &self.language_settings {
            if ls.matches(language_id)
                && let Some(e) = ls.enabled
            {
                enabled = e;
            }
        }
        enabled
    }

    /// Effective `minWordLength` combining fallback CLI/editor config, global `cspell.json`,
    /// and matching `languageSettings`.
    pub fn effective_min_word_length(&self, language_id: Option<&str>, fallback: usize) -> usize {
        let mut val = self.min_word_length.unwrap_or(fallback);
        for ls in &self.language_settings {
            if ls.matches(language_id)
                && let Some(m) = ls.min_word_length
            {
                val = m;
            }
        }
        val.max(1)
    }

    /// Collects all dictionary directives (`"name"` and `"!name"`) from global config,
    /// `noSuggestDictionaries`, and matching `languageSettings`.
    pub fn effective_dictionaries(&self, language_id: Option<&str>) -> Vec<String> {
        let mut out = self.dictionaries.clone();
        for d in &self.no_suggest_dictionaries {
            let t = d.trim();
            if !t.is_empty() && !t.starts_with('!') {
                out.push(t.to_string());
            }
        }
        for ls in &self.language_settings {
            if ls.matches(language_id) {
                out.extend(ls.dictionaries.iter().cloned());
            }
        }
        out
    }

    /// Compiles all `ignoreRegExpList` entries (global + matching `languageSettings`),
    /// resolving named references against `patterns` and predefined CSpell pattern names.
    pub fn compiled_ignore_regexes(&self, language_id: Option<&str>) -> Vec<Regex> {
        let mut raw_entries: Vec<&str> = self
            .ignore_reg_exp_list
            .iter()
            .map(String::as_str)
            .collect();
        for ls in &self.language_settings {
            if ls.matches(language_id) {
                raw_entries.extend(ls.ignore_reg_exp_list.iter().map(String::as_str));
            }
        }

        let mut compiled = Vec::new();
        for entry in raw_entries {
            let trimmed = entry.trim();
            if trimmed.is_empty() {
                continue;
            }
            let lower = trimmed.to_ascii_lowercase();
            if let Some(named_pats) = self.patterns.get(&lower) {
                for p in named_pats {
                    if let Some(re) = compile_js_or_rust_regex(p) {
                        compiled.push(re);
                    }
                }
            } else if let Some(predefined) = predefined_pattern(&lower) {
                if let Some(re) = compile_js_or_rust_regex(predefined) {
                    compiled.push(re);
                }
            } else if let Some(re) = compile_js_or_rust_regex(trimmed) {
                compiled.push(re);
            }
        }
        compiled
    }

    /// Returns `true` if `file_path` should be skipped due to built-in lockfile/minified defaults
    /// or `cspell.json`'s `ignorePaths`.
    pub fn should_ignore_path(&self, file_path: &Path, workspace_root: Option<&Path>) -> bool {
        if is_default_ignored_file(file_path) {
            return true;
        }
        if self.ignore_paths.is_empty() {
            return false;
        }
        let rel = workspace_root
            .and_then(|root| file_path.strip_prefix(root).ok())
            .unwrap_or(file_path);
        let rel_norm = normalize_slashes(rel);
        let full_norm = normalize_slashes(file_path);
        let file_name = file_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();

        for pattern in &self.ignore_paths {
            let pat = pattern.trim();
            if pat.is_empty() || pat.starts_with('!') {
                continue;
            }
            if glob_matches_path(pat, &rel_norm, &full_norm, file_name) {
                return true;
            }
        }
        false
    }
}

/// Returns `true` for well-known lockfiles and minified/sourcemap assets that should not be
/// spell-checked by default.
pub fn is_default_ignored_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    if DEFAULT_IGNORED_FILENAMES.contains(&lower.as_str()) {
        return true;
    }
    DEFAULT_IGNORED_SUFFIXES.iter().any(|s| lower.ends_with(s))
}

fn normalize_slashes(path: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    s.trim_start_matches("./").to_string()
}

fn glob_matches_path(pattern: &str, rel_path: &str, full_path: &str, file_name: &str) -> bool {
    let mut pat = pattern.replace('\\', "/");
    pat = pat.trim_start_matches("./").to_string();
    let anchored_root = pat.starts_with('/');
    if anchored_root {
        pat = pat.trim_start_matches('/').to_string();
    }
    if pat.ends_with('/') {
        pat.push_str("**");
    }

    // Simple basename / segment pattern (no `/`, e.g. `*.min.js`, `Cargo.lock`, `node_modules`).
    if !anchored_root && !pat.contains('/') {
        if let Some(re) = glob_to_regex(&pat) {
            if re.is_match(file_name) {
                return true;
            }
            if rel_path.split('/').any(|seg| re.is_match(seg)) {
                return true;
            }
        }
        return false;
    }

    if let Some(re) = glob_to_regex(&pat) {
        if re.is_match(rel_path) || re.is_match(full_path) {
            return true;
        }
        // Also match directory prefix if pattern has no glob wildcard (e.g. `vendor/tree-sitter`).
        if !pat.contains('*')
            && !pat.contains('?')
            && (rel_path.starts_with(&format!("{pat}/")) || rel_path == pat)
        {
            return true;
        }
    }
    false
}

fn glob_to_regex(glob: &str) -> Option<Regex> {
    let mut out = String::from("^");
    let chars: Vec<char> = glob.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' => {
                if i + 1 < chars.len() && chars[i + 1] == '*' {
                    i += 2;
                    if i < chars.len() && chars[i] == '/' {
                        out.push_str("(?:.*/)?");
                        i += 1;
                    } else {
                        out.push_str(".*");
                    }
                } else {
                    out.push_str("[^/]*");
                    i += 1;
                }
            }
            '?' => {
                out.push_str("[^/]");
                i += 1;
            }
            c => {
                out.push_str(&regex::escape(&c.to_string()));
                i += 1;
            }
        }
    }
    out.push('$');
    Regex::new(&out).ok()
}

fn predefined_pattern(name_lower: &str) -> Option<&'static str> {
    match name_lower {
        "cstylecomment" => Some(r"(?://.*|/\*[\s\S]*?\*/)"),
        "string" => Some(r#"(?:"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*')"#),
        "href" => Some(r#"(?i)\bhref\s*=\s*"[^"]*""#),
        "html-symbol-entity" => Some(r"&(?:[a-zA-Z]+|#[0-9]+|#x[0-9a-fA-F]+);"),
        "urls" => Some(r#"(?i)(?:https?|ftp|file)://[^\s"')\]>`]+"#),
        "email" => Some(r"(?i)\b[a-z0-9_.\-+]+@[a-z0-9_-]+(?:\.[a-z0-9_-]+){1,4}\b"),
        "uuid" => {
            Some(r"(?i)\b[0-9a-fx]{8}-[0-9a-fx]{4}-[0-9a-fx]{4}-[0-9a-fx]{4}-[0-9a-fx]{12}\b")
        }
        "cstylehexvalue" => Some(r"(?i)\b0x[0-9a-f_]+n?\b"),
        "csshexvalue" => Some(r"(?i)#[0-9a-f]{3,8}\b"),
        "unicoderef" => Some(r"(?i)\bU\+[0-9a-f]{4,6}(?:-[0-9a-f]{4,6})?"),
        _ => None,
    }
}

/// Compiles a JS-style `/pattern/flags` regex or a raw regex string into a Rust [`Regex`].
pub fn compile_js_or_rust_regex(raw: &str) -> Option<Regex> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let (body, flags) = if let Some(rest) = trimmed.strip_prefix('/') {
        if let Some(last_slash) = rest.rfind('/') {
            let f = &rest[last_slash + 1..];
            if f.chars().all(|c| c.is_ascii_alphabetic()) {
                (&rest[..last_slash], f)
            } else {
                (trimmed, "")
            }
        } else {
            (trimmed, "")
        }
    } else {
        (trimmed, "")
    };

    let mut prefix = String::new();
    for ch in flags.chars() {
        if matches!(ch, 'i' | 'm' | 's') && !prefix.contains(ch) {
            prefix.push(ch);
        }
    }
    let pattern = if prefix.is_empty() {
        body.to_string()
    } else {
        format!("(?{prefix}){body}")
    };

    match Regex::new(&pattern) {
        Ok(re) => Some(re),
        Err(err) => {
            crate::log::log_warn(format!("ignoring unsupported regex '{raw}': {err}"));
            None
        }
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

/// Appends `word` to a project custom dictionary file (one word per line, deduplicated
/// case-insensitively while preserving existing comments, blank lines, and ordering).
pub fn add_word_to_custom_dict(path: &Path, word: &str) -> Result<()> {
    let trimmed = word.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let existing = fs::read_to_string(path).unwrap_or_default();
    let already_present = existing.lines().any(|raw_line| {
        let entry = raw_line.split('#').next().unwrap_or("").trim();
        if entry.is_empty() || entry.starts_with('!') {
            return false;
        }
        let cleaned = entry
            .trim_start_matches(['~', '+', '*'])
            .trim_end_matches(['+', '*']);
        cleaned.eq_ignore_ascii_case(trimmed)
    });
    if already_present {
        return Ok(());
    }

    let mut out = existing;
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(trimmed);
    out.push('\n');
    fs::write(path, out)?;
    Ok(())
}

/// Adds `word` to a workspace CSpell config file in its native format (JSON/JSONC, YAML/YML,
/// TOML, or `package.json`'s `"cspell"` section), creating `cspell.json` in `workspace_root`
/// if no config file exists yet.
pub fn add_word_to_project_config(
    existing_path: Option<&Path>,
    workspace_root: &Path,
    word: &str,
) -> Result<PathBuf> {
    let trimmed = word.trim();
    let target = existing_path
        .map(Path::to_path_buf)
        .unwrap_or_else(|| workspace_root.join("cspell.json"));

    if trimmed.is_empty() {
        return Ok(target);
    }

    match CspellConfigFormat::from_path(&target) {
        CspellConfigFormat::Json => {
            let mut root_val: Value = if target.is_file() {
                let raw = fs::read_to_string(&target)?;
                let cleaned = strip_jsonc_comments(&raw);
                serde_json::from_str(&cleaned)
                    .unwrap_or_else(|_| json!({ "version": "0.2", "words": [] }))
            } else {
                json!({ "version": "0.2", "words": [] })
            };
            push_word_json_obj(&mut root_val, trimmed);
            let formatted = serde_json::to_string_pretty(&root_val)?;
            fs::write(&target, format!("{formatted}\n"))?;
        }
        CspellConfigFormat::PackageJson => {
            let mut root_val: Value = if target.is_file() {
                let raw = fs::read_to_string(&target)?;
                serde_json::from_str(&raw).unwrap_or_else(|_| json!({}))
            } else {
                json!({})
            };
            if let Some(obj) = root_val.as_object_mut() {
                let cspell_val = obj
                    .entry("cspell")
                    .or_insert_with(|| json!({ "words": [] }));
                if !cspell_val.is_object() {
                    *cspell_val = json!({ "words": [] });
                }
                push_word_json_obj(cspell_val, trimmed);
            }
            let formatted = serde_json::to_string_pretty(&root_val)?;
            fs::write(&target, format!("{formatted}\n"))?;
        }
        CspellConfigFormat::Yaml => {
            let mut root_val: serde_yaml_ng::Value = if target.is_file() {
                let raw = fs::read_to_string(&target)?;
                if raw.trim().is_empty() {
                    serde_yaml_ng::Value::Mapping(serde_yaml_ng::Mapping::new())
                } else {
                    serde_yaml_ng::from_str(&raw).with_context(|| {
                        format!("failed to parse YAML config {}", target.display())
                    })?
                }
            } else {
                serde_yaml_ng::Value::Mapping(serde_yaml_ng::Mapping::new())
            };
            let words_key = serde_yaml_ng::Value::String("words".to_string());
            if let Some(map) = root_val.as_mapping_mut() {
                let entry = map
                    .entry(words_key)
                    .or_insert_with(|| serde_yaml_ng::Value::Sequence(Vec::new()));
                if let Some(seq) = entry.as_sequence_mut()
                    && !seq
                        .iter()
                        .any(|v| v.as_str().is_some_and(|s| s.eq_ignore_ascii_case(trimmed)))
                {
                    seq.push(serde_yaml_ng::Value::String(trimmed.to_string()));
                }
            }
            let mut formatted = serde_yaml_ng::to_string(&root_val)?;
            if !formatted.ends_with('\n') {
                formatted.push('\n');
            }
            fs::write(&target, formatted)?;
        }
        CspellConfigFormat::Toml => {
            let mut root_val: toml::Value = if target.is_file() {
                let raw = fs::read_to_string(&target)?;
                toml::from_str(&raw)
                    .with_context(|| format!("failed to parse TOML config {}", target.display()))?
            } else {
                toml::Value::Table(toml::map::Map::new())
            };
            if let Some(tbl) = root_val.as_table_mut() {
                let entry = tbl
                    .entry("words".to_string())
                    .or_insert_with(|| toml::Value::Array(Vec::new()));
                if let Some(arr) = entry.as_array_mut()
                    && !arr
                        .iter()
                        .any(|v| v.as_str().is_some_and(|s| s.eq_ignore_ascii_case(trimmed)))
                {
                    arr.push(toml::Value::String(trimmed.to_string()));
                }
            }
            let mut formatted = toml::to_string_pretty(&root_val)?;
            if !formatted.ends_with('\n') {
                formatted.push('\n');
            }
            fs::write(&target, formatted)?;
        }
    }

    Ok(target)
}

fn push_word_json_obj(val: &mut Value, word: &str) {
    if let Some(obj) = val.as_object_mut() {
        let words_val = obj.entry("words").or_insert_with(|| json!([]));
        if let Some(arr) = words_val.as_array_mut()
            && !arr
                .iter()
                .any(|v| v.as_str().is_some_and(|s| s.eq_ignore_ascii_case(word)))
        {
            arr.push(Value::String(word.to_string()));
        }
    }
}

fn resolve_dictionary_def(
    raw: RawDictionaryDef,
    fallback_name: Option<&str>,
    config_dir: &Path,
    workspace_root: &Path,
    default_enabled: bool,
    no_suggest_set: &HashSet<String>,
) -> Option<CspellDictionaryDefinition> {
    let combined_path = match (
        raw.path.as_deref().map(str::trim).filter(|s| !s.is_empty()),
        raw.file.as_deref().map(str::trim).filter(|s| !s.is_empty()),
    ) {
        (Some(p), Some(f)) => Some(resolve_dict_path(
            &format!("{}/{}", p.trim_end_matches(['/', '\\']), f),
            config_dir,
            workspace_root,
        )),
        (Some(p), None) => Some(resolve_dict_path(p, config_dir, workspace_root)),
        (None, Some(f)) => Some(resolve_dict_path(f, config_dir, workspace_root)),
        (None, None) => None,
    };

    let name = raw
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| fallback_name.map(str::to_string))
        .or_else(|| {
            combined_path
                .as_deref()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
                .map(str::to_string)
        })?;

    let norm = normalize_dict_id(&name);
    let no_suggest = raw.no_suggest.unwrap_or(false) || no_suggest_set.contains(&norm);

    Some(CspellDictionaryDefinition {
        name,
        path: combined_path,
        add_words: raw.add_words.unwrap_or(false),
        no_suggest,
        inline_words: raw.words,
        inline_flag_words: raw.flag_words,
        default_enabled,
    })
}

fn resolve_dict_path(raw: &str, config_dir: &Path, workspace_root: &Path) -> PathBuf {
    let ws = workspace_root.to_string_lossy();
    let expanded = raw
        .replace("${workspaceFolder}", &ws)
        .replace("${cwd}", &ws);

    if expanded == "~" {
        if let Some(home) = home_dir_path() {
            return home;
        }
    } else if let Some(rest) = expanded
        .strip_prefix("~/")
        .or_else(|| expanded.strip_prefix("~\\"))
        && let Some(home) = home_dir_path()
    {
        return home.join(rest);
    }

    let path = PathBuf::from(&expanded);
    if path.is_absolute() {
        path
    } else {
        config_dir.join(path)
    }
}

fn home_dir_path() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()))
        .map(PathBuf::from)
}
