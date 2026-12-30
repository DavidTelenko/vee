use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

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
    Script,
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
            "js" | "cjs" | "mjs" | "ts" | "cts" | "mts" => Self::Script,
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

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawOverrideConfig {
    filename: StringOrVec,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    language_id: Option<String>,
    #[serde(default)]
    words: Vec<String>,
    #[serde(default)]
    user_words: Vec<String>,
    #[serde(default)]
    ignore_words: Vec<String>,
    #[serde(default)]
    flag_words: Vec<String>,
    #[serde(default)]
    dictionaries: Vec<String>,
    #[serde(default)]
    no_suggest_dictionaries: Vec<String>,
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

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum RawIgnorePathEntry {
    Pattern(String),
    GlobDef {
        glob: String,
        #[serde(default)]
        root: Option<String>,
    },
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawCspellConfig {
    #[serde(default)]
    import: Option<StringOrVec>,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    words: Vec<String>,
    #[serde(default)]
    user_words: Vec<String>,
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
    ignore_paths: Vec<RawIgnorePathEntry>,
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
    #[serde(default)]
    enable_filetypes: Vec<String>,
    #[serde(default)]
    enabled_file_types: HashMap<String, bool>,
    #[serde(default)]
    enabled_language_ids: Vec<String>,
    #[serde(default)]
    overrides: Vec<RawOverrideConfig>,
}

/// An `ignorePaths` glob anchored to the directory of the config file that defined it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnchoredIgnorePath {
    pub pattern: String,
    pub base_dir: PathBuf,
}

/// A parsed `overrides` entry scoped to matching file globs relative to its config directory.
#[derive(Debug, Clone, Default)]
pub struct CspellOverrideConfig {
    pub filenames: Vec<String>,
    pub base_dir: PathBuf,
    pub enabled: Option<bool>,
    pub language_id: Option<String>,
    pub words: HashSet<String>,
    pub ignore_words: HashSet<String>,
    pub flag_words: HashSet<String>,
    pub dictionaries: Vec<String>,
    pub no_suggest_dictionaries: Vec<String>,
    pub ignore_reg_exp_list: Vec<String>,
    pub patterns: HashMap<String, Vec<String>>,
    pub min_word_length: Option<usize>,
    pub ignore_random_strings: Option<bool>,
    pub min_random_length: Option<usize>,
    pub max_number_of_problems: Option<usize>,
    pub max_duplicate_problems: Option<usize>,
    pub language_settings: Vec<CspellLanguageSettingConfig>,
}

impl CspellOverrideConfig {
    pub fn matches(&self, file_path: &Path, workspace_root: Option<&Path>) -> bool {
        let base = if self.base_dir.as_os_str().is_empty() {
            workspace_root
        } else {
            Some(self.base_dir.as_path())
        };
        let rel = base
            .and_then(|root| file_path.strip_prefix(root).ok())
            .or_else(|| workspace_root.and_then(|root| file_path.strip_prefix(root).ok()))
            .unwrap_or(file_path);
        let rel_norm = normalize_slashes(rel);
        let full_norm = normalize_slashes(file_path);
        let file_name = file_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();

        let mut matched = false;
        for raw in &self.filenames {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let (negated, pat) = match trimmed.strip_prefix('!') {
                Some(rest) => (true, rest.trim()),
                None => (false, trimmed),
            };
            if !pat.is_empty() && glob_matches_path(pat, &rel_norm, &full_norm, file_name) {
                matched = !negated;
            }
        }
        matched
    }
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

/// Parsed workspace CSpell configuration (supports JSON/JSONC, YAML/YML, TOML, JS/TS,
/// `package.json`, recursive `"import"` inheritance, and per-file `"overrides"`).
#[derive(Debug, Clone, Default)]
pub struct CspellProjectConfig {
    pub path: Option<PathBuf>,
    /// All config files contributing to this resolved config (primary file + imported files).
    pub source_paths: Vec<PathBuf>,
    /// Additional files watched for live reload (e.g. local modules `require()`d by a JS config
    /// or a config file that failed to load so editing it triggers a retry) without suppressing
    /// spell-checking on those files.
    pub watched_paths: Vec<PathBuf>,
    pub enabled: Option<bool>,
    pub language_id_override: Option<String>,
    pub words: HashSet<String>,
    /// Ignored words (`ignoreWords`), accumulated across imports. Overrides `flag_words` and
    /// forbidden dictionary entries, and is excluded from suggestions/completions.
    pub ignore_words: HashSet<String>,
    pub flag_words: HashSet<String>,
    pub dictionaries: Vec<String>,
    pub no_suggest_dictionaries: Vec<String>,
    pub dictionary_definitions: Vec<CspellDictionaryDefinition>,
    pub ignore_paths: Vec<AnchoredIgnorePath>,
    pub ignore_reg_exp_list: Vec<String>,
    pub patterns: HashMap<String, Vec<String>>,
    pub min_word_length: Option<usize>,
    pub ignore_random_strings: Option<bool>,
    pub min_random_length: Option<usize>,
    pub max_number_of_problems: Option<usize>,
    pub max_duplicate_problems: Option<usize>,
    pub language_settings: Vec<CspellLanguageSettingConfig>,
    pub enabled_filetypes: HashMap<String, bool>,
    pub enabled_language_ids: Vec<String>,
    pub overrides: Vec<CspellOverrideConfig>,
}

impl CspellProjectConfig {
    /// Returns the first CSpell config file discovered from `root` (walking parent directories)
    /// without parsing or executing JS/TS configs.
    pub fn find_config_path(root: &Path) -> Option<PathBuf> {
        let mut dir = Some(root);
        while let Some(d) = dir {
            for rel_name in CSPELL_CONFIG_SEARCH_PLACES {
                let candidate = d.join(rel_name);
                if !candidate.is_file() {
                    continue;
                }
                if *rel_name == "package.json" && !package_json_has_cspell_config(&candidate) {
                    continue;
                }
                return Some(clean_lexical_path(&candidate));
            }
            dir = d.parent();
        }
        None
    }

    /// Searches `root` (and parent directories up to filesystem root) for any supported CSpell
    /// configuration file (`cspell.json`, `.cspell.yaml`, `cspell.config.js`, `cspell.config.mjs`,
    /// `cspell.config.cjs`, `cspell.config.ts`, `.config/cspell.*`, `.vscode/cspell.json`,
    /// `cspell.config.toml`, `package.json` with `"cspell"`, etc.).
    pub fn discover(root: &Path) -> Self {
        let mut failed_paths: Vec<PathBuf> = Vec::new();
        let mut dir = Some(root);
        while let Some(d) = dir {
            for rel_name in CSPELL_CONFIG_SEARCH_PLACES {
                let candidate = d.join(rel_name);
                if !candidate.is_file() {
                    continue;
                }
                if *rel_name == "package.json" {
                    match Self::try_load_from_package_json(&candidate, Some(root)) {
                        Ok(Some(mut cfg)) => {
                            for fp in failed_paths {
                                if !cfg.watched_paths.contains(&fp) {
                                    cfg.watched_paths.push(fp);
                                }
                            }
                            return cfg;
                        }
                        Ok(None) => continue,
                        Err(err) => {
                            crate::log::log_warn(format!(
                                "failed to load cspell section from {}: {err:#}",
                                candidate.display()
                            ));
                            failed_paths.push(clean_lexical_path(&candidate));
                            continue;
                        }
                    }
                }
                match Self::load_from_file_with_workspace(&candidate, Some(root)) {
                    Ok(mut cfg) => {
                        for fp in failed_paths {
                            if !cfg.watched_paths.contains(&fp) {
                                cfg.watched_paths.push(fp);
                            }
                        }
                        return cfg;
                    }
                    Err(err) => {
                        crate::log::log_warn(format!(
                            "failed to load project cspell config {}: {err:#}",
                            candidate.display()
                        ));
                        failed_paths.push(clean_lexical_path(&candidate));
                    }
                }
            }
            dir = d.parent();
        }
        Self {
            watched_paths: failed_paths,
            ..Self::default()
        }
    }

    /// Returns `true` when the active config file is a JS/TS script that cannot be automatically
    /// rewritten by `add_word_to_project_config`.
    pub fn is_readonly_config(&self) -> bool {
        self.path.as_deref().is_some_and(is_script_config_path)
    }

    pub fn load_from_file(path: &Path) -> Result<Self> {
        Self::load_from_file_with_workspace(path, path.parent())
    }

    fn try_load_from_package_json(
        path: &Path,
        workspace_root: Option<&Path>,
    ) -> Result<Option<Self>> {
        let mut visited = HashSet::new();
        Self::try_load_from_package_json_recursive(path, workspace_root, &mut visited)
    }

    fn try_load_from_package_json_recursive(
        path: &Path,
        workspace_root: Option<&Path>,
        visited: &mut HashSet<PathBuf>,
    ) -> Result<Option<Self>> {
        let clean_path = clean_lexical_path(path);
        let canon = canonical_key(&clean_path);
        if !visited.insert(canon) {
            return Ok(None);
        }
        let raw = fs::read_to_string(&clean_path)
            .with_context(|| format!("failed to read {}", clean_path.display()))?;
        let val: Value = serde_json::from_str(&raw)
            .with_context(|| format!("failed to parse {}", clean_path.display()))?;
        let Some(cspell_val) = val.get("cspell").filter(|v| v.is_object()) else {
            return Ok(None);
        };
        let parsed: RawCspellConfig =
            serde_json::from_value(cspell_val.clone()).with_context(|| {
                format!("failed to parse cspell section in {}", clean_path.display())
            })?;
        Ok(Some(Self::from_raw_with_imports(
            &clean_path,
            workspace_root,
            parsed,
            visited,
        )))
    }

    fn load_from_file_with_workspace(path: &Path, workspace_root: Option<&Path>) -> Result<Self> {
        let mut visited = HashSet::new();
        Self::load_from_file_recursive(path, workspace_root, &mut visited)
            .map(|opt| opt.unwrap_or_default())
    }

    fn load_from_file_recursive(
        path: &Path,
        workspace_root: Option<&Path>,
        visited: &mut HashSet<PathBuf>,
    ) -> Result<Option<Self>> {
        let clean_path = clean_lexical_path(path);
        match CspellConfigFormat::from_path(&clean_path) {
            CspellConfigFormat::PackageJson => {
                Self::try_load_from_package_json_recursive(&clean_path, workspace_root, visited)
            }
            CspellConfigFormat::Json => {
                if !visited.insert(canonical_key(&clean_path)) {
                    return Ok(None);
                }
                let raw = fs::read_to_string(&clean_path)
                    .with_context(|| format!("failed to read {}", clean_path.display()))?;
                let cleaned = strip_jsonc_comments(&raw);
                let parsed: RawCspellConfig = serde_json::from_str(&cleaned)
                    .with_context(|| format!("failed to parse JSON {}", clean_path.display()))?;
                Ok(Some(Self::from_raw_with_imports(
                    &clean_path,
                    workspace_root,
                    parsed,
                    visited,
                )))
            }
            CspellConfigFormat::Yaml => {
                if !visited.insert(canonical_key(&clean_path)) {
                    return Ok(None);
                }
                let raw = fs::read_to_string(&clean_path)
                    .with_context(|| format!("failed to read {}", clean_path.display()))?;
                if raw.trim().is_empty() {
                    return Ok(Some(Self::from_raw_with_imports(
                        &clean_path,
                        workspace_root,
                        RawCspellConfig::default(),
                        visited,
                    )));
                }
                let parsed: RawCspellConfig = serde_yaml_ng::from_str(&raw)
                    .with_context(|| format!("failed to parse YAML {}", clean_path.display()))?;
                Ok(Some(Self::from_raw_with_imports(
                    &clean_path,
                    workspace_root,
                    parsed,
                    visited,
                )))
            }
            CspellConfigFormat::Toml => {
                if !visited.insert(canonical_key(&clean_path)) {
                    return Ok(None);
                }
                let raw = fs::read_to_string(&clean_path)
                    .with_context(|| format!("failed to read {}", clean_path.display()))?;
                let parsed: RawCspellConfig = toml::from_str(&raw)
                    .with_context(|| format!("failed to parse TOML {}", clean_path.display()))?;
                Ok(Some(Self::from_raw_with_imports(
                    &clean_path,
                    workspace_root,
                    parsed,
                    visited,
                )))
            }
            CspellConfigFormat::Script => {
                if !visited.insert(canonical_key(&clean_path)) {
                    return Ok(None);
                }
                let (parsed, deps) = load_script_cspell_config(&clean_path, workspace_root)?;
                let mut cfg =
                    Self::from_raw_with_imports(&clean_path, workspace_root, parsed, visited);
                for dep in deps {
                    let norm_dep = clean_lexical_path(&dep);
                    if !cfg.source_paths.contains(&norm_dep)
                        && !cfg.watched_paths.contains(&norm_dep)
                    {
                        cfg.watched_paths.push(norm_dep);
                    }
                }
                Ok(Some(cfg))
            }
        }
    }

    fn from_raw_with_imports(
        path: &Path,
        workspace_root: Option<&Path>,
        mut parsed: RawCspellConfig,
        visited: &mut HashSet<PathBuf>,
    ) -> Self {
        let config_dir = path.parent().unwrap_or_else(|| Path::new("."));
        let ws_root = workspace_root.unwrap_or(config_dir);
        let imports = parsed
            .import
            .take()
            .map(StringOrVec::into_vec)
            .unwrap_or_default();

        let mut acc: Option<Self> = None;
        for raw_import in imports {
            let spec = raw_import.trim();
            if spec.is_empty() {
                continue;
            }
            let Some(resolved) = resolve_import_path(spec, config_dir, ws_root) else {
                crate::log::log_warn(format!(
                    "skipping unresolved cspell import '{spec}' referenced from {}",
                    path.display()
                ));
                continue;
            };
            match Self::load_from_file_recursive(&resolved, workspace_root, visited) {
                Ok(Some(imported_cfg)) => match &mut acc {
                    Some(existing) => existing.merge_overlay(imported_cfg),
                    None => acc = Some(imported_cfg),
                },
                Ok(None) => {}
                Err(err) => {
                    crate::log::log_warn(format!(
                        "failed to load imported cspell config {} from {}: {err:#}",
                        resolved.display(),
                        path.display()
                    ));
                }
            }
        }

        let current = Self::from_raw(path, workspace_root, parsed);
        match acc {
            Some(mut base) => {
                base.merge_overlay(current);
                base
            }
            None => current,
        }
    }

    fn merge_overlay(&mut self, overlay: Self) {
        if overlay.path.is_some() {
            self.path = overlay.path;
        }
        for sp in overlay.source_paths {
            if !self.source_paths.contains(&sp) {
                self.source_paths.push(sp);
            }
        }
        for wp in overlay.watched_paths {
            if !self.watched_paths.contains(&wp) {
                self.watched_paths.push(wp);
            }
        }
        if overlay.enabled.is_some() {
            self.enabled = overlay.enabled;
        }
        if overlay.language_id_override.is_some() {
            self.language_id_override = overlay.language_id_override;
        }
        self.words.extend(overlay.words);
        self.ignore_words.extend(overlay.ignore_words);
        self.flag_words.extend(overlay.flag_words);
        self.dictionaries.extend(overlay.dictionaries);
        self.no_suggest_dictionaries
            .extend(overlay.no_suggest_dictionaries);
        for def in overlay.dictionary_definitions {
            let norm = normalize_dict_id(&def.name);
            if let Some(existing) = self
                .dictionary_definitions
                .iter_mut()
                .find(|d| normalize_dict_id(&d.name) == norm)
            {
                *existing = def;
            } else {
                self.dictionary_definitions.push(def);
            }
        }
        for ip in overlay.ignore_paths {
            if !self.ignore_paths.contains(&ip) {
                self.ignore_paths.push(ip);
            }
        }
        for re in overlay.ignore_reg_exp_list {
            if !self.ignore_reg_exp_list.contains(&re) {
                self.ignore_reg_exp_list.push(re);
            }
        }
        self.patterns.extend(overlay.patterns);
        if overlay.min_word_length.is_some() {
            self.min_word_length = overlay.min_word_length;
        }
        if overlay.ignore_random_strings.is_some() {
            self.ignore_random_strings = overlay.ignore_random_strings;
        }
        if overlay.min_random_length.is_some() {
            self.min_random_length = overlay.min_random_length;
        }
        if overlay.max_number_of_problems.is_some() {
            self.max_number_of_problems = overlay.max_number_of_problems;
        }
        if overlay.max_duplicate_problems.is_some() {
            self.max_duplicate_problems = overlay.max_duplicate_problems;
        }
        self.language_settings.extend(overlay.language_settings);
        self.enabled_filetypes.extend(overlay.enabled_filetypes);
        if !overlay.enabled_language_ids.is_empty() {
            self.enabled_language_ids = overlay.enabled_language_ids;
        }
        self.overrides.extend(overlay.overrides);
    }

    fn from_raw(path: &Path, workspace_root: Option<&Path>, parsed: RawCspellConfig) -> Self {
        let config_dir = path.parent().unwrap_or_else(|| Path::new("."));
        let ws_root = workspace_root.unwrap_or(config_dir);

        let mut words = HashSet::new();
        for w in parsed.words.into_iter().chain(parsed.user_words) {
            let trimmed = w.trim();
            if !trimmed.is_empty() {
                words.insert(trimmed.to_lowercase());
            }
        }
        let mut ignore_words = HashSet::new();
        for w in parsed.ignore_words {
            let trimmed = w.trim();
            if !trimmed.is_empty() {
                ignore_words.insert(trimmed.to_lowercase());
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

        let language_settings = convert_language_settings(parsed.language_settings);

        let ignore_paths: Vec<AnchoredIgnorePath> = parsed
            .ignore_paths
            .into_iter()
            .filter_map(|entry| match entry {
                RawIgnorePathEntry::Pattern(pattern) => {
                    (!pattern.trim().is_empty()).then(|| AnchoredIgnorePath {
                        pattern,
                        base_dir: config_dir.to_path_buf(),
                    })
                }
                RawIgnorePathEntry::GlobDef { glob, root } => {
                    if glob.trim().is_empty() {
                        return None;
                    }
                    let base_dir = root
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|r| normalize_config_path(&resolve_dict_path(r, config_dir, ws_root)))
                        .unwrap_or_else(|| config_dir.to_path_buf());
                    Some(AnchoredIgnorePath {
                        pattern: glob,
                        base_dir,
                    })
                }
            })
            .collect();

        let mut enabled_filetypes = HashMap::new();
        for ft in parsed.enable_filetypes {
            let trimmed = ft.trim();
            if let Some(neg) = trimmed.strip_prefix('!') {
                let k = neg.trim().to_ascii_lowercase();
                if !k.is_empty() {
                    enabled_filetypes.insert(k, false);
                }
            } else if !trimmed.is_empty() {
                enabled_filetypes.insert(trimmed.to_ascii_lowercase(), true);
            }
        }
        for (ft, enabled) in parsed.enabled_file_types {
            let k = ft.trim().to_ascii_lowercase();
            if !k.is_empty() {
                enabled_filetypes.insert(k, enabled);
            }
        }

        let enabled_language_ids: Vec<String> = parsed
            .enabled_language_ids
            .into_iter()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect();

        let overrides: Vec<CspellOverrideConfig> = parsed
            .overrides
            .into_iter()
            .map(|ov| {
                let mut ov_words = HashSet::new();
                for w in ov.words.into_iter().chain(ov.user_words) {
                    let t = w.trim();
                    if !t.is_empty() {
                        ov_words.insert(t.to_lowercase());
                    }
                }
                let mut ov_ignore_words = HashSet::new();
                for w in ov.ignore_words {
                    let t = w.trim();
                    if !t.is_empty() {
                        ov_ignore_words.insert(t.to_lowercase());
                    }
                }
                let mut ov_flag_words = HashSet::new();
                for w in ov.flag_words {
                    let t = w.trim();
                    if !t.is_empty() {
                        ov_flag_words.insert(t.to_lowercase());
                    }
                }
                let mut ov_patterns = HashMap::new();
                for p in ov.patterns {
                    ov_patterns.insert(p.name.to_ascii_lowercase(), p.pattern.into_vec());
                }
                CspellOverrideConfig {
                    filenames: ov.filename.into_vec(),
                    base_dir: config_dir.to_path_buf(),
                    enabled: ov.enabled,
                    language_id: ov.language_id,
                    words: ov_words,
                    ignore_words: ov_ignore_words,
                    flag_words: ov_flag_words,
                    dictionaries: ov.dictionaries,
                    no_suggest_dictionaries: ov.no_suggest_dictionaries,
                    ignore_reg_exp_list: ov.ignore_reg_exp_list,
                    patterns: ov_patterns,
                    min_word_length: ov.min_word_length,
                    ignore_random_strings: ov.ignore_random_strings,
                    min_random_length: ov.min_random_length,
                    max_number_of_problems: ov.max_number_of_problems,
                    max_duplicate_problems: ov.max_duplicate_problems,
                    language_settings: convert_language_settings(ov.language_settings),
                }
            })
            .collect();

        Self {
            path: Some(path.to_path_buf()),
            source_paths: vec![path.to_path_buf()],
            watched_paths: Vec::new(),
            enabled: parsed.enabled,
            language_id_override: None,
            words,
            ignore_words,
            flag_words,
            dictionaries,
            no_suggest_dictionaries: parsed.no_suggest_dictionaries,
            dictionary_definitions,
            ignore_paths,
            ignore_reg_exp_list: parsed.ignore_reg_exp_list,
            patterns,
            min_word_length: parsed.min_word_length,
            ignore_random_strings: parsed.ignore_random_strings,
            min_random_length: parsed.min_random_length,
            max_number_of_problems: parsed.max_number_of_problems,
            max_duplicate_problems: parsed.max_duplicate_problems,
            language_settings,
            enabled_filetypes,
            enabled_language_ids,
            overrides,
        }
    }

    /// Returns the effective config for `file_path` with matching `overrides` applied.
    /// Zero-allocation fast path (`Cow::Borrowed`) when no override matches.
    pub fn effective_for_file(
        &self,
        file_path: Option<&Path>,
        workspace_root: Option<&Path>,
    ) -> Cow<'_, Self> {
        let Some(fp) = file_path else {
            return Cow::Borrowed(self);
        };
        if self.overrides.is_empty() {
            return Cow::Borrowed(self);
        }
        let matching: Vec<&CspellOverrideConfig> = self
            .overrides
            .iter()
            .filter(|ov| ov.matches(fp, workspace_root))
            .collect();
        if matching.is_empty() {
            return Cow::Borrowed(self);
        }
        let mut merged = self.clone();
        for ov in matching {
            if ov.enabled.is_some() {
                merged.enabled = ov.enabled;
            }
            if ov.language_id.is_some() {
                merged.language_id_override = ov.language_id.clone();
            }
            merged.words.extend(ov.words.iter().cloned());
            merged.ignore_words.extend(ov.ignore_words.iter().cloned());
            merged.flag_words.extend(ov.flag_words.iter().cloned());
            merged.dictionaries.extend(ov.dictionaries.iter().cloned());
            merged
                .no_suggest_dictionaries
                .extend(ov.no_suggest_dictionaries.iter().cloned());
            for re in &ov.ignore_reg_exp_list {
                if !merged.ignore_reg_exp_list.contains(re) {
                    merged.ignore_reg_exp_list.push(re.clone());
                }
            }
            merged
                .patterns
                .extend(ov.patterns.iter().map(|(k, v)| (k.clone(), v.clone())));
            if ov.min_word_length.is_some() {
                merged.min_word_length = ov.min_word_length;
            }
            if ov.ignore_random_strings.is_some() {
                merged.ignore_random_strings = ov.ignore_random_strings;
            }
            if ov.min_random_length.is_some() {
                merged.min_random_length = ov.min_random_length;
            }
            if ov.max_number_of_problems.is_some() {
                merged.max_number_of_problems = ov.max_number_of_problems;
            }
            if ov.max_duplicate_problems.is_some() {
                merged.max_duplicate_problems = ov.max_duplicate_problems;
            }
            merged
                .language_settings
                .extend(ov.language_settings.iter().cloned());
        }
        Cow::Owned(merged)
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
        let mut enabled = true;
        if let Some(lang) = language_id {
            let lower = lang.to_ascii_lowercase();
            if matches!(lower.as_str(), "map" | "image" | "binary") {
                return false;
            }
            if !self.enabled_language_ids.is_empty()
                && !self
                    .enabled_language_ids
                    .iter()
                    .any(|l| l == "*" || l == &lower)
                && self.enabled_filetypes.get(&lower) != Some(&true)
            {
                enabled = false;
            }
            if let Some(&explicit) = self.enabled_filetypes.get(&lower) {
                enabled = explicit;
            }
        }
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

    /// Returns `true` if `file_path` should be skipped due to built-in lockfile/minified defaults,
    /// dedicated CSpell configuration / custom dictionary files, or `ignorePaths` globs
    /// (anchored to their defining config directory and supporting `!pattern` negation).
    pub fn should_ignore_path(&self, file_path: &Path, workspace_root: Option<&Path>) -> bool {
        if is_default_ignored_file(file_path) || is_cspell_config_file(file_path) {
            return true;
        }
        let norm_file = normalize_config_path(file_path);
        // Never spell-check imported/loaded CSpell config files (excluding generic `package.json`)
        // or project custom dictionary word-list files.
        let is_pkg_json = file_path
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("package.json"));
        if !is_pkg_json
            && self
                .source_paths
                .iter()
                .any(|p| p == file_path || p == &norm_file)
        {
            return true;
        }
        if self.dictionary_definitions.iter().any(|d| {
            d.path
                .as_deref()
                .is_some_and(|p| p == file_path || normalize_config_path(p) == norm_file)
        }) {
            return true;
        }
        if self.ignore_paths.is_empty() {
            return false;
        }

        let full_norm = normalize_slashes(&norm_file);
        let file_name = file_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();

        let mut ignored = false;
        for entry in &self.ignore_paths {
            let raw = entry.pattern.trim();
            if raw.is_empty() {
                continue;
            }
            let (negated, pat) = match raw.strip_prefix('!') {
                Some(rest) => (true, rest.trim()),
                None => (false, raw),
            };
            if pat.is_empty() {
                continue;
            }
            let base = if entry.base_dir.as_os_str().is_empty() {
                workspace_root
            } else {
                Some(entry.base_dir.as_path())
            };
            let rel = base
                .and_then(|root| {
                    norm_file
                        .strip_prefix(root)
                        .ok()
                        .or_else(|| file_path.strip_prefix(root).ok())
                })
                .or_else(|| {
                    workspace_root.and_then(|root| {
                        norm_file
                            .strip_prefix(root)
                            .ok()
                            .or_else(|| file_path.strip_prefix(root).ok())
                    })
                })
                .unwrap_or(file_path);
            let rel_norm = normalize_slashes(rel);
            if glob_matches_path(pat, &rel_norm, &full_norm, file_name) {
                ignored = !negated;
            }
        }
        ignored
    }
}

/// Returns `true` if `path` is a dedicated CSpell configuration file (e.g. `.cspell.json`,
/// `cspell.yaml`, `cspell.config.toml`, `.vscode/cspell.json`, `.config/cspell.yml`,
/// `cspell-ext.json`). Returns `false` for generic `package.json`.
pub fn is_cspell_config_file(path: &Path) -> bool {
    let Some(file_name) = path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    if file_name.eq_ignore_ascii_case("cspell-ext.json") {
        return true;
    }
    let parent_name = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str());
    for marker in CSPELL_ROOT_MARKERS {
        if let Some((dir, fname)) = marker.split_once('/') {
            if parent_name.is_some_and(|p| p.eq_ignore_ascii_case(dir))
                && file_name.eq_ignore_ascii_case(fname)
            {
                return true;
            }
        } else if file_name.eq_ignore_ascii_case(marker) {
            return true;
        }
    }
    false
}

fn convert_language_settings(raw: Vec<RawLanguageSetting>) -> Vec<CspellLanguageSettingConfig> {
    raw.into_iter()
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
        .collect()
}

fn canonical_key(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| clean_lexical_path(path))
}

