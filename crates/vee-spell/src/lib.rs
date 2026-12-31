pub mod config;
pub mod engine;
pub mod log;
pub mod lsp;
pub mod manager;
pub mod tokenizer;
pub mod trie;

pub use config::{
    AnchoredIgnorePath, CSPELL_CONFIG_SEARCH_PLACES, CSPELL_ROOT_MARKERS,
    CspellDictionaryDefinition, CspellOverrideConfig, CspellProjectConfig, add_word_to_custom_dict,
    add_word_to_project_config, add_word_to_user_dict, is_cspell_config_file,
    package_json_has_cspell_config, strip_jsonc_comments,
};
pub use engine::{SpellEngine, SpellIssue, SpellOptions, SpellSeverity};
pub use log::{default_log_path, log_error, log_info, log_warn};
pub use lsp::{
    CMD_ADD_PROJECT_WORD, CMD_ADD_TO_DICTIONARY, CMD_ADD_USER_WORD, CODE_ACTION_KIND_SPELL,
};
pub use manager::{
    DEFAULT_BUNDLE_DICTS, DEFAULT_DICTS_BRANCH, DEFAULT_DICTS_REPO, DictFileEntry, DictSpec,
    InstalledDictionary, SpellInstallEvent, default_cache_dir, default_dict_install_dir,
    default_user_dict_path, discover_installed_dictionaries, fetch_and_cache_catalog,
    has_any_installed_dictionary, install_dictionary, load_cached_catalog, missing_dictionaries,
    missing_starter_dictionaries, uninstall_dictionary, vee_data_dir,
};
pub use tokenizer::{
    CompoundToken, SubCompound, TokenGroup, TokenizeOptions, WordSpan, is_random_string,
    tokenize_document, tokenize_document_compounds, tokenize_document_groups, word_at_position,
    word_at_range,
};
pub use trie::{LookupResult, Trie};

use std::path::PathBuf;

/// Entry point for both the standalone `vee-spell` binary and `vee --spell-lsp`.
pub fn run_cli(args: &[String]) -> i32 {
    let mut dict_dirs: Vec<PathBuf> = Vec::new();
    let mut ensure_installed: Vec<String> = Vec::new();
    let mut min_word_length: usize = 4;
    let mut severity = SpellSeverity::Hint;
    let mut user_dict_path: Option<PathBuf> = None;
    let mut log_level: Option<vee_core::LogLevel> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--dict-dir" => {
                if let Some(val) = args.get(i + 1) {
                    dict_dirs.push(PathBuf::from(val));
                    i += 2;
                    continue;
                }
            }
            "--language" | "--dict" => {
                if let Some(val) = args.get(i + 1) {
                    ensure_installed.push(val.clone());
                    i += 2;
                    continue;
                }
            }
            "--min-word-length" => {
                if let Some(val) = args.get(i + 1)
                    && let Ok(n) = val.parse::<usize>()
                {
                    min_word_length = n.max(1);
                    i += 2;
                    continue;
                }
            }
            "--severity" => {
                if let Some(val) = args.get(i + 1) {
                    severity = SpellSeverity::parse(val);
                    i += 2;
                    continue;
                }
            }
            "--user-dict" => {
                if let Some(val) = args.get(i + 1) {
                    user_dict_path = Some(PathBuf::from(val));
                    i += 2;
                    continue;
                }
            }
            "--log-level" => {
                if let Some(val) = args.get(i + 1) {
                    log_level = vee_core::LogLevel::parse(val);
                    i += 2;
                    continue;
                }
            }
            "--stdio" => {
                i += 1;
                continue;
            }
            _ => {}
        }
        i += 1;
    }

    if vee_core::logging::active_log_path().is_none() {
        vee_core::logging::init_file_logger(
            None,
            log_level.unwrap_or(vee_core::LogLevel::Info),
            vee_core::logging::DEFAULT_MAX_LOG_BYTES,
        );
        vee_core::logging::install_panic_hook();
    } else if let Some(lvl) = log_level {
        vee_core::logging::set_log_level(lvl);
    }

    if dict_dirs.is_empty()
        && let Some(default_dir) = default_dict_install_dir()
    {
        dict_dirs.push(default_dir);
    }

    let options = SpellOptions {
        dict_dirs,
        ensure_installed,
        min_word_length,
        severity,
        user_dict_path: user_dict_path.or_else(default_user_dict_path),
    };

    log_info(format!(
        "starting vee-spell LSP (dict_dirs={:?}, ensure_installed={:?}, min_word_length={}, severity={:?})",
        options.dict_dirs, options.ensure_installed, options.min_word_length, options.severity
    ));

    if let Err(err) = lsp::run_stdio_server(options) {
        let msg = format!("vee-spell LSP fatal error: {err:#}");
        log_error(&msg);
        let _ = writeln!(std::io::stderr(), "{msg}");
        return 1;
    }
    log_info("vee-spell LSP exited cleanly");
    0
}

use std::io::Write as _;
