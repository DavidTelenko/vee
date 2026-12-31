use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};

pub const DEFAULT_DICTS_REPO: &str = "streetsidesoftware/cspell-dicts";
pub const DEFAULT_DICTS_BRANCH: &str = "main";
/// Baseline CSpell dictionaries matching CSpell's default global programming bundle.
pub const DEFAULT_BUNDLE_DICTS: &[&str] = &["en_US", "software-terms", "companies", "filetypes"];

/// Metadata for an installable CSpell dictionary from `streetsidesoftware/cspell-dicts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DictSpec {
    /// Directory name in `cspell-dicts/dictionaries/<name>` (e.g. `"en_US"`, `"rust"`, `"de_DE"`).
    pub name: String,
    /// Optional human-readable description.
    #[serde(default)]
    pub description: Option<String>,
}

/// Progress & completion events emitted during background dictionary installation.
#[derive(Debug, Clone)]
pub enum SpellInstallEvent {
    Progress {
        dict: String,
        stage: String,
    },
    Completed {
        dict: String,
        dict_dir: PathBuf,
        files_downloaded: usize,
    },
    Failed {
        dict: String,
        error: String,
    },
}

/// An individual dictionary file entry within an installed CSpell dictionary package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictFileEntry {
    /// Dictionary definition name from `cspell-ext.json` (e.g. `"softwareTerms"`, `"networking-terms"`).
    pub name: String,
    /// Path to the `.trie`, `.trie.gz`, `.txt`, or `.txt.gz` file on disk.
    pub path: PathBuf,
    /// Filetype/language IDs this entry applies to (`"*"` = all files).
    pub language_ids: Vec<String>,
    /// Whether `cspell-ext.json` enables this definition by default.
    pub default_enabled: bool,
}

/// An installed CSpell dictionary discovered on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledDictionary {
    /// Canonical dictionary name (e.g. `"en_US"`, `"rust"`, `"software-terms"`).
    pub name: String,
    /// Root directory of this dictionary package.
    pub root_dir: PathBuf,
    /// Individual `.trie`, `.trie.gz`, `.txt`, `.txt.gz` files belonging to this dictionary.
    pub files: Vec<PathBuf>,
    /// Per-definition metadata preserving `cspell-ext.json` activation rules.
    pub entries: Vec<DictFileEntry>,
    /// Filetype/language IDs this dictionary applies to (`"*"` = all files).
    pub language_ids: Vec<String>,
    /// Optional description from `cspell-ext.json`.
    pub description: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GitHubContentEntry {
    name: String,
    #[serde(rename = "type")]
    entry_type: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CspellExtJson {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    dictionaries: Vec<String>,
    #[serde(default)]
    dictionary_definitions: Vec<CspellDictDef>,
    #[serde(default)]
    language_settings: Vec<CspellLanguageSetting>,
}

#[derive(Debug, Deserialize)]
struct CspellDictDef {
    #[serde(default)]
    name: String,
    #[serde(default)]
    path: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CspellLanguageSetting {
    #[serde(default)]
    language_id: Option<serde_json::Value>,
    #[serde(default)]
    dictionaries: Vec<String>,
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()))
        .map(PathBuf::from)
}

/// Standard OS data directory for `vee` (`$XDG_DATA_HOME/vee`, `%LOCALAPPDATA%\vee`, or `~/.local/share/vee`).
pub fn vee_data_dir() -> Option<PathBuf> {
    vee_core::vee_data_dir()
}

/// Default directory where `:spell install` stores downloaded CSpell dictionaries.
pub fn default_dict_install_dir() -> Option<PathBuf> {
    vee_data_dir().map(|d| d.join("spell").join("dictionaries"))
}

/// Default path for the user's personal word list (`~/.local/share/vee/spell/user-words.txt`).
pub fn default_user_dict_path() -> Option<PathBuf> {
    vee_data_dir().map(|d| d.join("spell").join("user-words.txt"))
}

/// Standard OS cache directory for the CSpell dictionary catalog.
pub fn default_cache_dir() -> Option<PathBuf> {
    if let Some(xdg) = std::env::var_os("XDG_CACHE_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(xdg).join("vee").join("spell"));
    }
    #[cfg(windows)]
    if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(local).join("vee").join("cache").join("spell"));
    }
    home_dir().map(|h| h.join(".cache/vee/spell"))
}

/// Built-in curated fallback catalog used when offline or before the first remote catalog refresh.
pub fn builtin_fallback_catalog() -> Vec<DictSpec> {
    const COMMON: &[(&str, &str)] = &[
        ("en_US", "American English"),
        ("en_GB", "British English"),
        ("en-common-misspellings", "Common English misspellings"),
        ("software-terms", "Software engineering terms"),
        ("companies", "Tech companies & brands"),
        ("filetypes", "Filetype extensions"),
        ("rust", "Rust keywords & crates"),
        ("typescript", "TypeScript & JavaScript"),
        ("node", "Node.js terms"),
        ("python", "Python standard library & terms"),
        ("golang", "Go standard library & terms"),
        ("cpp", "C / C++ terms"),
        ("csharp", "C# / .NET terms"),
        ("java", "Java terms"),
        ("lua", "Lua terms"),
        ("shell", "Bash & shell terms"),
        ("html", "HTML tags & attributes"),
        ("css", "CSS properties & values"),
        ("markdown", "Markdown terms"),
        ("sql", "SQL keywords"),
        ("docker", "Docker terms"),
        ("git", "Git terms"),
        ("de_DE", "German (Germany)"),
        ("es_ES", "Spanish (Spain)"),
        ("fr_FR", "French (France)"),
        ("it_IT", "Italian"),
        ("nl_NL", "Dutch"),
        ("pl_PL", "Polish"),
        ("pt_BR", "Portuguese (Brazil)"),
        ("ru_RU", "Russian"),
        ("sv", "Swedish"),
        ("uk_UA", "Ukrainian"),
    ];
    let mut specs: Vec<DictSpec> = COMMON
        .iter()
        .map(|&(name, desc)| DictSpec {
            name: name.to_string(),
            description: Some(desc.to_string()),
        })
        .collect();
    specs.sort_by(|a, b| a.name.cmp(&b.name));
    specs
}