fn normalize_config_path(path: &Path) -> PathBuf {
    clean_lexical_path(path)
}

fn clean_lexical_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(comp.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn is_script_config_path(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str(),
        "js" | "cjs" | "mjs" | "ts" | "cts" | "mts"
    )
}

fn is_ts_config_path(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str(),
        "ts" | "cts" | "mts"
    )
}

const JS_CONFIG_TIMEOUT: Duration = Duration::from_secs(5);
const JS_CONFIG_MARKER: &str = "__VEE_CSPELL_CONFIG_JSON__:";

const JS_CONFIG_LOADER_SCRIPT: &str = r#"
import { writeSync } from 'node:fs';
import { createRequire } from 'node:module';
import process from 'node:process';
import { pathToFileURL } from 'node:url';

const configPath = process.env.VEE_CSPELL_CONFIG_PATH;
const marker = process.env.VEE_CSPELL_MARKER;
process.stdout.write = process.stderr.write.bind(process.stderr);

const isObj = (v) => v !== null && typeof v === 'object' && !Array.isArray(v);
const isRegExp = (v) => v instanceof RegExp || Object.prototype.toString.call(v) === '[object RegExp]';
const isSet = (v) => v instanceof Set || Object.prototype.toString.call(v) === '[object Set]';

try {
  const mod = await import(pathToFileURL(configPath).href);
  let cfg = mod && Object.prototype.hasOwnProperty.call(mod, 'default')
    ? mod.default
    : { ...mod };
  cfg = await cfg;
  if (isObj(cfg) && Object.prototype.hasOwnProperty.call(cfg, 'default') && cfg.default != null) {
    cfg = await cfg.default;
  }
  if (typeof cfg === 'function') {
    cfg = await cfg();
  }
  if (!isObj(cfg)) {
    throw new Error('CSpell JS/TS config must export a configuration object');
  }
  const deps = [];
  try {
    const req = createRequire(configPath);
    for (const key of Object.keys(req.cache || {})) {
      if (key && !key.includes('node_modules')) {
        deps.push(key);
      }
    }
  } catch {}
  const payload = JSON.stringify({ config: cfg, deps }, (_, v) => {
    if (isRegExp(v)) return v.toString();
    if (isSet(v)) return Array.from(v);
    if (v instanceof URL) return v.href;
    return v;
  });
  writeSync(1, '\n' + marker + payload + '\n');
} catch (err) {
  process.stderr.write(String(err && err.stack ? err.stack : err) + '\n');
  process.exitCode = 1;
}
"#;

