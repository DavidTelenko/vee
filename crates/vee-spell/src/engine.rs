use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::config::{CspellDictionaryDefinition, CspellProjectConfig, is_cspell_config_file};
use crate::manager::{InstalledDictionary, discover_installed_dictionaries, normalize_dict_id};
use crate::tokenizer::{
    DEFAULT_MIN_RANDOM_LENGTH, TokenizeOptions, WordSpan, tokenize_document_compounds,
    word_at_position, word_at_range,
};
use crate::trie::{LookupResult, Trie};

/// CSpell default cap on total spelling diagnostics emitted for a single document.
pub const DEFAULT_MAX_NUMBER_OF_PROBLEMS: usize = 100;
/// CSpell default cap on repeated diagnostics for the same misspelled word in a single document.
pub const DEFAULT_MAX_DUPLICATE_PROBLEMS: usize = 5;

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
    /// Dictionaries configured to be auto-installed on startup.
    /// Does NOT restrict loading: all installed dictionaries discovered in `dict_dirs` are used.
    pub ensure_installed: Vec<String>,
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
            ensure_installed: Vec::new(),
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

struct LoadedDictEntry {
    name_norm: String,
    language_ids: Vec<String>,
    default_enabled: bool,
    no_suggest: bool,
    trie: Trie,
}

impl LoadedDictEntry {
    fn applies_to_language(&self, language_id: Option<&str>) -> bool {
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

struct LoadedDictionary {
    name: String,
    name_norm: String,
    is_project: bool,
    entries: Vec<LoadedDictEntry>,
}

/// In-memory spell-checking engine backed by loaded CSpell dictionaries,
/// workspace `cspell.json` words, and the user's personal word list.
pub struct SpellEngine {
    pub options: SpellOptions,
    pub project_config: CspellProjectConfig,
    pub workspace_root: Option<PathBuf>,
    dictionaries: Vec<LoadedDictionary>,
    user_words: HashSet<String>,
    config_mtimes: HashMap<PathBuf, Option<SystemTime>>,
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

        let mut dictionaries = Vec::new();
        for inst in discovered {
            if let Some(loaded) = load_installed_dict(&inst) {
                dictionaries.push(loaded);
            }
        }
        for def in &project_config.dictionary_definitions {
            if let Some(loaded) = load_project_dict_def(def) {
                dictionaries.push(loaded);
            }
        }

        let config_mtimes = snapshot_watched_mtimes(&project_config, &options);

        Self {
            options,
            project_config,
            workspace_root,
            dictionaries,
            user_words,
            config_mtimes,
        }
    }

    /// Creates an engine directly from in-memory tries (useful for tests).
    pub fn from_tries(tries: Vec<Trie>, options: SpellOptions) -> Self {
        let entries = tries
            .into_iter()
            .enumerate()
            .map(|(idx, trie)| LoadedDictEntry {
                name_norm: format!("memory_{idx}"),
                language_ids: vec!["*".into()],
                default_enabled: true,
                no_suggest: false,
                trie,
            })
            .collect();
        Self {
            options,
            project_config: CspellProjectConfig::default(),
            workspace_root: None,
            dictionaries: vec![LoadedDictionary {
                name: "memory".into(),
                name_norm: "memory".into(),
                is_project: false,
                entries,
            }],
            user_words: HashSet::new(),
            config_mtimes: HashMap::new(),
        }
    }

    /// Reloads the workspace CSpell configuration (including `"import"` chains), project
    /// `dictionaryDefinitions`, and `user_words` without re-parsing global installed tries.
    pub fn reload_project_config(&mut self) {
        self.project_config = self
            .workspace_root
            .as_deref()
            .map(CspellProjectConfig::discover)
            .unwrap_or_default();

        self.user_words = self
            .options
            .user_dict_path
            .as_deref()
            .map(load_user_words)
            .unwrap_or_default();

        self.dictionaries.retain(|d| !d.is_project);
        for def in &self.project_config.dictionary_definitions {
            if let Some(loaded) = load_project_dict_def(def) {
                self.dictionaries.push(loaded);
            }
        }

        self.config_mtimes = snapshot_watched_mtimes(&self.project_config, &self.options);
    }

    /// Reloads project configuration if any watched config file, imported config, custom
    /// dictionary, or user dictionary changed on disk since the last load.
    /// Returns `true` if a reload occurred.
    pub fn reload_if_stale(&mut self) -> bool {
        let mut stale = false;
        for (path, prev_mtime) in &self.config_mtimes {
            let curr = file_mtime(path);
            if curr != *prev_mtime {
                stale = true;
                break;
            }
        }
        if !stale
            && self.project_config.path.is_none()
            && let Some(root) = self.workspace_root.as_deref()
            && let Some(found) = CspellProjectConfig::find_config_path(root)
            && !self.config_mtimes.contains_key(&found)
        {
            stale = true;
        }
        if stale {
            self.reload_project_config();
        }
        stale
    }

    /// Returns `true` if `path` is a CSpell configuration file, one of this engine's loaded
    /// config/import/dictionary paths, or the user's personal dictionary file.
    pub fn is_watched_config_path(&self, path: &Path) -> bool {
        if is_cspell_config_file(path) {
            return true;
        }
        let canon = fs::canonicalize(path).ok();
        let matches = |p: &Path| {
            p == path
                || canon
                    .as_deref()
                    .is_some_and(|c| fs::canonicalize(p).ok().as_deref() == Some(c))
        };
        if self.config_mtimes.keys().any(|p| matches(p)) {
            return true;
        }
        path.file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("package.json"))
            && crate::config::package_json_has_cspell_config(path)
    }