/// Loads the cached dictionary catalog if present.
pub fn load_cached_catalog(cache_dir: &Path) -> Option<Vec<DictSpec>> {
    let path = cache_dir.join("catalog.json");
    let raw = fs::read_to_string(path).ok()?;
    let specs: Vec<DictSpec> = serde_json::from_str(&raw).ok()?;
    if specs.is_empty() { None } else { Some(specs) }
}

/// Fetches the dictionary catalog from GitHub (`streetsidesoftware/cspell-dicts/dictionaries`),
/// caches it locally, and returns sorted [`DictSpec`] entries.
pub fn fetch_and_cache_catalog(
    cache_dir: &Path,
    dicts_repo: &str,
    dicts_branch: &str,
) -> Result<Vec<DictSpec>> {
    let url = format!(
        "https://api.github.com/repos/{dicts_repo}/contents/dictionaries?ref={dicts_branch}"
    );
    crate::log::log_info(format!("fetching CSpell dictionary catalog from {url}"));
    let raw = http_get_string(&url).with_context(|| {
        let msg = format!("failed to fetch CSpell dictionary catalog from {url}");
        crate::log::log_error(&msg);
        msg
    })?;
    let entries: Vec<GitHubContentEntry> = serde_json::from_str(&raw)
        .with_context(|| format!("failed to parse GitHub catalog JSON from {url}"))?;

    let mut specs: Vec<DictSpec> = entries
        .into_iter()
        .filter(|e| e.entry_type == "dir" && !e.name.starts_with('.'))
        .map(|e| DictSpec {
            name: e.name,
            description: None,
        })
        .collect();

    if specs.is_empty() {
        return Err(anyhow!("fetched dictionary catalog from {url} was empty"));
    }
    specs.sort_by(|a, b| a.name.cmp(&b.name));
    specs.dedup_by(|a, b| a.name == b.name);

    if fs::create_dir_all(cache_dir).is_ok()
        && let Ok(serialized) = serde_json::to_string_pretty(&specs)
    {
        let _ = fs::write(cache_dir.join("catalog.json"), serialized);
    }
    Ok(specs)
}

/// Downloads and installs a single CSpell dictionary from `dicts_repo` into `install_dir/<dict_name>`.
pub fn install_dictionary<F>(
    dict_name: &str,
    install_dir: &Path,
    dicts_repo: &str,
    dicts_branch: &str,
    on_event: F,
) -> Result<InstalledDictionary>
where
    F: FnMut(SpellInstallEvent),
{
    install_dictionary_with_fetcher(
        dict_name,
        install_dir,
        dicts_repo,
        dicts_branch,
        on_event,
        http_get_bytes_checked,
    )
}

#[derive(Debug)]
enum FetchError {
    NotFound(anyhow::Error),
    Other(anyhow::Error),
}

impl FetchError {
    fn into_anyhow(self) -> anyhow::Error {
        match self {
            Self::NotFound(e) | Self::Other(e) => e,
        }
    }
}

fn install_dictionary_with_fetcher<F, G>(
    dict_name: &str,
    install_dir: &Path,
    dicts_repo: &str,
    dicts_branch: &str,
    mut on_event: F,
    mut fetch: G,
) -> Result<InstalledDictionary>
where
    F: FnMut(SpellInstallEvent),
    G: FnMut(&str) -> std::result::Result<Vec<u8>, FetchError>,
{
    let dict_name = dict_name.trim();
    validate_dict_name(dict_name)?;
    crate::log::log_info(format!(
        "installing dictionary '{dict_name}' from {dicts_repo}@{dicts_branch} into {}",
        install_dir.display()
    ));

    on_event(SpellInstallEvent::Progress {
        dict: dict_name.to_string(),
        stage: "Fetching cspell-ext.json...".into(),
    });

    let base_raw = format!(
        "https://raw.githubusercontent.com/{dicts_repo}/{dicts_branch}/dictionaries/{dict_name}"
    );
    let ext_url = format!("{base_raw}/cspell-ext.json");
    let ext_bytes = fetch(&ext_url)
        .map_err(FetchError::into_anyhow)
        .with_context(|| format!("failed to fetch {ext_url} (check dictionary name)"))?;
    let ext_json_raw = String::from_utf8(ext_bytes)
        .with_context(|| format!("invalid UTF-8 response from {ext_url}"))?;
    let ext_json_clean = crate::config::strip_jsonc_comments(&ext_json_raw);
    let ext: CspellExtJson = serde_json::from_str(&ext_json_clean)
        .with_context(|| format!("failed to parse cspell-ext.json for {dict_name}"))?;

    let mut rel_paths: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for def in &ext.dictionary_definitions {
        if let Some(p) = &def.path {
            let clean = normalize_rel_path(p)?;
            if seen.insert(clean.clone()) {
                rel_paths.push(clean);
            }
        }
    }

    if rel_paths.is_empty() {
        return Err(anyhow!(
            "dictionary '{dict_name}' has no downloadable dictionaryDefinitions in cspell-ext.json"
        ));
    }

    // Download all files before touching disk so a failed download never leaves
    // a broken partial installation directory behind.
    let mut payloads: Vec<(String, Vec<u8>)> = Vec::with_capacity(rel_paths.len());
    let mut tools_targets_cache: Option<Option<Vec<CspellToolsTarget>>> = None;
    let total = rel_paths.len();
    for (idx, rel) in rel_paths.iter().enumerate() {
        on_event(SpellInstallEvent::Progress {
            dict: dict_name.to_string(),
            stage: format!("Downloading {rel} ({}/{total})...", idx + 1),
        });
        let (saved_rel, bytes) = download_dict_file_with_fallbacks(
            dict_name,
            &base_raw,
            rel,
            idx + 1,
            total,
            &mut tools_targets_cache,
            &mut on_event,
            &mut fetch,
        )?;
        payloads.push((saved_rel, bytes));
    }

    let target_root = install_dir.join(dict_name);
    fs::create_dir_all(&target_root)
        .with_context(|| format!("failed to create {}", target_root.display()))?;
    fs::write(target_root.join("cspell-ext.json"), &ext_json_raw)?;

    let mut downloaded_files: Vec<PathBuf> = Vec::with_capacity(payloads.len());
    for (saved_rel, bytes) in payloads {
        let dest = target_root.join(&saved_rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&dest, &bytes).with_context(|| format!("failed to write {}", dest.display()))?;
        downloaded_files.push(dest);
    }

    let installed = parse_installed_dir(&target_root, dict_name).unwrap_or_else(|| {
        let entries = downloaded_files
            .iter()
            .map(|p| DictFileEntry {
                name: dict_name.to_string(),
                path: p.clone(),
                language_ids: vec!["*".to_string()],
                default_enabled: true,
            })
            .collect();
        InstalledDictionary {
            name: dict_name.to_string(),
            root_dir: target_root.clone(),
            files: downloaded_files.clone(),
            entries,
            language_ids: vec!["*".to_string()],
            description: ext.description,
        }
    });

    on_event(SpellInstallEvent::Completed {
        dict: dict_name.to_string(),
        dict_dir: target_root.clone(),
        files_downloaded: downloaded_files.len(),
    });
    crate::log::log_info(format!(
        "installed dictionary '{dict_name}' ({} file(s)) into {}",
        downloaded_files.len(),
        target_root.display()
    ));

    Ok(installed)
}

