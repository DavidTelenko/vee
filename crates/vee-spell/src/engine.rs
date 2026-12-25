use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::config::CspellProjectConfig;
use crate::manager::{InstalledDictionary, discover_installed_dictionaries, normalize_dict_id};
use crate::tokenizer::tokenize_document;
use crate::trie::{LookupResult, Trie};

/// Diagnostic severity level emitted by `vee-spell`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpellSeverity {
    Error,
    Warning,
    Information,
    Hint,
}

impl SpellSeverity {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "error" | "err" => Self::Error,
            "warning" | "warn" => Self::Warning,
            "info" | "information" => Self::Information,
            _ => Self::Hint,
        }
    }

    /// LSP `DiagnosticSeverity` integer code (1=Error, 2=Warning, 3=Information, 4=Hint).
    pub fn lsp_code(self) -> u8 {
        match self {
            Self::Error => 1,
            Self::Warning => 2,
            Self::Information => 3,
            Self::Hint => 4,
        }
    }
}

/// Runtime options for [`SpellEngine`].
#[derive(Debug, Clone)]
pub struct SpellOptions {
    pub dict_dirs: Vec<PathBuf>,
    /// Optional allowlist of dictionary names (empty = load all installed dictionaries).
    pub languages: Vec<String>,
    pub min_word_length: usize,
    pub severity: SpellSeverity,
    pub user_dict_path: Option<PathBuf>,
}

impl Default for SpellOptions {
    fn default() -> Self {
        Self {
            dict_dirs: crate::manager::default_dict_install_dir()
                .into_iter()
                .collect(),
            languages: Vec::new(),
            min_word_length: 4,
            severity: SpellSeverity::Hint,
            user_dict_path: crate::manager::default_user_dict_path(),
        }
    }
}

/// A single spelling issue found in a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellIssue {
    pub word: String,
    pub line: usize,
    pub start_col: usize,
    pub end_col: usize,
    pub is_forbidden: bool,
}

struct LoadedDictionary {
    name: String,
    language_ids: Vec<String>,
    tries: Vec<Trie>,
}

impl LoadedDictionary {
    fn applies_to(&self, language_id: Option<&str>) -> bool {
        if self.language_ids.is_empty() || self.language_ids.iter().any(|l| l == "*") {
            return true;
        }
        let Some(lang) = language_id else {
            return false;
        };
        let lang_lower = lang.to_ascii_lowercase();
        self.language_ids
            .iter()
            .any(|l| l.eq_ignore_ascii_case(&lang_lower))
    }
}

/// In-memory spell-checking engine backed by loaded CSpell dictionaries,
/// workspace `cspell.json` words, and the user's personal word list.
pub struct SpellEngine {
    pub options: SpellOptions,
    pub project_config: CspellProjectConfig,
    pub workspace_root: Option<PathBuf>,
    dictionaries: Vec<LoadedDictionary>,
    user_words: HashSet<String>,
}

impl SpellEngine {
    /// Creates a new engine, discovering and loading dictionaries from `options.dict_dirs`.
    pub fn load(options: SpellOptions, workspace_root: Option<PathBuf>) -> Self {
        let project_config = workspace_root
            .as_deref()
            .map(CspellProjectConfig::discover)
            .unwrap_or_default();

        let user_words = options
            .user_dict_path
            .as_deref()
            .map(load_user_words)
            .unwrap_or_default();

        let discovered = discover_installed_dictionaries(&options.dict_dirs);
        let allow_set: HashSet<String> = options
            .languages
            .iter()
            .map(|l| normalize_dict_id(l))
            .collect();

        let mut dictionaries = Vec::new();
        for inst in discovered {
            if !allow_set.is_empty() && !allow_set.contains(&normalize_dict_id(&inst.name)) {
                continue;
            }
            if let Some(loaded) = load_installed_dict(&inst) {
                dictionaries.push(loaded);
            }
        }

        Self {
            options,
            project_config,
            workspace_root,
            dictionaries,
            user_words,
        }
    }

    /// Creates an engine directly from in-memory tries (useful for tests).
    pub fn from_tries(tries: Vec<Trie>, options: SpellOptions) -> Self {
        Self {
            options,
            project_config: CspellProjectConfig::default(),
            workspace_root: None,
            dictionaries: vec![LoadedDictionary {
                name: "memory".into(),
                language_ids: vec!["*".into()],
                tries,
            }],
            user_words: HashSet::new(),
        }
    }