#[derive(Debug, Deserialize)]
struct ScriptPayload {
    config: RawCspellConfig,
    #[serde(default)]
    deps: Vec<String>,
}

enum ScriptRunOutcome {
    Success(String),
    NotFound,
    Failed(String),
}

fn load_script_cspell_config(
    path: &Path,
    workspace_root: Option<&Path>,
) -> Result<(RawCspellConfig, Vec<PathBuf>)> {
    let abs_path = fs::canonicalize(path).unwrap_or_else(|_| {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|d| clean_lexical_path(&d.join(path)))
                .unwrap_or_else(|_| path.to_path_buf())
        }
    });
    let config_dir = abs_path
        .parent()
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| Path::new("."));
    let cwd = workspace_root.filter(|p| p.is_dir()).unwrap_or(config_dir);

    let json_payload = evaluate_script_with_runtimes(&abs_path, cwd)?;
    let payload: ScriptPayload = serde_json::from_str(&json_payload).with_context(|| {
        format!(
            "failed to deserialize evaluated JS/TS cspell config {}",
            path.display()
        )
    })?;
    let deps = payload.deps.into_iter().map(PathBuf::from).collect();
    Ok((payload.config, deps))
}

fn evaluate_script_with_runtimes(abs_path: &Path, cwd: &Path) -> Result<String> {
    let is_ts = is_ts_config_path(abs_path);
    let mut last_err: Option<String> = None;

    // 1. Primary runtime: Node.js (native ESM + CJS; Node 23.6+ also strips TS types natively).
    match run_script_loader(
        "node",
        &["--input-type=module", "-e", JS_CONFIG_LOADER_SCRIPT],
        abs_path,
        cwd,
    ) {
        ScriptRunOutcome::Success(json) => return Ok(json),
        ScriptRunOutcome::NotFound => {}
        ScriptRunOutcome::Failed(err) => {
            if !is_ts {
                return Err(anyhow!(
                    "failed to evaluate JS cspell config {}: {err}",
                    abs_path.display()
                ));
            }
            last_err = Some(err);
            // Node 22.6..23.5 requires `--experimental-strip-types` for `.ts`/`.cts`/`.mts`.
            match run_script_loader(
                "node",
                &[
                    "--experimental-strip-types",
                    "--no-warnings",
                    "--input-type=module",
                    "-e",
                    JS_CONFIG_LOADER_SCRIPT,
                ],
                abs_path,
                cwd,
            ) {
                ScriptRunOutcome::Success(json) => return Ok(json),
                ScriptRunOutcome::NotFound => {}
                ScriptRunOutcome::Failed(err2) => {
                    if !looks_like_missing_ts_support(&err2) {
                        return Err(anyhow!(
                            "failed to evaluate TS cspell config {}: {err2}",
                            abs_path.display()
                        ));
                    }
                    last_err = Some(err2);
                }
            }
        }
    }

    // 2. Fallback runtime: Bun (handles JS and TS natively).
    match run_script_loader("bun", &["-e", JS_CONFIG_LOADER_SCRIPT], abs_path, cwd) {
        ScriptRunOutcome::Success(json) => return Ok(json),
        ScriptRunOutcome::NotFound => {}
        ScriptRunOutcome::Failed(err) => {
            if !is_ts {
                return Err(anyhow!(
                    "failed to evaluate JS cspell config {} with bun: {err}",
                    abs_path.display()
                ));
            }
            last_err = Some(err);
        }
    }

    // 3. Fallback runtime: Deno (handles JS and TS natively).
    match run_script_loader(
        "deno",
        &["eval", "--ext=mts", JS_CONFIG_LOADER_SCRIPT],
        abs_path,
        cwd,
    ) {
        ScriptRunOutcome::Success(json) => return Ok(json),
        ScriptRunOutcome::NotFound => {}
        ScriptRunOutcome::Failed(err) => {
            last_err = Some(err);
        }
    }

    if let Some(err) = last_err {
        Err(anyhow!(
            "failed to evaluate cspell script config {}: {err}",
            abs_path.display()
        ))
    } else {
        Err(anyhow!(
            "no JS/TS runtime (node, bun, deno) found on PATH to evaluate {}",
            abs_path.display()
        ))
    }
}