/// Removes an installed dictionary directory from `install_dir`.
/// Returns `Ok(true)` if the directory existed and was removed, `Ok(false)` if not found.
pub fn uninstall_dictionary(dict_name: &str, install_dir: &Path) -> Result<bool> {
    let dict_name = dict_name.trim();
    validate_dict_name(dict_name)?;
    let target = install_dir.join(dict_name);
    if target.is_dir() {
        fs::remove_dir_all(&target)
            .with_context(|| format!("failed to remove {}", target.display()))?;
        crate::log::log_info(format!(
            "uninstalled dictionary '{dict_name}' from {}",
            target.display()
        ));
        return Ok(true);
    }
    Ok(false)
}

/// Discovers all installed CSpell dictionaries across `search_dirs`.
///
/// Recognizes:
/// 1. `<dir>/<name>/cspell-ext.json` (installed by `:spell install`)
/// 2. `<dir>/dict-<name>/cspell-ext.json` (Mason / npm `@cspell/dict-*` layout)
/// 3. Standalone `.trie`, `.trie.gz`, `.txt`, `.txt.gz` files directly inside `<dir>`.
pub fn discover_installed_dictionaries(search_dirs: &[PathBuf]) -> Vec<InstalledDictionary> {
    let mut found: Vec<InstalledDictionary> = Vec::new();
    let mut seen_names: HashSet<String> = HashSet::new();

    for dir in search_dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        let mut children: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        children.sort();

        for path in children {
            if path.is_dir() {
                let Some(dir_name) = path.file_name().and_then(|s| s.to_str()) else {
                    continue;
                };
                // Normalize npm `@cspell/dict-<name>` folder names to `<name>`.
                let canonical = dir_name.strip_prefix("dict-").unwrap_or(dir_name);
                if let Some(dict) = parse_installed_dir(&path, canonical)
                    && seen_names.insert(dict.name.to_lowercase())
                {
                    found.push(dict);
                }
            } else if path.is_file() && is_dictionary_file(&path) {
                let stem = strip_dict_extensions(
                    path.file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("custom"),
                );
                if seen_names.insert(stem.to_lowercase()) {
                    found.push(InstalledDictionary {
                        name: stem.to_string(),
                        root_dir: dir.clone(),
                        files: vec![path.clone()],
                        entries: vec![DictFileEntry {
                            name: stem.to_string(),
                            path,
                            language_ids: vec!["*".to_string()],
                            default_enabled: true,
                        }],
                        language_ids: vec!["*".to_string()],
                        description: None,
                    });
                }
            }
        }
    }

    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

/// Fast short-circuit check returning `true` as soon as at least one valid installed dictionary
/// is found in `search_dirs` (avoids scanning and parsing dozens of `@cspell/dict-*` directories
/// when callers only need a boolean existence check).
pub fn has_any_installed_dictionary(search_dirs: &[PathBuf]) -> bool {
    for dir in search_dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let Some(dir_name) = path.file_name().and_then(|s| s.to_str()) else {
                    continue;
                };
                let canonical = dir_name.strip_prefix("dict-").unwrap_or(dir_name);
                if parse_installed_dir(&path, canonical).is_some() {
                    return true;
                }
            } else if path.is_file() && is_dictionary_file(&path) {
                return true;
            }
        }
    }
    false
}

/// Checks if a specific dictionary `name` is installed in any of `search_dirs`.
pub fn find_installed_dictionary(
    name: &str,
    search_dirs: &[PathBuf],
) -> Option<InstalledDictionary> {
    let target_norm = normalize_dict_id(name);
    discover_installed_dictionaries(search_dirs)
        .into_iter()
        .find(|d| normalize_dict_id(&d.name) == target_norm)
}