    /// Refreshes the cached mtime for `path` after an in-process write (e.g. code action).
    pub fn refresh_watched_mtime(&mut self, path: &Path) {
        self.config_mtimes
            .insert(path.to_path_buf(), file_mtime(path));
    }

    pub fn loaded_dictionary_names(&self) -> Vec<String> {
        self.dictionaries.iter().map(|d| d.name.clone()).collect()
    }

    pub fn has_dictionaries(&self) -> bool {
        self.dictionaries
            .iter()
            .any(|d| d.entries.iter().any(|e| !e.trie.is_empty()))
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

    /// Inserts `word` in-memory into a named project dictionary (e.g. an `addWords: true`
    /// dictionary) so diagnostics update immediately without restarting the LSP.
    pub fn add_dictionary_word_in_memory(&mut self, dict_name: &str, word: &str) {
        let trimmed = word.trim();
        if trimmed.is_empty() {
            return;
        }
        let target_norm = normalize_dict_id(dict_name);
        let mut inserted = false;
        for dict in &mut self.dictionaries {
            if dict.name_norm == target_norm {
                for entry in &mut dict.entries {
                    entry.trie.insert_word_list_entry(trimmed);
                    inserted = true;
                }
            }
        }
        if !inserted
            || !self
                .project_config
                .effective_dictionaries(None)
                .iter()
                .any(|d| normalize_dict_id(d.trim()) == target_norm)
        {
            self.project_config.words.insert(trimmed.to_lowercase());
        }
    }

    /// Returns project dictionaries configured with `addWords: true` applicable to `language_id`.
    pub fn writable_dictionaries(
        &self,
        language_id: Option<&str>,
    ) -> Vec<&CspellDictionaryDefinition> {
        self.project_config.writable_dictionaries(language_id)
    }

    /// Returns the display filename of the active project CSpell config (defaulting to `"cspell.json"`).
    pub fn project_config_display_name(&self) -> String {
        self.project_config.display_name()
    }

    /// Returns `true` when the active project CSpell config is a read-only JS/TS script.
    pub fn project_config_is_readonly(&self) -> bool {
        self.project_config.is_readonly_config()
    }

    fn dict_overrides_for_config(
        cfg: &CspellProjectConfig,
        language_id: Option<&str>,
    ) -> (HashSet<String>, HashSet<String>) {
        let mut enabled = HashSet::new();
        let mut disabled = HashSet::new();
        for raw in cfg.effective_dictionaries(language_id) {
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
        (enabled, disabled)
    }

    fn dict_overrides(&self, language_id: Option<&str>) -> (HashSet<String>, HashSet<String>) {
        Self::dict_overrides_for_config(&self.project_config, language_id)
    }

    fn is_entry_active(
        pkg_norm: &str,
        entry: &LoadedDictEntry,
        language_id: Option<&str>,
        enabled_overrides: &HashSet<String>,
        disabled_overrides: &HashSet<String>,
    ) -> bool {
        if disabled_overrides.contains(&entry.name_norm) || disabled_overrides.contains(pkg_norm) {
            return false;
        }
        if enabled_overrides.contains(&entry.name_norm) || enabled_overrides.contains(pkg_norm) {
            return true;
        }
        entry.default_enabled && entry.applies_to_language(language_id)
    }

    /// Checks a single word against all dictionaries active for `language_id`.
    pub fn check_word(&self, word: &str, language_id: Option<&str>) -> LookupResult {
        let (enabled_overrides, disabled_overrides) = self.dict_overrides(language_id);
        self.check_word_for_config(
            &self.project_config,
            word,
            language_id,
            &enabled_overrides,
            &disabled_overrides,
        )
    }

    fn check_word_for_config(
        &self,
        cfg: &CspellProjectConfig,
        word: &str,
        language_id: Option<&str>,
        enabled_overrides: &HashSet<String>,
        disabled_overrides: &HashSet<String>,
    ) -> LookupResult {
        let lower = word.to_lowercase();

        // CSpell precedence: `ignoreWords` always suppresses diagnostics (even `flagWords`
        // and forbidden dictionary entries).
        if cfg.ignore_words.contains(&lower) {
            return LookupResult::Valid;
        }
        if cfg.flag_words.contains(&lower) {
            return LookupResult::Forbidden;
        }
        if self.user_words.contains(&lower) || cfg.words.contains(&lower) {
            return LookupResult::Valid;
        }

        let mut forbidden = false;
        for dict in &self.dictionaries {
            for entry in &dict.entries {
                if !Self::is_entry_active(
                    &dict.name_norm,
                    entry,
                    language_id,
                    enabled_overrides,
                    disabled_overrides,
                ) {
                    continue;
                }
                match entry.trie.lookup(word) {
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

    /// Checks an entire document (without a file path) and returns all spelling issues.
    /// If no dictionaries are loaded, returns an empty list (never false-positives everything).
    pub fn check_text(&self, text: &str, language_id: Option<&str>) -> Vec<SpellIssue> {
        self.check_document(text, language_id, None)
    }

    /// Checks a document with full path-aware `ignorePaths`, CSpell config skipping,
    /// per-file `overrides`, `languageSettings`, `ignoreRegExpList`, compound + whole-word-first
    /// lookup, and problem caps.
    pub fn check_document(
        &self,
        text: &str,
        language_id: Option<&str>,
        file_path: Option<&Path>,
    ) -> Vec<SpellIssue> {
        if !self.has_dictionaries() {
            return Vec::new();
        }
        let cfg = self
            .project_config
            .effective_for_file(file_path, self.workspace_root.as_deref());
        let effective_lang = cfg.language_id_override.as_deref().or(language_id);
        if !cfg.is_enabled_for_language(effective_lang) {
            return Vec::new();
        }
        if let Some(path) = file_path
            && cfg.should_ignore_path(path, self.workspace_root.as_deref())
        {
            return Vec::new();
        }

        let min_word_length =
            cfg.effective_min_word_length(effective_lang, self.options.min_word_length);
        let ignore_random_strings = cfg.ignore_random_strings.unwrap_or(true);
        let min_random_length = cfg.min_random_length.unwrap_or(DEFAULT_MIN_RANDOM_LENGTH);
        let max_problems = cfg
            .max_number_of_problems
            .unwrap_or(DEFAULT_MAX_NUMBER_OF_PROBLEMS);
        let max_duplicates = cfg
            .max_duplicate_problems
            .unwrap_or(DEFAULT_MAX_DUPLICATE_PROBLEMS);
        let extra_ignore_regexes = cfg.compiled_ignore_regexes(effective_lang);

        let tok_opts = TokenizeOptions {
            min_word_length,
            language_id: effective_lang,
            ignore_random_strings,
            min_random_length,
            extra_ignore_regexes: &extra_ignore_regexes,
        };
        let compounds = tokenize_document_compounds(text, &tok_opts);
        let (enabled_overrides, disabled_overrides) =
            Self::dict_overrides_for_config(&cfg, effective_lang);

        let mut issues = Vec::new();
        let mut dup_counts: HashMap<String, usize> = HashMap::new();

        let push_issue = |tok: WordSpan,
                          is_forbidden: bool,
                          issues: &mut Vec<SpellIssue>,
                          dup_counts: &mut HashMap<String, usize>|
         -> bool {
            if max_problems > 0 && issues.len() >= max_problems {
                return false;
            }
            if max_duplicates > 0 {
                let count = dup_counts.entry(tok.word.to_lowercase()).or_insert(0);
                if *count >= max_duplicates {
                    return true;
                }
                *count += 1;
            }
            issues.push(SpellIssue {
                word: tok.word,
                line: tok.line,
                start_col: tok.start_col,
                end_col: tok.end_col,
                is_forbidden,
            });
            true
        };

        'compound: for compound in compounds {
            if max_problems > 0 && issues.len() >= max_problems {
                break;
            }

            // 1. Whole compound check (e.g. `bellsouth.net`, `uuidv4`, `amex-au`, `b25lyw1ledpmbg93zxix`).
            if let Some(whole) = compound.whole {
                match self.check_word_for_config(
                    &cfg,
                    &whole.word,
                    effective_lang,
                    &enabled_overrides,
                    &disabled_overrides,
                ) {
                    LookupResult::Valid => continue 'compound,
                    LookupResult::Forbidden => {
                        if !push_issue(whole, true, &mut issues, &mut dup_counts) {
                            break 'compound;
                        }
                        continue 'compound;
                    }
                    LookupResult::Unknown => {}
                }
            }

            // 2. `.`/`_`/`+`-delimited sub-compounds (e.g. `uuidv4` in `obj.uuidv4`, `amex-au` in `cfg.amex-au`).
            for sub in compound.sub_compounds {
                if max_problems > 0 && issues.len() >= max_problems {
                    break 'compound;
                }

                if let Some(sub_whole) = sub.whole {
                    match self.check_word_for_config(
                        &cfg,
                        &sub_whole.word,
                        effective_lang,
                        &enabled_overrides,
                        &disabled_overrides,
                    ) {
                        LookupResult::Valid => continue,
                        LookupResult::Forbidden => {
                            if !push_issue(sub_whole, true, &mut issues, &mut dup_counts) {
                                break 'compound;
                            }
                            continue;
                        }
                        LookupResult::Unknown => {}
                    }
                }

                // 3. Alphabetic + camelCase token groups.
                for group in sub.groups {
                    if max_problems > 0 && issues.len() >= max_problems {
                        break 'compound;
                    }

                    // Whole-word-first check (e.g. `PostgreSQL`, `macOS`, `cSpell`, `JavaScript`).
                    if let Some(full) = group.full {
                        match self.check_word_for_config(
                            &cfg,
                            &full.word,
                            effective_lang,
                            &enabled_overrides,
                            &disabled_overrides,
                        ) {
                            LookupResult::Valid => continue,
                            LookupResult::Forbidden => {
                                if !push_issue(full, true, &mut issues, &mut dup_counts) {
                                    break 'compound;
                                }
                                continue;
                            }
                            LookupResult::Unknown => {
                                if !group.was_split && group.parts.is_empty() {
                                    if !push_issue(full, false, &mut issues, &mut dup_counts) {
                                        break 'compound;
                                    }
                                    continue;
                                }
                            }
                        }
                    }

                    // Fall back to camelCase/PascalCase sub-words.
                    for part in group.parts {
                        match self.check_word_for_config(
                            &cfg,
                            &part.word,
                            effective_lang,
                            &enabled_overrides,
                            &disabled_overrides,
                        ) {
                            LookupResult::Valid => {}
                            LookupResult::Forbidden => {
                                if !push_issue(part, true, &mut issues, &mut dup_counts) {
                                    break 'compound;
                                }
                            }
                            LookupResult::Unknown => {
                                if !push_issue(part, false, &mut issues, &mut dup_counts) {
                                    break 'compound;
                                }
                            }
                        }
                    }
                }
            }
        }

        issues
    }

    /// Resolves the best target word span at a single-line cursor position or UTF-16 range,
    /// preferring a camelCase sub-word when the full identifier is not itself a valid word.
    pub fn word_span_at_line(
        &self,
        line_text: &str,
        line_idx: usize,
        start_col: usize,
        end_col: usize,
        language_id: Option<&str>,
    ) -> Option<WordSpan> {
        let line = line_text.strip_suffix('\r').unwrap_or(line_text);
        if start_col < end_col {
            return word_at_range(line, line_idx, start_col, end_col);
        }
        let (full, sub) = word_at_position(line, line_idx, start_col)?;
        if let Some(sub_span) = sub {
            if self.check_word(&full.word, language_id) != LookupResult::Valid {
                return Some(sub_span);
            }
            if self.suggest(&full.word, language_id, 1).is_empty() {
                return Some(sub_span);
            }
        }
        Some(full)
    }

    /// Generates up to `limit` spelling suggestions for `word` across active dictionaries
    /// (works even when `word` is already spelled correctly).
    pub fn suggest(&self, word: &str, language_id: Option<&str>, limit: usize) -> Vec<String> {
        if word.is_empty() || limit == 0 {
            return Vec::new();
        }
        let initial_max_dist = if word.chars().count() <= 4 { 1 } else { 2 };
        let (enabled_overrides, disabled_overrides) = self.dict_overrides(language_id);
        let mut candidates = self.collect_suggestions(
            word,
            language_id,
            initial_max_dist,
            limit,
            &enabled_overrides,
            &disabled_overrides,
        );
        if candidates.is_empty() && initial_max_dist < 2 {
            candidates = self.collect_suggestions(
                word,
                language_id,
                2,
                limit,
                &enabled_overrides,
                &disabled_overrides,
            );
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

    fn collect_suggestions(
        &self,
        word: &str,
        language_id: Option<&str>,
        max_dist: usize,
        limit: usize,
        enabled_overrides: &HashSet<String>,
        disabled_overrides: &HashSet<String>,
    ) -> Vec<(usize, String)> {
        let mut candidates = Vec::new();
        for dict in &self.dictionaries {
            for entry in &dict.entries {
                if entry.no_suggest
                    || !Self::is_entry_active(
                        &dict.name_norm,
                        entry,
                        language_id,
                        enabled_overrides,
                        disabled_overrides,
                    )
                {
                    continue;
                }
                candidates.extend(entry.trie.suggest(word, max_dist, limit));
            }
        }
        candidates
    }

    /// Generates up to `limit` autocompletion candidates for `prefix` across user words,
    /// project words, and active dictionaries, falling back to fuzzy spelling suggestions
    /// if fewer than `limit` prefix matches exist.
    pub fn complete(&self, prefix: &str, language_id: Option<&str>, limit: usize) -> Vec<String> {
        if prefix.is_empty() || limit == 0 {
            return Vec::new();
        }
        let lower = prefix.to_lowercase();
        let (enabled_overrides, disabled_overrides) = self.dict_overrides(language_id);
        let mut candidates: Vec<String> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();

        // 1. User and project words matching prefix.
        let mut custom_matches: Vec<&String> = self
            .user_words
            .iter()
            .chain(self.project_config.words.iter())
            .filter(|w| w.starts_with(&lower))
            .collect();
        custom_matches.sort_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));
        for w in custom_matches {
            if seen.insert(w.clone()) {
                candidates.push(w.clone());
                if candidates.len() >= limit {
                    return candidates;
                }
            }
        }

        // 2. Active dictionary prefix matches (BFS shortest-first per trie).
        let mut dict_matches: Vec<String> = Vec::new();
        for dict in &self.dictionaries {
            for entry in &dict.entries {
                if entry.no_suggest
                    || !Self::is_entry_active(
                        &dict.name_norm,
                        entry,
                        language_id,
                        &enabled_overrides,
                        &disabled_overrides,
                    )
                {
                    continue;
                }
                dict_matches.extend(entry.trie.complete_prefix(prefix, limit));
            }
        }
        dict_matches.sort_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));
        for w in dict_matches {
            if seen.insert(w.to_lowercase()) {
                candidates.push(w);
                if candidates.len() >= limit {
                    return candidates;
                }
            }
        }

        // 3. If prefix matches are sparse (e.g. typo while typing), fill with fuzzy suggestions.
        if candidates.len() < limit && prefix.chars().count() >= 3 {
            let remaining = limit - candidates.len();
            for sugg in self.suggest(prefix, language_id, remaining + 2) {
                if seen.insert(sugg.to_lowercase()) {
                    candidates.push(sugg);
                    if candidates.len() >= limit {
                        break;
                    }
                }
            }
        }

        candidates
    }
}

fn load_installed_dict(inst: &InstalledDictionary) -> Option<LoadedDictionary> {
    let mut entries = Vec::new();
    for entry in &inst.entries {
        match Trie::load_from_path(&entry.path) {
            Ok(trie) => {
                if !trie.is_empty() {
                    entries.push(LoadedDictEntry {
                        name_norm: normalize_dict_id(&entry.name),
                        language_ids: entry.language_ids.clone(),
                        default_enabled: entry.default_enabled,
                        no_suggest: false,
                        trie,
                    });
                }
            }
            Err(err) => {
                crate::log::log_error(format!(
                    "failed to load dictionary '{}' file {}: {err:#}",
                    inst.name,
                    entry.path.display()
                ));
            }
        }
    }
    if entries.is_empty() {
        return None;
    }
    Some(LoadedDictionary {
        name_norm: normalize_dict_id(&inst.name),
        name: inst.name.clone(),
        is_project: false,
        entries,
    })
}

fn load_project_dict_def(def: &CspellDictionaryDefinition) -> Option<LoadedDictionary> {
    let mut trie = if let Some(path) = def.path.as_deref() {
        if path.is_file() {
            match Trie::load_from_path(path) {
                Ok(t) => t,
                Err(err) => {
                    crate::log::log_warn(format!(
                        "failed to load project dictionary '{}' from {}: {err:#}",
                        def.name,
                        path.display()
                    ));
                    Trie::new()
                }
            }
        } else {
            Trie::new()
        }
    } else {
        Trie::new()
    };

    for w in &def.inline_words {
        trie.insert_word_list_entry(w);
    }
    for fw in &def.inline_flag_words {
        let trimmed = fw.trim();
        if !trimmed.is_empty() {
            trie.insert_word_list_entry(&format!("!{trimmed}"));
        }
    }

    // Keep empty tries for `addWords: true` dictionaries so words added during the session
    // take effect immediately in-memory.
    if trie.is_empty() && !def.add_words {
        return None;
    }

    let norm = normalize_dict_id(&def.name);
    Some(LoadedDictionary {
        name: def.name.clone(),
        name_norm: norm.clone(),
        is_project: true,
        entries: vec![LoadedDictEntry {
            name_norm: norm,
            language_ids: vec!["*".into()],
            default_enabled: def.default_enabled,
            no_suggest: def.no_suggest,
            trie,
        }],
    })
}

fn file_mtime(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok().and_then(|m| m.modified().ok())
}

fn snapshot_watched_mtimes(
    cfg: &CspellProjectConfig,
    options: &SpellOptions,
) -> HashMap<PathBuf, Option<SystemTime>> {
    let mut map = HashMap::new();
    for p in &cfg.source_paths {
        map.insert(p.clone(), file_mtime(p));
    }
    for p in &cfg.watched_paths {
        map.insert(p.clone(), file_mtime(p));
    }
    if let Some(p) = options.user_dict_path.as_deref() {
        map.insert(p.to_path_buf(), file_mtime(p));
    }
    for def in &cfg.dictionary_definitions {
        if let Some(p) = def.path.as_deref() {
            map.insert(p.to_path_buf(), file_mtime(p));
        }
    }
    map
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