fn looks_like_missing_ts_support(err: &str) -> bool {
    err.contains("ERR_UNKNOWN_FILE_EXTENSION")
        || err.contains("experimental-strip-types")
        || err.contains("ERR_UNSUPPORTED_NODE_MODULES_TYPE_STRIPPING")
        || err.contains("Type stripping")
}

fn run_script_loader(
    program: &str,
    args: &[&str],
    abs_path: &Path,
    cwd: &Path,
) -> ScriptRunOutcome {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(cwd)
        .env("VEE_CSPELL_CONFIG_PATH", abs_path)
        .env("VEE_CSPELL_MARKER", JS_CONFIG_MARKER)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return ScriptRunOutcome::NotFound;
        }
        Err(err) => {
            return ScriptRunOutcome::Failed(format!("failed to spawn {program}: {err}"));
        }
    };

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    std::thread::scope(|scope| {
        let stdout_handle = scope.spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut out) = stdout_pipe {
                let _ = out.read_to_end(&mut buf);
            }
            buf
        });
        let stderr_handle = scope.spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut err) = stderr_pipe {
                let _ = err.read_to_end(&mut buf);
            }
            buf
        });

        let deadline = Instant::now() + JS_CONFIG_TIMEOUT;
        let mut poll_ms = 2u64;
        let status = loop {
            match child.try_wait() {
                Ok(Some(st)) => break Ok(st),
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        break Err(format!(
                            "{program} timed out after {}s while evaluating {}",
                            JS_CONFIG_TIMEOUT.as_secs(),
                            abs_path.display()
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(poll_ms));
                    poll_ms = (poll_ms * 2).min(15);
                }
                Err(err) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err(format!("failed waiting for {program}: {err}"));
                }
            }
        };

        let stdout_bytes = stdout_handle.join().unwrap_or_default();
        let stderr_bytes = stderr_handle.join().unwrap_or_default();

        let status = match status {
            Ok(st) => st,
            Err(msg) => return ScriptRunOutcome::Failed(msg),
        };

        let stdout = String::from_utf8_lossy(&stdout_bytes);
        let stderr = String::from_utf8_lossy(&stderr_bytes);

        if !status.success() {
            let detail = stderr.trim();
            return ScriptRunOutcome::Failed(if detail.is_empty() {
                format!("{program} exited with status {status}")
            } else {
                format!("{program} failed: {detail}")
            });
        }

        if let Some(pos) = stdout.rfind(JS_CONFIG_MARKER) {
            let rest = &stdout[pos + JS_CONFIG_MARKER.len()..];
            let json_line = rest.lines().next().unwrap_or("").trim();
            if !json_line.is_empty() {
                return ScriptRunOutcome::Success(json_line.to_string());
            }
        }

        ScriptRunOutcome::Failed(format!(
            "{program} did not produce a cspell config payload (stderr: {})",
            stderr.trim()
        ))
    })
}