/// Returns dictionaries from `desired` that are not yet installed in any of `search_dirs`.
/// Expands `"default"` to [`DEFAULT_BUNDLE_DICTS`], trims whitespace, ignores empty entries,
/// and deduplicates using [`normalize_dict_id`] while preserving order.
pub fn missing_dictionaries<S: AsRef<str>>(desired: &[S], search_dirs: &[PathBuf]) -> Vec<String> {
    let installed: HashSet<String> = discover_installed_dictionaries(search_dirs)
        .into_iter()
        .map(|d| normalize_dict_id(&d.name))
        .collect();
    let mut seen: HashSet<String> = HashSet::new();
    let mut missing = Vec::new();

    for raw in desired {
        let trimmed = raw.as_ref().trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.eq_ignore_ascii_case("default") {
            for &bundle_name in DEFAULT_BUNDLE_DICTS {
                let norm = normalize_dict_id(bundle_name);
                if !installed.contains(&norm) && seen.insert(norm) {
                    missing.push(bundle_name.to_string());
                }
            }
        } else {
            let norm = normalize_dict_id(trimmed);
            if !installed.contains(&norm) && seen.insert(norm) {
                missing.push(trimmed.to_string());
            }
        }
    }
    missing
}

/// Returns the starter-pack dictionaries from [`DEFAULT_BUNDLE_DICTS`] that are not yet
/// installed in any of `search_dirs`.
pub fn missing_starter_dictionaries(search_dirs: &[PathBuf]) -> Vec<&'static str> {
    let installed: HashSet<String> = discover_installed_dictionaries(search_dirs)
        .into_iter()
        .map(|d| normalize_dict_id(&d.name))
        .collect();
    DEFAULT_BUNDLE_DICTS
        .iter()
        .copied()
        .filter(|name| !installed.contains(&normalize_dict_id(name)))
        .collect()
}

pub fn normalize_dict_id(name: &str) -> String {
    name.trim().to_ascii_lowercase().replace('-', "_")
}

fn parse_installed_dir(dir: &Path, fallback_name: &str) -> Option<InstalledDictionary> {
    let ext_path = dir.join("cspell-ext.json");
    if ext_path.is_file()
        && let Ok(raw) = fs::read_to_string(&ext_path)
        && let Ok(ext) =
            serde_json::from_str::<CspellExtJson>(&crate::config::strip_jsonc_comments(&raw))
    {
        let top_level_enabled: HashSet<String> = ext
            .dictionaries
            .iter()
            .filter(|d| !d.starts_with('!'))
            .map(|d| normalize_dict_id(d))
            .collect();

        // Map normalized dict definition name -> languageIds from `languageSettings`.
        let mut lang_setting_dicts: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        for ls in &ext.language_settings {
            let ls_langs = extract_language_ids(std::slice::from_ref(ls));
            let effective_langs = if ls_langs.is_empty() {
                vec!["*".to_string()]
            } else {
                ls_langs
            };
            for d in &ls.dictionaries {
                if d.starts_with('!') {
                    continue;
                }
                let entry = lang_setting_dicts.entry(normalize_dict_id(d)).or_default();
                for lang in &effective_langs {
                    if !entry.iter().any(|x| x == lang) {
                        entry.push(lang.clone());
                    }
                }
            }
        }

        let has_explicit_activation =
            !top_level_enabled.is_empty() || !lang_setting_dicts.is_empty();
        let pkg_lang_ids = {
            let mut ids = extract_language_ids(&ext.language_settings);
            if ids.is_empty() {
                ids.push("*".to_string());
            }
            ids
        };

        let mut files = Vec::new();
        let mut entries = Vec::new();
        for def in &ext.dictionary_definitions {
            if let Some(rel) = &def.path
                && let Ok(clean) = normalize_rel_path(rel)
                && let Some(full) = resolve_dict_file_path(dir, &clean)
                && !files.contains(&full)
            {
                let def_name = if def.name.trim().is_empty() {
                    fallback_name.to_string()
                } else {
                    def.name.trim().to_string()
                };
                let norm = normalize_dict_id(&def_name);

                let (default_enabled, entry_langs) = if !has_explicit_activation {
                    (true, pkg_lang_ids.clone())
                } else if top_level_enabled.contains(&norm) {
                    (true, vec!["*".to_string()])
                } else if let Some(langs) = lang_setting_dicts.get(&norm) {
                    (true, langs.clone())
                } else {
                    (false, pkg_lang_ids.clone())
                };

                files.push(full.clone());
                entries.push(DictFileEntry {
                    name: def_name,
                    path: full,
                    language_ids: entry_langs,
                    default_enabled,
                });
            }
        }
        if files.is_empty() {
            collect_dict_files_recursive(dir, &mut files);
            for f in &files {
                entries.push(DictFileEntry {
                    name: fallback_name.to_string(),
                    path: f.clone(),
                    language_ids: pkg_lang_ids.clone(),
                    default_enabled: true,
                });
            }
        }
        if files.is_empty() {
            return None;
        }
        return Some(InstalledDictionary {
            name: fallback_name.to_string(),
            root_dir: dir.to_path_buf(),
            files,
            entries,
            language_ids: pkg_lang_ids,
            description: ext.description.or(ext.id),
        });
    }

    let mut files = Vec::new();
    collect_dict_files_recursive(dir, &mut files);
    if files.is_empty() {
        return None;
    }
    let entries = files
        .iter()
        .map(|f| DictFileEntry {
            name: fallback_name.to_string(),
            path: f.clone(),
            language_ids: vec!["*".to_string()],
            default_enabled: true,
        })
        .collect();
    Some(InstalledDictionary {
        name: fallback_name.to_string(),
        root_dir: dir.to_path_buf(),
        files,
        entries,
        language_ids: vec!["*".to_string()],
        description: None,
    })
}