    pub fn loaded_dictionary_names(&self) -> Vec<String> {
        self.dictionaries.iter().map(|d| d.name.clone()).collect()
    }

    pub fn has_dictionaries(&self) -> bool {
        !self.dictionaries.is_empty()
    }

    pub fn add_user_word_in_memory(&mut self, word: &str) {
        let trimmed = word.trim();
        if !trimmed.is_empty() {
            self.user_words.insert(trimmed.to_lowercase());
        }
    }

    pub fn add_project_word_in_memory(&mut self, word: &str) {
        let trimmed = word.trim();
        if !trimmed.is_empty() {
            self.project_config.words.insert(trimmed.to_lowercase());
        }
    }

    /// Checks a single word against all dictionaries active for `language_id`.
    pub fn check_word(&self, word: &str, language_id: Option<&str>) -> LookupResult {
        let lower = word.to_lowercase();

        if self.project_config.flag_words.contains(&lower) {
            return LookupResult::Forbidden;
        }
        if self.user_words.contains(&lower) || self.project_config.words.contains(&lower) {
            return LookupResult::Valid;
        }

        let mut forbidden = false;
        for dict in &self.dictionaries {
            if !dict.applies_to(language_id) {
                continue;
            }
            for trie in &dict.tries {
                match trie.lookup(word) {
                    LookupResult::Valid => return LookupResult::Valid,
                    LookupResult::Forbidden => forbidden = true,
                    LookupResult::Unknown => {}
                }
            }
        }

        if forbidden {
            LookupResult::Forbidden
        } else {
            LookupResult::Unknown
        }
    }

    /// Checks an entire document and returns all spelling issues.
    /// If no dictionaries are loaded, returns an empty list (never false-positives everything).
    pub fn check_text(&self, text: &str, language_id: Option<&str>) -> Vec<SpellIssue> {
        if self.dictionaries.is_empty() {
            return Vec::new();
        }
        let tokens = tokenize_document(text, self.options.min_word_length);
        let mut issues = Vec::new();

        for tok in tokens {
            match self.check_word(&tok.word, language_id) {
                LookupResult::Valid => {}
                LookupResult::Forbidden => issues.push(SpellIssue {
                    word: tok.word,
                    line: tok.line,
                    start_col: tok.start_col,
                    end_col: tok.end_col,
                    is_forbidden: true,
                }),
                LookupResult::Unknown => issues.push(SpellIssue {
                    word: tok.word,
                    line: tok.line,
                    start_col: tok.start_col,
                    end_col: tok.end_col,
                    is_forbidden: false,
                }),
            }
        }

        issues
    }

    /// Generates up to `limit` spelling suggestions for `word` across active dictionaries.
    pub fn suggest(&self, word: &str, language_id: Option<&str>, limit: usize) -> Vec<String> {
        if word.is_empty() || limit == 0 {
            return Vec::new();
        }
        let max_dist = if word.chars().count() <= 4 { 1 } else { 2 };
        let mut candidates: Vec<(usize, String)> = Vec::new();

        for dict in &self.dictionaries {
            if !dict.applies_to(language_id) {
                continue;
            }
            for trie in &dict.tries {
                candidates.extend(trie.suggest(word, max_dist, limit));
            }
        }

        candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for (_, cand) in candidates {
            if seen.insert(cand.to_lowercase()) {
                out.push(cand);
                if out.len() >= limit {
                    break;
                }
            }
        }
        out
    }
}

fn load_installed_dict(inst: &InstalledDictionary) -> Option<LoadedDictionary> {
    let mut tries = Vec::new();
    for file in &inst.files {
        match Trie::load_from_path(file) {
            Ok(trie) => {
                if !trie.is_empty() {
                    tries.push(trie);
                }
            }
            Err(err) => {
                crate::log::log_error(format!(
                    "failed to load dictionary '{}' file {}: {err:#}",
                    inst.name,
                    file.display()
                ));
            }
        }
    }
    if tries.is_empty() {
        return None;
    }
    Some(LoadedDictionary {
        name: inst.name.clone(),
        language_ids: inst.language_ids.clone(),
        tries,
    })
}

fn load_user_words(path: &Path) -> HashSet<String> {
    let Ok(raw) = fs::read_to_string(path) else {
        return HashSet::new();
    };
    raw.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_lowercase)
        .collect()
}