fn resolve_import_path(raw: &str, config_dir: &Path, workspace_root: &Path) -> Option<PathBuf> {
    let candidate = resolve_dict_path(raw, config_dir, workspace_root);
    if candidate.is_file() {
        return Some(normalize_config_path(&candidate));
    }
    if candidate.is_dir() {
        for name in
            std::iter::once("cspell-ext.json").chain(CSPELL_CONFIG_SEARCH_PLACES.iter().copied())
        {
            let nested = candidate.join(name);
            if nested.is_file() {
                return Some(normalize_config_path(&nested));
            }
        }
    }
    // Package-style import (e.g. `@cspell/dict-foo/cspell-ext.json`): search ancestor `node_modules`.
    let trimmed = raw.trim();
    if !trimmed.starts_with('.') && !trimmed.starts_with('/') && !trimmed.starts_with('~') {
        for anc in config_dir.ancestors() {
            let nm = anc.join("node_modules").join(trimmed);
            if nm.is_file() {
                return Some(normalize_config_path(&nm));
            }
            if nm.is_dir() {
                let ext = nm.join("cspell-ext.json");
                if ext.is_file() {
                    return Some(normalize_config_path(&ext));
                }
            }
        }
    }
    None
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
        CspellConfigFormat::Script => {
            return Err(anyhow!(
                "cannot automatically modify JS/TS cspell config {}; add words to an addWords dictionary or edit the file directly",
                target.display()
            ));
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