fn extract_language_ids(settings: &[CspellLanguageSetting]) -> Vec<String> {
    let mut ids = Vec::new();
    for s in settings {
        let Some(val) = &s.language_id else {
            continue;
        };
        match val {
            serde_json::Value::String(st) => {
                for part in st.split(',') {
                    let p = part.trim();
                    if !p.is_empty() && !ids.iter().any(|x| x == p) {
                        ids.push(p.to_string());
                    }
                }
            }
            serde_json::Value::Array(arr) => {
                for item in arr {
                    if let Some(st) = item.as_str() {
                        for part in st.split(',') {
                            let p = part.trim();
                            if !p.is_empty() && !ids.iter().any(|x| x == p) {
                                ids.push(p.to_string());
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    ids
}

fn collect_dict_files_recursive(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            collect_dict_files_recursive(&p, out);
        } else if p.is_file() && is_dictionary_file(&p) {
            out.push(p);
        }
    }
}

fn is_dictionary_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    name.ends_with(".trie")
        || name.ends_with(".trie.gz")
        || name.ends_with(".txt")
        || name.ends_with(".txt.gz")
}

fn strip_dict_extensions(name: &str) -> &str {
    for suffix in [".trie.gz", ".txt.gz", ".trie", ".txt"] {
        if let Some(stem) = name.strip_suffix(suffix) {
            return stem;
        }
    }
    name
}

fn validate_dict_name(name: &str) -> Result<()> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        || name.contains("..")
    {
        return Err(anyhow!("invalid dictionary name '{name}'"));
    }
    Ok(())
}

fn normalize_rel_path(raw: &str) -> Result<String> {
    let trimmed = raw.trim().trim_start_matches("./");
    let path = Path::new(trimmed);
    let mut parts = Vec::new();
    for comp in path.components() {
        match comp {
            Component::Normal(s) => {
                if let Some(st) = s.to_str() {
                    parts.push(st);
                }
            }
            Component::CurDir => {}
            _ => {
                return Err(anyhow!("unsafe relative path '{raw}' in cspell-ext.json"));
            }
        }
    }
    if parts.is_empty() {
        return Err(anyhow!("empty path in cspell-ext.json"));
    }
    Ok(parts.join("/"))
}

fn resolve_dict_file_path(dir: &Path, clean_rel: &str) -> Option<PathBuf> {
    let exact = dir.join(clean_rel);
    if exact.is_file() {
        return Some(exact);
    }
    if let Some(uncompressed) = clean_rel.strip_suffix(".gz") {
        let alt = dir.join(uncompressed);
        if alt.is_file() {
            return Some(alt);
        }
    } else {
        let alt = dir.join(format!("{clean_rel}.gz"));
        if alt.is_file() {
            return Some(alt);
        }
    }
    None
}

fn http_get_bytes_checked(url: &str) -> std::result::Result<Vec<u8>, FetchError> {
    let resp = match ureq::get(url).header("User-Agent", "vee-spell/0.1").call() {
        Ok(resp) => resp,
        Err(ureq::Error::StatusCode(404)) => {
            return Err(FetchError::NotFound(anyhow!(
                "HTTP GET {url} failed: http status: 404"
            )));
        }
        Err(err) => {
            return Err(FetchError::Other(
                anyhow::Error::new(err).context(format!("HTTP GET {url} failed")),
            ));
        }
    };
    let mut buf = Vec::new();
    resp.into_body()
        .into_reader()
        .read_to_end(&mut buf)
        .with_context(|| format!("failed reading response body from {url}"))
        .map_err(FetchError::Other)?;
    Ok(buf)
}

fn http_get_bytes(url: &str) -> Result<Vec<u8>> {
    http_get_bytes_checked(url).map_err(FetchError::into_anyhow)
}

fn http_get_string(url: &str) -> Result<String> {
    let bytes = http_get_bytes(url)?;
    String::from_utf8(bytes).with_context(|| format!("invalid UTF-8 response from {url}"))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct CspellToolsTarget {
    name: String,
    target_directory: Option<String>,
    format: Option<String>,
    sources: Vec<String>,
}

impl CspellToolsTarget {
    fn is_plaintext(&self) -> bool {
        match self.format.as_deref() {
            None | Some("") => true,
            Some(fmt) => fmt.to_ascii_lowercase().contains("text"),
        }
    }

    fn output_txt_path(&self) -> Option<String> {
        if self.name.is_empty() {
            return None;
        }
        let dir = self.target_directory.as_deref().unwrap_or(".");
        let file = if self.name.to_ascii_lowercase().ends_with(".txt") {
            self.name.clone()
        } else {
            format!("{}.txt", self.name)
        };
        normalize_rel_path(&format!("{dir}/{file}")).ok()
    }
}

#[allow(clippy::too_many_arguments)]
fn download_dict_file_with_fallbacks<F, G>(
    dict_name: &str,
    base_raw: &str,
    rel: &str,
    file_index: usize,
    total_files: usize,
    tools_targets_cache: &mut Option<Option<Vec<CspellToolsTarget>>>,
    on_event: &mut F,
    fetch: &mut G,
) -> Result<(String, Vec<u8>)>
where
    F: FnMut(SpellInstallEvent),
    G: FnMut(&str) -> std::result::Result<Vec<u8>, FetchError>,
{
    let file_url = format!("{base_raw}/{rel}");
    let orig_err = match fetch(&file_url) {
        Ok(bytes) => return Ok((rel.to_string(), bytes)),
        Err(FetchError::NotFound(err)) => err,
        Err(FetchError::Other(err)) => {
            return Err(err)
                .with_context(|| format!("failed to download dictionary file {file_url}"));
        }
    };

    // `cspell-dicts` gitignores `.gz` build artifacts; many dictionaries commit
    // uncompressed `.trie`/`.txt` files while `cspell-ext.json` references `.gz`.
    let mut fallback_url_tried: Option<String> = None;
    let last_err = if let Some(uncompressed_rel) = rel.strip_suffix(".gz") {
        let fallback_url = format!("{base_raw}/{uncompressed_rel}");
        crate::log::log_info(format!(
            "{rel} not found at {file_url}; falling back to {fallback_url}"
        ));
        on_event(SpellInstallEvent::Progress {
            dict: dict_name.to_string(),
            stage: format!("Downloading {uncompressed_rel} ({file_index}/{total_files})..."),
        });
        match fetch(&fallback_url) {
            Ok(bytes) => return Ok((uncompressed_rel.to_string(), bytes)),
            Err(FetchError::NotFound(err)) => {
                fallback_url_tried = Some(fallback_url);
                err
            }
            Err(FetchError::Other(err)) => {
                return Err(err).with_context(|| {
                    format!(
                        "failed to download dictionary file {file_url} (and fallback {fallback_url})"
                    )
                });
            }
        }
    } else {
        orig_err
    };

    // Some dictionaries (e.g. `filetypes`, `sql`) have `compress: true` without
    // `keepUncompressed: true` in `cspell-tools.config.yaml`, so neither the `.txt.gz`
    // nor `.txt` output is committed — only the plaintext source word lists under `src/`.
    let target_rel = rel.strip_suffix(".gz").unwrap_or(rel);
    if target_rel.to_ascii_lowercase().ends_with(".txt")
        && let Some(bytes) = try_download_plaintext_sources(
            dict_name,
            base_raw,
            target_rel,
            file_index,
            total_files,
            tools_targets_cache,
            on_event,
            fetch,
        )?
    {
        return Ok((target_rel.to_string(), bytes));
    }

    if let Some(fallback_url) = fallback_url_tried {
        Err(last_err).with_context(|| {
            format!("failed to download dictionary file {file_url} (and fallback {fallback_url})")
        })
    } else {
        Err(last_err).with_context(|| format!("failed to download dictionary file {file_url}"))
    }
}

#[allow(clippy::too_many_arguments)]
fn try_download_plaintext_sources<F, G>(
    dict_name: &str,
    base_raw: &str,
    target_rel: &str,
    file_index: usize,
    total_files: usize,
    tools_targets_cache: &mut Option<Option<Vec<CspellToolsTarget>>>,
    on_event: &mut F,
    fetch: &mut G,
) -> Result<Option<Vec<u8>>>
where
    F: FnMut(SpellInstallEvent),
    G: FnMut(&str) -> std::result::Result<Vec<u8>, FetchError>,
{
    let targets = tools_targets_cache.get_or_insert_with(|| {
        let cfg_url = format!("{base_raw}/cspell-tools.config.yaml");
        match fetch(&cfg_url) {
            Ok(bytes) => String::from_utf8(bytes)
                .ok()
                .map(|raw| parse_cspell_tools_targets(&raw)),
            Err(_) => None,
        }
    });

    if let Some(targets) = targets.as_deref()
        && let Some(matching) = find_matching_tools_target(targets, target_rel)
    {
        let mut src_paths = Vec::new();
        let mut seen = HashSet::new();
        for src in &matching.sources {
            if let Ok(clean) = normalize_rel_path(src)
                && clean.to_ascii_lowercase().ends_with(".txt")
                && seen.insert(clean.clone())
            {
                src_paths.push(clean);
            }
        }
        if !src_paths.is_empty() {
            crate::log::log_info(format!(
                "{target_rel} not committed; assembling from {} source file(s) in cspell-tools.config.yaml",
                src_paths.len()
            ));
            let mut combined = Vec::new();
            for src_rel in &src_paths {
                on_event(SpellInstallEvent::Progress {
                    dict: dict_name.to_string(),
                    stage: format!("Downloading {src_rel} ({file_index}/{total_files})..."),
                });
                let src_url = format!("{base_raw}/{src_rel}");
                let chunk = fetch(&src_url)
                    .map_err(FetchError::into_anyhow)
                    .with_context(|| {
                        format!(
                            "failed to download dictionary source file {src_url} (from cspell-tools.config.yaml)"
                        )
                    })?;
                if !combined.is_empty() && !combined.ends_with(b"\n") {
                    combined.push(b'\n');
                }
                combined.extend_from_slice(&chunk);
            }
            return Ok(Some(combined));
        }
    }

    // Fallback when `cspell-tools.config.yaml` is absent or has no matching target:
    // probe `src/<target_rel>` (and `src/<filename>` if nested).
    let mut candidates = Vec::new();
    if !target_rel.starts_with("src/") {
        candidates.push(format!("src/{target_rel}"));
    }
    if let Some(file_name) = Path::new(target_rel).file_name().and_then(|s| s.to_str()) {
        let flat = format!("src/{file_name}");
        if !candidates.contains(&flat) {
            candidates.push(flat);
        }
    }
    for cand in candidates {
        let cand_url = format!("{base_raw}/{cand}");
        match fetch(&cand_url) {
            Ok(bytes) => {
                crate::log::log_info(format!(
                    "{target_rel} not committed; falling back to {cand_url}"
                ));
                on_event(SpellInstallEvent::Progress {
                    dict: dict_name.to_string(),
                    stage: format!("Downloading {cand} ({file_index}/{total_files})..."),
                });
                return Ok(Some(bytes));
            }
            Err(FetchError::NotFound(_)) => continue,
            Err(FetchError::Other(err)) => {
                return Err(err).with_context(|| {
                    format!("failed to download dictionary source fallback {cand_url}")
                });
            }
        }
    }

    Ok(None)
}

fn find_matching_tools_target<'a>(
    targets: &'a [CspellToolsTarget],
    target_rel: &str,
) -> Option<&'a CspellToolsTarget> {
    let target_file = Path::new(target_rel).file_name().and_then(|s| s.to_str());
    targets
        .iter()
        .find(|t| t.is_plaintext() && t.output_txt_path().as_deref() == Some(target_rel))
        .or_else(|| {
            targets.iter().find(|t| {
                t.is_plaintext()
                    && t.output_txt_path()
                        .as_deref()
                        .is_some_and(|p| p.eq_ignore_ascii_case(target_rel))
            })
        })
        .or_else(|| {
            let file = target_file?;
            targets.iter().find(|t| {
                t.is_plaintext()
                    && t.output_txt_path()
                        .as_deref()
                        .and_then(|p| Path::new(p).file_name().and_then(|s| s.to_str()))
                        .is_some_and(|f| f.eq_ignore_ascii_case(file))
            })
        })
}

fn strip_yaml_value(raw: &str) -> String {
    let s = raw.trim();
    if let Some(rest) = s.strip_prefix('\'')
        && let Some(end) = rest.find('\'')
    {
        return rest[..end].trim().to_string();
    }
    if let Some(rest) = s.strip_prefix('"')
        && let Some(end) = rest.find('"')
    {
        return rest[..end].trim().to_string();
    }
    let without_comment = if let Some(pos) = s.find(" #") {
        &s[..pos]
    } else if s.starts_with('#') {
        ""
    } else {
        s
    };
    without_comment.trim().to_string()
}

/// Lightweight parser for the `targets:` list in `cspell-tools.config.yaml`.
fn parse_cspell_tools_targets(yaml: &str) -> Vec<CspellToolsTarget> {
    let mut targets = Vec::new();
    let mut in_targets = false;
    let mut targets_indent = 0usize;
    let mut item_indent: Option<usize> = None;
    let mut current: Option<CspellToolsTarget> = None;
    let mut in_sources = false;
    let mut sources_indent = 0usize;

    for raw_line in yaml.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = raw_line.len() - raw_line.trim_start().len();

        if !in_targets {
            if let Some(rest) = trimmed.strip_prefix("targets:")
                && strip_yaml_value(rest).is_empty()
            {
                in_targets = true;
                targets_indent = indent;
            }
            continue;
        }

        if indent < targets_indent || (indent == targets_indent && !trimmed.starts_with('-')) {
            break;
        }

        let is_new_item = match item_indent {
            None if trimmed.starts_with('-') => {
                item_indent = Some(indent);
                true
            }
            Some(ii) if indent == ii && trimmed.starts_with('-') => true,
            _ => false,
        };

        if is_new_item {
            if let Some(t) = current.take() {
                targets.push(t);
            }
            in_sources = false;
            let mut target = CspellToolsTarget::default();
            let after_dash = trimmed.trim_start_matches('-').trim();
            if !after_dash.is_empty() {
                apply_target_kv(
                    &mut target,
                    after_dash,
                    indent,
                    &mut in_sources,
                    &mut sources_indent,
                );
            }
            current = Some(target);
            continue;
        }

        let Some(target) = current.as_mut() else {
            continue;
        };

        if in_sources {
            if indent > sources_indent || (indent == sources_indent && trimmed.starts_with('-')) {
                if let Some(rest) = trimmed.strip_prefix('-') {
                    let rest = rest.trim();
                    if let Some(val) = rest.strip_prefix("filename:") {
                        let v = strip_yaml_value(val);
                        if !v.is_empty() {
                            target.sources.push(v);
                        }
                    } else if !rest.is_empty() && !rest.contains(':') {
                        let v = strip_yaml_value(rest);
                        if !v.is_empty() {
                            target.sources.push(v);
                        }
                    }
                } else if let Some(val) = trimmed.strip_prefix("filename:") {
                    let v = strip_yaml_value(val);
                    if !v.is_empty() {
                        target.sources.push(v);
                    }
                }
                continue;
            }
            in_sources = false;
        }

        apply_target_kv(
            target,
            trimmed,
            indent,
            &mut in_sources,
            &mut sources_indent,
        );
    }

    if let Some(t) = current.take() {
        targets.push(t);
    }
    targets
}

fn apply_target_kv(
    target: &mut CspellToolsTarget,
    line: &str,
    indent: usize,
    in_sources: &mut bool,
    sources_indent: &mut usize,
) {
    let Some((key, raw_val)) = line.split_once(':') else {
        return;
    };
    let key = key.trim();
    let val = raw_val.trim();
    match key {
        "name" => target.name = strip_yaml_value(val),
        "targetDirectory" => {
            let v = strip_yaml_value(val);
            if !v.is_empty() {
                target.target_directory = Some(v);
            }
        }
        "format" => {
            let v = strip_yaml_value(val);
            if !v.is_empty() {
                target.format = Some(v);
            }
        }
        "sources" => {
            if let Some(inner) = val.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                for item in inner.split(',') {
                    let v = strip_yaml_value(item);
                    if !v.is_empty() {
                        target.sources.push(v);
                    }
                }
            } else {
                *in_sources = true;
                *sources_indent = indent;
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_falls_back_from_gz_404_to_uncompressed_and_discovers_all_files() {
        let dir = tempfile::tempdir().unwrap();
        let ext_json = r#"{
            "id": "software-terms",
            "description": "Software terms",
            "dictionaryDefinitions": [
                { "name": "softwareTerms", "path": "./dict/softwareTerms.txt.gz" },
                { "name": "software-tools", "path": "./dict/software-tools.txt" }
            ],
            "languageSettings": [{ "languageId": "*", "dictionaries": ["softwareTerms"] }]
        }"#;

        let mut requested = Vec::new();
        let installed = install_dictionary_with_fetcher(
            "software-terms",
            dir.path(),
            DEFAULT_DICTS_REPO,
            DEFAULT_DICTS_BRANCH,
            |_| {},
            |url| {
                requested.push(url.to_string());
                if url.ends_with("/cspell-ext.json") {
                    Ok(ext_json.as_bytes().to_vec())
                } else if url.ends_with("/dict/softwareTerms.txt.gz") {
                    Err(FetchError::NotFound(anyhow!("404")))
                } else if url.ends_with("/dict/softwareTerms.txt") {
                    Ok(b"kubernetes\nterraform\n".to_vec())
                } else if url.ends_with("/dict/software-tools.txt") {
                    Ok(b"ripgrep\ncargo\n".to_vec())
                } else {
                    Err(FetchError::NotFound(anyhow!("unexpected {url}")))
                }
            },
        )
        .expect("install should succeed via uncompressed fallback");

        assert_eq!(installed.files.len(), 2);
        assert!(
            dir.path()
                .join("software-terms/dict/softwareTerms.txt")
                .is_file()
        );
        assert!(
            dir.path()
                .join("software-terms/dict/software-tools.txt")
                .is_file()
        );

        let discovered = discover_installed_dictionaries(&[dir.path().to_path_buf()]);
        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].files.len(), 2);
    }

    #[test]
    fn install_does_not_leave_partial_dir_on_non_404_error() {
        let dir = tempfile::tempdir().unwrap();
        let ext_json = r#"{
            "id": "en-us",
            "dictionaryDefinitions": [{ "name": "en_us", "path": "./en_US.trie.gz" }]
        }"#;

        let err = install_dictionary_with_fetcher(
            "en_US",
            dir.path(),
            DEFAULT_DICTS_REPO,
            DEFAULT_DICTS_BRANCH,
            |_| {},
            |url| {
                if url.ends_with("/cspell-ext.json") {
                    Ok(ext_json.as_bytes().to_vec())
                } else {
                    Err(FetchError::Other(anyhow!("HTTP 500")))
                }
            },
        )
        .unwrap_err();

        assert!(err.to_string().contains("en_US.trie.gz"));
        assert!(!dir.path().join("en_US").exists());
    }

    #[test]
    fn install_assembles_single_source_from_cspell_tools_config_yaml() {
        let dir = tempfile::tempdir().unwrap();
        let ext_json = r#"{
            "id": "filetypes",
            "name": "File Types",
            "dictionaryDefinitions": [
                { "name": "filetypes", "path": "./filetypes.txt.gz" }
            ],
            "dictionaries": ["filetypes"]
        }"#;
        let tools_yaml = r#"
$schema: https://example.com/schema.json
targets:
  - name: filetypes
    targetDirectory: .
    compress: true
    format: plaintext
    sources:
      - src/filetypes.txt
    sort: true
"#;

        let installed = install_dictionary_with_fetcher(
            "filetypes",
            dir.path(),
            DEFAULT_DICTS_REPO,
            DEFAULT_DICTS_BRANCH,
            |_| {},
            |url| {
                if url.ends_with("/cspell-ext.json") {
                    Ok(ext_json.as_bytes().to_vec())
                } else if url.ends_with("/cspell-tools.config.yaml") {
                    Ok(tools_yaml.as_bytes().to_vec())
                } else if url.ends_with("/src/filetypes.txt") {
                    Ok(b"rs\ntoml\nmd\n".to_vec())
                } else {
                    Err(FetchError::NotFound(anyhow!("404 {url}")))
                }
            },
        )
        .expect("filetypes install should succeed via cspell-tools.config.yaml");

        assert_eq!(installed.files.len(), 1);
        let saved = dir.path().join("filetypes/filetypes.txt");
        assert!(saved.is_file());
        assert_eq!(fs::read_to_string(&saved).unwrap(), "rs\ntoml\nmd\n");

        let discovered = discover_installed_dictionaries(&[dir.path().to_path_buf()]);
        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].name, "filetypes");
        assert_eq!(discovered[0].files, vec![saved]);
    }

    #[test]
    fn install_concatenates_multiple_sources_from_cspell_tools_config_yaml() {
        let dir = tempfile::tempdir().unwrap();
        let ext_json = r#"{
            "id": "sql",
            "dictionaryDefinitions": [
                { "name": "sql", "path": "./sql.txt.gz" }
            ],
            "dictionaries": ["sql"]
        }"#;
        let tools_yaml = r#"
targets:
  - name: 'sql'
    targetDirectory: '.'
    compress: true
    format: plaintext
    sources:
      - src/sql.txt
      - filename: src/tsql.txt
        split: true
      - filename: 'src/common-terms.txt'
    sort: true
"#;

        let installed = install_dictionary_with_fetcher(
            "sql",
            dir.path(),
            DEFAULT_DICTS_REPO,
            DEFAULT_DICTS_BRANCH,
            |_| {},
            |url| {
                if url.ends_with("/cspell-ext.json") {
                    Ok(ext_json.as_bytes().to_vec())
                } else if url.ends_with("/cspell-tools.config.yaml") {
                    Ok(tools_yaml.as_bytes().to_vec())
                } else if url.ends_with("/src/sql.txt") {
                    Ok(b"SELECT".to_vec()) // no trailing newline on purpose
                } else if url.ends_with("/src/tsql.txt") {
                    Ok(b"NVARCHAR\n".to_vec())
                } else if url.ends_with("/src/common-terms.txt") {
                    Ok(b"DBA\n".to_vec())
                } else {
                    Err(FetchError::NotFound(anyhow!("404 {url}")))
                }
            },
        )
        .expect("sql install should concatenate all sources");

        assert_eq!(installed.files.len(), 1);
        let saved = dir.path().join("sql/sql.txt");
        assert_eq!(
            fs::read_to_string(&saved).unwrap(),
            "SELECT\nNVARCHAR\nDBA\n"
        );
    }

    #[test]
    fn install_falls_back_to_src_path_when_tools_yaml_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let ext_json = r#"{
            "id": "custom",
            "dictionaryDefinitions": [
                { "name": "custom", "path": "./dict/custom.txt.gz" }
            ]
        }"#;

        let installed = install_dictionary_with_fetcher(
            "custom",
            dir.path(),
            DEFAULT_DICTS_REPO,
            DEFAULT_DICTS_BRANCH,
            |_| {},
            |url| {
                if url.ends_with("/cspell-ext.json") {
                    Ok(ext_json.as_bytes().to_vec())
                } else if url.ends_with("/src/custom.txt") {
                    Ok(b"alpha\nbeta\n".to_vec())
                } else {
                    Err(FetchError::NotFound(anyhow!("404 {url}")))
                }
            },
        )
        .expect("install should succeed via direct src/ fallback");

        assert_eq!(installed.files.len(), 1);
        let saved = dir.path().join("custom/dict/custom.txt");
        assert!(saved.is_file());
        assert_eq!(fs::read_to_string(&saved).unwrap(), "alpha\nbeta\n");
    }
}
