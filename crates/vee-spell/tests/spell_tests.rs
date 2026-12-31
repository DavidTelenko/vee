use std::io::Cursor;

use flate2::Compression;
use flate2::write::GzEncoder;
use serde_json::{Value, json};
use std::io::Write as _;

use vee_spell::config::{CspellProjectConfig, add_word_to_project_config};
use vee_spell::engine::{SpellEngine, SpellOptions, SpellSeverity};
use vee_spell::lsp::{read_lsp_message, run_server_io, write_lsp_message};
use vee_spell::manager::{
    default_dict_install_dir, discover_installed_dictionaries, uninstall_dictionary,
};
use vee_spell::tokenizer::tokenize_document;
use vee_spell::trie::{LookupResult, Trie};

#[test]
fn trie_v3_parses_words_references_and_special_prefixes() {
    let sample = "\
#!/usr/bin/env cspell-trie reader
TrieXv3
base=32
# Test trie
__DATA__
apple$5
apply$5
hello$5
help$4
!teh$4
~world$6
";
    let trie = Trie::from_trie_v3(sample).expect("valid TrieXv3");
    assert_eq!(trie.lookup("apple"), LookupResult::Valid);
    assert_eq!(trie.lookup("apply"), LookupResult::Valid);
    assert_eq!(trie.lookup("hello"), LookupResult::Valid);
    assert_eq!(trie.lookup("help"), LookupResult::Valid);
    assert_eq!(trie.lookup("World"), LookupResult::Valid);
    assert_eq!(trie.lookup("WORLD"), LookupResult::Valid);
    assert_eq!(trie.lookup("teh"), LookupResult::Forbidden);
    assert_eq!(trie.lookup("aple"), LookupResult::Unknown);

    let suggs = trie.suggest("helo", 1, 5);
    assert!(
        suggs.iter().any(|(_, w)| w == "hello"),
        "expected 'hello' in suggestions: {suggs:?}"
    );
}

#[test]
fn trie_loads_real_cspell_en_us_if_present() {
    let Some(dict_dir) = default_dict_install_dir() else {
        return;
    };
    let found = discover_installed_dictionaries(&[dict_dir]);
    let Some(en_us) = found.iter().find(|d| d.name.eq_ignore_ascii_case("en_us")) else {
        return;
    };
    let Some(path) = en_us.files.iter().find(|p| {
        let name = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        name.ends_with(".trie") || name.ends_with(".trie.gz")
    }) else {
        return;
    };

    let trie = Trie::load_from_path(path).expect("load real en_US trie");
    assert_eq!(trie.lookup("hello"), LookupResult::Valid);
    assert_eq!(trie.lookup("dictionary"), LookupResult::Valid);
    assert_eq!(trie.lookup("spelling"), LookupResult::Valid);
    assert_eq!(trie.lookup("English"), LookupResult::Valid);
    assert_eq!(trie.lookup("english"), LookupResult::Valid);
    assert_eq!(trie.lookup("qwertyzxcvbn"), LookupResult::Unknown);

    let suggs = trie.suggest("speling", 1, 5);
    assert!(
        suggs
            .iter()
            .any(|(_, w)| w.eq_ignore_ascii_case("spelling")),
        "expected 'spelling' suggestion for 'speling', got: {suggs:?}"
    );
}

#[test]
fn word_list_txt_and_gz_loading() {
    let dir = tempfile::tempdir().unwrap();
    let txt_path = dir.path().join("custom.txt");
    std::fs::write(
        &txt_path,
        "# comment\nRustacean\n+tokio\n!mispelled\n~serde\n",
    )
    .unwrap();

    let trie = Trie::load_from_path(&txt_path).unwrap();
    assert_eq!(trie.lookup("Rustacean"), LookupResult::Valid);
    assert_eq!(trie.lookup("rustacean"), LookupResult::Valid);
    assert_eq!(trie.lookup("tokio"), LookupResult::Valid);
    assert_eq!(trie.lookup("Serde"), LookupResult::Valid);
    assert_eq!(trie.lookup("mispelled"), LookupResult::Forbidden);

    let gz_path = dir.path().join("custom.txt.gz");
    let mut enc = GzEncoder::new(Vec::new(), Compression::default());
    enc.write_all(b"async\nawait\n").unwrap();
    std::fs::write(&gz_path, enc.finish().unwrap()).unwrap();

    let gz_trie = Trie::load_from_path(&gz_path).unwrap();
    assert_eq!(gz_trie.lookup("async"), LookupResult::Valid);
    assert_eq!(gz_trie.lookup("await"), LookupResult::Valid);
}

#[test]
fn tokenizer_handles_code_identifiers_and_cspell_directives() {
    let doc = "\
let camelCaseWord = \"https://example.com/typoo\";
let XMLHttpRequest = 0xdeadbeef;
// cspell:disable-next-line
let ignoredTypooo = 1;
let keptTypooo = 2; // cspell:disable-line
// cspell:disable
let disabledBlockTypooo = 3;
// cspell:enable
// cspell:ignore mycustomident
let mycustomident = \"speling\";
";
    let tokens = tokenize_document(doc, 4);
    let words: Vec<&str> = tokens.iter().map(|t| t.word.as_str()).collect();

    assert!(words.contains(&"camel"));
    assert!(words.contains(&"Case"));
    assert!(words.contains(&"Word"));
    assert!(words.contains(&"Http"));
    assert!(words.contains(&"Request"));
    assert!(words.contains(&"speling"));

    // URL, hex, directives, and inline-ignored identifiers must be skipped.
    assert!(!words.contains(&"typoo"));
    assert!(!words.contains(&"deadbeef"));
    assert!(!words.contains(&"ignored"));
    assert!(!words.contains(&"Typooo"));
    assert!(!words.contains(&"disabled"));
    assert!(!words.contains(&"mycustomident"));
}

#[test]
fn manager_discovers_vee_and_mason_layouts_and_uninstalls() {
    let dir = tempfile::tempdir().unwrap();

    // Standard vee layout: <dir>/rust/cspell-ext.json + dict/rust.txt
    let rust_dir = dir.path().join("rust");
    std::fs::create_dir_all(rust_dir.join("dict")).unwrap();
    std::fs::write(
        rust_dir.join("cspell-ext.json"),
        r#"{
            "id": "rust",
            "description": "Rust dictionary",
            "dictionaryDefinitions": [{ "name": "rust", "path": "./dict/rust.txt" }],
            "languageSettings": [{ "languageId": "rust", "dictionaries": ["rust"] }]
        }"#,
    )
    .unwrap();
    std::fs::write(rust_dir.join("dict/rust.txt"), "rustacean\ncargo\n").unwrap();

    // Mason/npm layout: <dir>/dict-en_us/cspell-ext.json
    let mason_dir = dir.path().join("dict-en_us");
    std::fs::create_dir_all(&mason_dir).unwrap();
    std::fs::write(
        mason_dir.join("cspell-ext.json"),
        r#"{
            "id": "en-us",
            "dictionaryDefinitions": [{ "name": "en_us", "path": "./words.txt" }],
            "languageSettings": [{ "languageId": "*", "dictionaries": ["en_us"] }]
        }"#,
    )
    .unwrap();
    std::fs::write(mason_dir.join("words.txt"), "hello\nworld\n").unwrap();

    let found = discover_installed_dictionaries(&[dir.path().to_path_buf()]);
    let names: Vec<&str> = found.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, vec!["en_us", "rust"]);

    assert!(uninstall_dictionary("rust", dir.path()).unwrap());
    assert!(!uninstall_dictionary("rust", dir.path()).unwrap());
    let after = discover_installed_dictionaries(&[dir.path().to_path_buf()]);
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].name, "en_us");
}

#[test]
fn manager_discovers_uncompressed_trie_referenced_as_gz_in_cspell_ext() {
    let dir = tempfile::tempdir().unwrap();
    let en_dir = dir.path().join("en_US");
    std::fs::create_dir_all(&en_dir).unwrap();
    std::fs::write(
        en_dir.join("cspell-ext.json"),
        r#"{
            "id": "en-us",
            "dictionaryDefinitions": [{ "name": "en_us", "path": "./en_US.trie.gz" }],
            "languageSettings": [{ "languageId": "*", "dictionaries": ["en_us"] }]
        }"#,
    )
    .unwrap();
    std::fs::write(
        en_dir.join("en_US.trie"),
        "#!/usr/bin/env cspell-trie reader\nTrieXv3\nbase=32\n__DATA__\nhello$5\nworld$5\n",
    )
    .unwrap();

    let found = discover_installed_dictionaries(&[dir.path().to_path_buf()]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "en_US");
    assert_eq!(found[0].files, vec![en_dir.join("en_US.trie")]);

    let engine = SpellEngine::load(
        SpellOptions {
            dict_dirs: vec![dir.path().to_path_buf()],
            ..SpellOptions::default()
        },
        None,
    );
    assert!(engine.check_text("hello world", None).is_empty());
    assert_eq!(engine.check_text("hello speling", None).len(), 1);
}

#[test]
fn lsp_server_end_to_end_diagnostics_code_actions_and_project_word_command() {
    let ws = tempfile::tempdir().unwrap();
    let dict_dir = tempfile::tempdir().unwrap();
    let user_dict = tempfile::tempdir().unwrap().path().join("user-words.txt");

    // Create a minimal dictionary in `dict_dir`.
    let en_dir = dict_dir.path().join("en_US");
    std::fs::create_dir_all(&en_dir).unwrap();
    std::fs::write(
        en_dir.join("cspell-ext.json"),
        r#"{
            "id": "en-us",
            "dictionaryDefinitions": [{ "name": "en_us", "path": "./en.txt" }],
            "languageSettings": [{ "languageId": "*", "dictionaries": ["en_us"] }]
        }"#,
    )
    .unwrap();
    std::fs::write(en_dir.join("en.txt"), "hello\nworld\nspelling\ncheck\n").unwrap();

    let root_uri = url::Url::from_directory_path(ws.path())
        .unwrap()
        .to_string();
    let file_uri = url::Url::from_file_path(ws.path().join("notes.md"))
        .unwrap()
        .to_string();

    let mut input_bytes = Vec::new();
    let send = |buf: &mut Vec<u8>, msg: Value| {
        write_lsp_message(buf, &msg).unwrap();
    };

    send(
        &mut input_bytes,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "rootUri": root_uri }
        }),
    );
    send(
        &mut input_bytes,
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
    );
    send(
        &mut input_bytes,
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": file_uri,
                    "languageId": "markdown",
                    "version": 1,
                    "text": "hello speling world"
                }
            }
        }),
    );
    send(
        &mut input_bytes,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/codeAction",
            "params": {
                "textDocument": { "uri": file_uri },
                "range": {
                    "start": { "line": 0, "character": 7 },
                    "end": { "line": 0, "character": 7 }
                },
                "context": { "diagnostics": [] }
            }
        }),
    );
    send(
        &mut input_bytes,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "workspace/executeCommand",
            "params": {
                "command": "vee-spell.addToProjectDictionary",
                "arguments": ["speling"]
            }
        }),
    );
    send(
        &mut input_bytes,
        json!({ "jsonrpc": "2.0", "id": 4, "method": "shutdown", "params": null }),
    );
    send(
        &mut input_bytes,
        json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    );

    let options = SpellOptions {
        dict_dirs: vec![dict_dir.path().to_path_buf()],
        ensure_installed: Vec::new(),
        min_word_length: 4,
        severity: SpellSeverity::Hint,
        user_dict_path: Some(user_dict),
    };

    let mut output_bytes = Vec::new();
    run_server_io(Cursor::new(input_bytes), &mut output_bytes, options).unwrap();

    // Parse all outgoing LSP messages.
    let mut reader = Cursor::new(output_bytes);
    let mut msgs = Vec::new();
    while let Some(m) = read_lsp_message(&mut reader).unwrap() {
        msgs.push(m);
    }

    // 1. Initialize response advertises codeActionProvider & executeCommandProvider.
    let init_resp = msgs
        .iter()
        .find(|m| m.get("id") == Some(&json!(1)))
        .unwrap();
    assert_eq!(
        init_resp.pointer("/result/capabilities/codeActionProvider"),
        Some(&json!(true))
    );

    // 2. First publishDiagnostics flags "speling" at col 6..13.
    let diag_notifs: Vec<&Value> = msgs
        .iter()
        .filter(|m| {
            m.get("method").and_then(Value::as_str) == Some("textDocument/publishDiagnostics")
        })
        .collect();
    assert!(
        diag_notifs.len() >= 2,
        "expected initial + post-command diagnostics"
    );
    let first_diags = diag_notifs[0]
        .pointer("/params/diagnostics")
        .and_then(Value::as_array)
        .unwrap();
    assert_eq!(first_diags.len(), 1);
    assert_eq!(
        first_diags[0].pointer("/range/start/character"),
        Some(&json!(6))
    );
    assert_eq!(
        first_diags[0].pointer("/range/end/character"),
        Some(&json!(13))
    );
    assert_eq!(first_diags[0].get("source"), Some(&json!("vee-spell")));

    // 3. Code actions offer "spelling" quickfix + add to user/project dictionary.
    let ca_resp = msgs
        .iter()
        .find(|m| m.get("id") == Some(&json!(2)))
        .unwrap();
    let actions = ca_resp
        .pointer("/result")
        .and_then(Value::as_array)
        .unwrap();
    assert!(
        actions
            .iter()
            .any(|a| a.get("title").and_then(Value::as_str)
                == Some("Change \"speling\" to \"spelling\"")),
        "expected spelling suggestion action, got: {actions:?}"
    );
    assert!(actions.iter().any(|a| {
        a.pointer("/command/command").and_then(Value::as_str)
            == Some("vee-spell.addToProjectDictionary")
    }));

    // 4. After executing addToProjectDictionary, cspell.json exists and diagnostics are cleared.
    let project_cfg = ws.path().join("cspell.json");
    assert!(project_cfg.is_file());
    let cfg_text = std::fs::read_to_string(project_cfg).unwrap();
    assert!(cfg_text.contains("speling"));

    let last_diags = diag_notifs
        .last()
        .unwrap()
        .pointer("/params/diagnostics")
        .and_then(Value::as_array)
        .unwrap();
    assert!(
        last_diags.is_empty(),
        "expected diagnostics cleared after adding word"
    );

    // Verify SpellEngine standalone check_text respects loaded dictionaries.
    let engine = SpellEngine::from_tries(
        vec![Trie::from_word_list("hello\nworld\n")],
        SpellOptions::default(),
    );
    assert!(engine.check_text("hello world", None).is_empty());
    assert_eq!(engine.check_text("hello wrold", None).len(), 1);
}

#[test]
fn spell_logger_writes_timestamped_lines_and_rotates() {
    let default_path = vee_spell::default_log_path().expect("default log path");
    assert!(default_path.ends_with(std::path::Path::new("vee").join("vee.log")));

    let dir = tempfile::tempdir().unwrap();
    let log_file = dir.path().join("nested").join("spell.log");
    vee_spell::log::append_log_with_limit(&log_file, "ERROR", "first failure\nsecond line", 64);

    let contents = std::fs::read_to_string(&log_file).unwrap();
    assert!(contents.contains("[ERROR] first failure"));
    assert!(contents.contains("[ERROR] second line"));
    assert!(contents.starts_with('[') && contents.contains("Z] [ERROR]"));

    // Next write exceeds 64-byte limit and rotates to `spell.log.old`.
    vee_spell::log::append_log_with_limit(&log_file, "INFO", "after rotation", 64);
    let rotated = dir.path().join("nested").join("spell.log.old");
    assert!(rotated.is_file());
    assert!(
        std::fs::read_to_string(&rotated)
            .unwrap()
            .contains("first failure")
    );
    assert!(
        std::fs::read_to_string(&log_file)
            .unwrap()
            .contains("[INFO] after rotation")
    );
}

#[test]
fn jsonc_comments_and_cspell_ext_active_sub_dictionaries() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("software-terms");
    std::fs::create_dir_all(pkg.join("dict")).unwrap();
    std::fs::write(
        pkg.join("cspell-ext.json"),
        r#"{
            // Line comment and URL inside string: "https://example.com"
            "id": "software-terms",
            /* Block comment */
            "dictionaryDefinitions": [
                { "name": "softwareTerms", "path": "./dict/softwareTerms.txt" },
                { "name": "networking-terms", "path": "./dict/networkingTerms.txt" },
            ],
            "dictionaries": [
                "softwareTerms",
                // "networking-terms" is intentionally not enabled by default
            ],
        }"#,
    )
    .unwrap();
    std::fs::write(
        pkg.join("dict/softwareTerms.txt"),
        "kubernetes\nterraform\n",
    )
    .unwrap();
    std::fs::write(pkg.join("dict/networkingTerms.txt"), "vxlan\nbgpsec\n").unwrap();

    let found = discover_installed_dictionaries(&[dir.path().to_path_buf()]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].entries.len(), 2);
    assert!(found[0].entries[0].default_enabled);
    assert!(!found[0].entries[1].default_enabled);

    // Without cspell.json opt-in, softwareTerms is active and networking-terms is not.
    let engine = SpellEngine::load(
        SpellOptions {
            dict_dirs: vec![dir.path().to_path_buf()],
            ..SpellOptions::default()
        },
        None,
    );
    assert_eq!(engine.check_text("kubernetes terraform", None).len(), 0);
    assert_eq!(engine.check_text("vxlan bgpsec", None).len(), 2);

    // With cspell.json opting into `networking-terms` and disabling `softwareTerms`:
    let ws = tempfile::tempdir().unwrap();
    std::fs::write(
        ws.path().join("cspell.json"),
        r#"{
            // Project override
            "dictionaries": ["networking-terms", "!softwareTerms"],
        }"#,
    )
    .unwrap();
    let engine_ws = SpellEngine::load(
        SpellOptions {
            dict_dirs: vec![dir.path().to_path_buf()],
            ..SpellOptions::default()
        },
        Some(ws.path().to_path_buf()),
    );
    assert_eq!(engine_ws.check_text("vxlan bgpsec", None).len(), 0);
    assert_eq!(engine_ws.check_text("kubernetes", None).len(), 1);
}

#[test]
fn whole_word_first_accepts_mixed_case_dictionary_terms() {
    let trie = Trie::from_word_list("PostgreSQL\nmacOS\ncSpell\nJavaScript\nhello\n");
    let engine = SpellEngine::from_tries(vec![trie], SpellOptions::default());

    let issues = engine.check_text("PostgreSQL macOS cSpell JavaScript hello", None);
    assert!(issues.is_empty(), "expected no issues, got: {issues:?}");

    let typo_issues = engine.check_text("helloBadword", None);
    assert_eq!(typo_issues.len(), 1);
    assert_eq!(typo_issues[0].word, "Badword");
}

#[test]
fn noise_filters_skip_uuids_hex_hashes_base64_random_repeated_and_acronyms() {
    let trie = Trie::from_word_list(
        "hello\nworld\ncolor\ntoken\ncommit\nlink\nunicode\nrand\nfiller\nplurals\nactual\n",
    );
    let engine = SpellEngine::from_tries(vec![trie], SpellOptions::default());

    let doc = "\
let id = \"550e8400-e29b-41d4-a716-446655440000\";
let color = \"#ff00aa\";
let commit = \"a1b2c3d4e5\";
let link = \"[abcdef0]\";
let unicode = \"U+1F600\";
let sha = \"sha256-aBcDeFgHiJkLmNoPqRsTuVwXyZ0123456789=\";
let b64 = \"SGVsbG8gd29ybGQgMTIzNDU2Nzg5MCBhYmNkZWZnaGlqa2xtbm9w\";
let rand = \"a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8s9T0u1V2\";
let filler = \"aaaa XXXXXX\";
let plurals = \"URLs UUIDs APIs HTTPs LSPs\";
let actual = \"speling\";
";
    let issues = engine.check_text(doc, Some("rust"));
    let flagged: Vec<&str> = issues.iter().map(|i| i.word.as_str()).collect();
    assert_eq!(flagged, vec!["speling"]);
}

#[test]
fn language_aware_ignores_for_markdown_and_html() {
    let trie = Trie::from_word_list("hello\nworld\nlink\ntext\n");
    let engine = SpellEngine::from_tries(vec![trie], SpellOptions::default());

    let md = "hello [link text](relative/typoo_path.md) [world][my_weird_ref] &nbsp; speling\n[my_weird_ref]: https://example.com/typoo\n";
    let md_issues = engine.check_text(md, Some("markdown"));
    let md_flagged: Vec<&str> = md_issues.iter().map(|i| i.word.as_str()).collect();
    assert_eq!(md_flagged, vec!["speling"]);

    let html = r#"<a href="/weird/typoo/path">hello</a> &mdash; speling"#;
    let html_issues = engine.check_text(html, Some("html"));
    let html_flagged: Vec<&str> = html_issues.iter().map(|i| i.word.as_str()).collect();
    assert_eq!(html_flagged, vec!["speling"]);
}

#[test]
fn inline_directives_apply_file_wide_and_never_flag_directive_keywords() {
    let trie = Trie::from_word_list("hello\nworld\n");
    let engine = SpellEngine::from_tries(vec![trie], SpellOptions::default());

    let doc = "\
let mycustomident = \"hello\";
let world = 1;
// cspell:ignore mycustomident
";
    let issues = engine.check_text(doc, Some("rust"));
    assert!(
        issues.is_empty(),
        "expected directive & file-wide ignored word to produce no issues, got: {issues:?}"
    );
}

#[test]
fn project_config_ignore_paths_regex_language_settings_and_problem_caps() {
    let ws = tempfile::tempdir().unwrap();
    let dict_dir = tempfile::tempdir().unwrap();
    let en_dir = dict_dir.path().join("en_US");
    std::fs::create_dir_all(&en_dir).unwrap();
    std::fs::write(
        en_dir.join("cspell-ext.json"),
        r#"{
            "id": "en-us",
            "dictionaryDefinitions": [{ "name": "en_us", "path": "./en.txt" }],
            "languageSettings": [{ "languageId": "*", "dictionaries": ["en_us"] }]
        }"#,
    )
    .unwrap();
    std::fs::write(en_dir.join("en.txt"), "hello\nworld\n").unwrap();

    std::fs::write(
        ws.path().join("cspell.json"),
        r#"{
            // JSONC project config
            "ignorePaths": ["dist/**", "*.generated.rs"],
            "patterns": [
                { "name": "JiraTicket", "pattern": "/\\bPROJ-\\d+\\b/g" }
            ],
            "ignoreRegExpList": ["JiraTicket", "/tk_[a-z0-9]+/gi"],
            "maxNumberOfProblems": 4,
            "maxDuplicateProblems": 2,
            "languageSettings": [
                { "languageId": "markdown", "minWordLength": 6 },
                { "languageId": "generated", "enabled": false }
            ]
        }"#,
    )
    .unwrap();

    let engine = SpellEngine::load(
        SpellOptions {
            dict_dirs: vec![dict_dir.path().to_path_buf()],
            ..SpellOptions::default()
        },
        Some(ws.path().to_path_buf()),
    );

    // 1. Default lockfiles & minified files are skipped automatically.
    assert!(
        engine
            .check_document("speling typooo", None, Some(&ws.path().join("Cargo.lock")))
            .is_empty()
    );
    assert!(
        engine
            .check_document(
                "speling typooo",
                None,
                Some(&ws.path().join("bundle.min.js"))
            )
            .is_empty()
    );

    // 2. `ignorePaths` skips matching workspace paths.
    assert!(
        engine
            .check_document(
                "speling typooo",
                Some("javascript"),
                Some(&ws.path().join("dist/out.js"))
            )
            .is_empty()
    );
    assert!(
        engine
            .check_document(
                "speling typooo",
                Some("rust"),
                Some(&ws.path().join("src/schema.generated.rs"))
            )
            .is_empty()
    );

    // 3. `ignoreRegExpList` and named `patterns` are honored.
    let regex_issues = engine.check_document(
        "hello PROJ-1234 tk_xyz123 speling",
        Some("rust"),
        Some(&ws.path().join("src/main.rs")),
    );
    assert_eq!(regex_issues.len(), 1);
    assert_eq!(regex_issues[0].word, "speling");

    // 4. `languageSettings` overrides `minWordLength` and `enabled`.
    let md_issues = engine.check_document("abcd abcde abcdefg", Some("markdown"), None);
    assert_eq!(md_issues.len(), 1);
    assert_eq!(md_issues[0].word, "abcdefg");
    assert!(
        engine
            .check_document("speling typooo", Some("generated"), None)
            .is_empty()
    );

    // 5. `maxDuplicateProblems = 2` and `maxNumberOfProblems = 4`.
    let capped = engine.check_document(
        "typa typa typa typb typb typb typc typd type",
        Some("rust"),
        None,
    );
    assert_eq!(capped.len(), 4);
    assert_eq!(capped.iter().filter(|i| i.word == "typa").count(), 2);
    assert_eq!(capped.iter().filter(|i| i.word == "typb").count(), 2);
}

#[test]
fn software_terms_parses_jsonc_cspell_ext() {
    // Always verify JSONC cspell-ext.json discovery with default vs opt-in dictionaries.
    let dir = tempfile::tempdir().unwrap();
    let sw_dir = dir.path().join("software-terms");
    std::fs::create_dir_all(&sw_dir).unwrap();
    std::fs::write(
        sw_dir.join("cspell-ext.json"),
        r#"{
    // JSONC comment in cspell-ext.json
    "id": "software-terms",
    "dictionaries": ["softwareTerms"],
    "dictionaryDefinitions": [
        { "name": "softwareTerms", "path": "./dict/softwareTerms.txt", },
        { "name": "networking-terms", "path": "./dict/networkingTerms.txt", },
    ],
}"#,
    )
    .unwrap();
    std::fs::create_dir_all(sw_dir.join("dict")).unwrap();
    std::fs::write(sw_dir.join("dict/softwareTerms.txt"), "kubernetes\n").unwrap();
    std::fs::write(sw_dir.join("dict/networkingTerms.txt"), "multicast\n").unwrap();

    let found = discover_installed_dictionaries(&[dir.path().to_path_buf()]);
    let sw = found
        .iter()
        .find(|d| d.name == "software-terms")
        .expect("should discover software-terms with JSONC cspell-ext.json");
    assert!(
        sw.entries
            .iter()
            .any(|e| e.name == "softwareTerms" && e.default_enabled),
        "softwareTerms should be default_enabled"
    );
    assert!(
        sw.entries
            .iter()
            .any(|e| e.name == "networking-terms" && !e.default_enabled),
        "networking-terms should not be default_enabled"
    );

    // Also validate the real installed software-terms dictionary in vee's data dir if present.
    if let Some(dict_dir) = default_dict_install_dir() {
        let installed = discover_installed_dictionaries(&[dict_dir]);
        if let Some(real_sw) = installed.iter().find(|d| d.name == "software-terms") {
            assert!(
                real_sw
                    .entries
                    .iter()
                    .any(|e| e.name == "softwareTerms" && e.default_enabled),
                "installed softwareTerms should be default_enabled"
            );
        }
    }
}

#[test]
fn spell_completion_prefix_and_typo_fallback_and_lsp_protocol() {
    let dict_dir = tempfile::tempdir().unwrap();
    let en_dir = dict_dir.path().join("en_US");
    std::fs::create_dir_all(&en_dir).unwrap();
    std::fs::write(
        en_dir.join("cspell-ext.json"),
        r#"{
            "id": "en-us",
            "dictionaryDefinitions": [{ "name": "en_us", "path": "./en.txt" }],
            "languageSettings": [{ "languageId": "*", "dictionaries": ["en_us"] }]
        }"#,
    )
    .unwrap();
    std::fs::write(
        en_dir.join("en.txt"),
        "spell\nspelling\nspelled\nspeller\nspellcheck\nhello\n",
    )
    .unwrap();

    let engine = SpellEngine::load(
        SpellOptions {
            dict_dirs: vec![dict_dir.path().to_path_buf()],
            ..SpellOptions::default()
        },
        None,
    );

    // 1. Prefix completion returns shortest matches first, capped at limit.
    let prefix = engine.complete("spel", None, 3);
    assert_eq!(prefix.len(), 3);
    assert_eq!(prefix[0], "spell");
    assert!(prefix.contains(&"spelled".to_string()) || prefix.contains(&"speller".to_string()));

    // 2. Typo fallback returns spelling suggestion when prefix has no direct trie children.
    let typo = engine.complete("speling", None, 5);
    assert!(
        typo.contains(&"spelling".to_string()),
        "expected 'spelling' in typo completions: {typo:?}"
    );

    // 3. End-to-end LSP `textDocument/completion`.
    let ws = tempfile::tempdir().unwrap();
    let root_uri = url::Url::from_directory_path(ws.path())
        .unwrap()
        .to_string();
    let file_uri = url::Url::from_file_path(ws.path().join("notes.md"))
        .unwrap()
        .to_string();

    let mut input_bytes = Vec::new();
    let send = |buf: &mut Vec<u8>, msg: Value| {
        write_lsp_message(buf, &msg).unwrap();
    };
    send(
        &mut input_bytes,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "rootUri": root_uri } }),
    );
    send(
        &mut input_bytes,
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": file_uri,
                    "languageId": "markdown",
                    "version": 1,
                    "text": "hello spel"
                }
            }
        }),
    );
    send(
        &mut input_bytes,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/completion",
            "params": {
                "textDocument": { "uri": file_uri },
                "position": { "line": 0, "character": 10 }
            }
        }),
    );
    send(
        &mut input_bytes,
        json!({ "jsonrpc": "2.0", "id": 3, "method": "shutdown", "params": null }),
    );
    send(
        &mut input_bytes,
        json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    );

    let mut output_bytes = Vec::new();
    run_server_io(
        Cursor::new(input_bytes),
        &mut output_bytes,
        SpellOptions {
            dict_dirs: vec![dict_dir.path().to_path_buf()],
            ..SpellOptions::default()
        },
    )
    .unwrap();

    let mut reader = Cursor::new(output_bytes);
    let mut msgs = Vec::new();
    while let Some(m) = read_lsp_message(&mut reader).unwrap() {
        msgs.push(m);
    }

    let init_resp = msgs
        .iter()
        .find(|m| m.get("id") == Some(&json!(1)))
        .unwrap();
    assert!(
        init_resp
            .pointer("/result/capabilities/completionProvider")
            .is_some()
    );

    let comp_resp = msgs
        .iter()
        .find(|m| m.get("id") == Some(&json!(2)))
        .unwrap();
    let labels: Vec<&str> = comp_resp
        .pointer("/result")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .filter_map(|i| i.get("label").and_then(Value::as_str))
        .collect();
    assert!(labels.contains(&"spell"));
    assert!(labels.contains(&"spelling"));
}

#[test]
fn missing_starter_dictionaries_detects_empty_partial_and_complete_sets() {
    let dir = tempfile::tempdir().unwrap();
    let dirs = vec![dir.path().to_path_buf()];

    // Empty dir -> all 4 starter-pack dictionaries are missing.
    assert_eq!(
        vee_spell::missing_starter_dictionaries(&dirs),
        vec!["en_US", "software-terms", "companies", "filetypes"]
    );

    // Install `en_US` and `dict-software-terms` (Mason layout) -> only 2 remain.
    for (folder, file) in [("en_US", "en.txt"), ("dict-software-terms", "sw.txt")] {
        let d = dir.path().join(folder);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(file), "hello\n").unwrap();
    }
    assert_eq!(
        vee_spell::missing_starter_dictionaries(&dirs),
        vec!["companies", "filetypes"]
    );

    // Install remaining two -> none missing.
    for (folder, file) in [("companies", "c.txt"), ("filetypes", "f.txt")] {
        let d = dir.path().join(folder);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(file), "hello\n").unwrap();
    }
    assert!(vee_spell::missing_starter_dictionaries(&dirs).is_empty());
}

#[test]
fn missing_dictionaries_handles_custom_lists_default_bundle_and_deduplication() {
    let dir = tempfile::tempdir().unwrap();
    let dirs = vec![dir.path().to_path_buf()];

    // Install `dict-rust` (Mason layout) and `en_US` (vee layout).
    for (folder, file) in [("dict-rust", "rust.txt"), ("en_US", "en.txt")] {
        let d = dir.path().join(folder);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(file), "word\n").unwrap();
    }

    let desired = vec![
        "default", "en_us", "rust", " golang ", "", "python", "golang",
    ];
    assert_eq!(
        vee_spell::missing_dictionaries(&desired, &dirs),
        vec![
            "software-terms".to_string(),
            "companies".to_string(),
            "filetypes".to_string(),
            "golang".to_string(),
            "python".to_string(),
        ]
    );
}

#[test]
fn spell_engine_uses_installed_dictionaries_not_listed_in_languages() {
    let dir = tempfile::tempdir().unwrap();
    let rust_dir = dir.path().join("rust");
    std::fs::create_dir_all(&rust_dir).unwrap();
    std::fs::write(rust_dir.join("rust.txt"), "borrowchecker\n").unwrap();

    let python_dir = dir.path().join("python");
    std::fs::create_dir_all(&python_dir).unwrap();
    std::fs::write(python_dir.join("python.txt"), "pycache\n").unwrap();

    // `ensure_installed` only lists `rust`, yet `python` is installed in `dict_dirs` and must still be loaded & used.
    let engine = SpellEngine::load(
        SpellOptions {
            dict_dirs: vec![dir.path().to_path_buf()],
            ensure_installed: vec!["rust".into()],
            min_word_length: 4,
            severity: SpellSeverity::Hint,
            user_dict_path: None,
        },
        None,
    );

    let loaded = engine.loaded_dictionary_names();
    assert!(loaded.contains(&"rust".to_string()));
    assert!(
        loaded.contains(&"python".to_string()),
        "installed dictionary not listed in `ensure_installed` must still be loaded"
    );
    assert!(
        engine.check_text("borrowchecker pycache", None).is_empty(),
        "words from unlisted installed dictionaries must be accepted"
    );
}

#[test]
#[ignore = "requires network access to raw.githubusercontent.com"]
fn live_install_filetypes_and_sql_from_github() {
    let dir = tempfile::tempdir().unwrap();

    let filetypes = vee_spell::install_dictionary(
        "filetypes",
        dir.path(),
        vee_spell::DEFAULT_DICTS_REPO,
        vee_spell::DEFAULT_DICTS_BRANCH,
        |_| {},
    )
    .expect("filetypes should install via cspell-tools.config.yaml src/ fallback");
    assert_eq!(filetypes.files.len(), 1);
    let ft_trie = Trie::load_from_path(&filetypes.files[0]).unwrap();
    assert_eq!(ft_trie.lookup("bash"), LookupResult::Valid);
    assert_eq!(ft_trie.lookup("astro"), LookupResult::Valid);

    let sql = vee_spell::install_dictionary(
        "sql",
        dir.path(),
        vee_spell::DEFAULT_DICTS_REPO,
        vee_spell::DEFAULT_DICTS_BRANCH,
        |_| {},
    )
    .expect("sql should install and concatenate all src/ word lists");
    assert_eq!(sql.files.len(), 1);
    let sql_trie = Trie::load_from_path(&sql.files[0]).unwrap();
    assert_eq!(sql_trie.lookup("select"), LookupResult::Valid);
    assert_eq!(sql_trie.lookup("dba"), LookupResult::Valid);
}

#[test]
fn lsp_code_action_quickfix_spell_suggests_even_for_correct_words() {
    let ws = tempfile::tempdir().unwrap();
    let dict_dir = tempfile::tempdir().unwrap();
    let en_dir = dict_dir.path().join("en_US");
    std::fs::create_dir_all(&en_dir).unwrap();
    std::fs::write(
        en_dir.join("en.txt"),
        "hello\ncello\nhells\nhalo\nworld\nwords\n",
    )
    .unwrap();

    let root_uri = url::Url::from_directory_path(ws.path())
        .unwrap()
        .to_string();
    let file_uri = url::Url::from_file_path(ws.path().join("notes.md"))
        .unwrap()
        .to_string();

    let mut input_bytes = Vec::new();
    let send = |buf: &mut Vec<u8>, msg: Value| {
        write_lsp_message(buf, &msg).unwrap();
    };

    send(
        &mut input_bytes,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "rootUri": root_uri }
        }),
    );
    send(
        &mut input_bytes,
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
    );
    send(
        &mut input_bytes,
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": file_uri,
                    "languageId": "markdown",
                    "version": 1,
                    "text": "hello world"
                }
            }
        }),
    );
    // Request normal code actions (no `only`) on valid word "hello" -> should be empty.
    send(
        &mut input_bytes,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/codeAction",
            "params": {
                "textDocument": { "uri": file_uri },
                "range": {
                    "start": { "line": 0, "character": 1 },
                    "end": { "line": 0, "character": 1 }
                },
                "context": { "diagnostics": [] }
            }
        }),
    );
    // Request explicit `quickfix.spell` (`z=`) on valid word "hello" -> must return suggestions!
    send(
        &mut input_bytes,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/codeAction",
            "params": {
                "textDocument": { "uri": file_uri },
                "range": {
                    "start": { "line": 0, "character": 1 },
                    "end": { "line": 0, "character": 1 }
                },
                "context": {
                    "diagnostics": [],
                    "only": [vee_spell::CODE_ACTION_KIND_SPELL]
                }
            }
        }),
    );
    // Request unrelated `refactor.extract` -> must be empty.
    send(
        &mut input_bytes,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "textDocument/codeAction",
            "params": {
                "textDocument": { "uri": file_uri },
                "range": {
                    "start": { "line": 0, "character": 1 },
                    "end": { "line": 0, "character": 1 }
                },
                "context": {
                    "diagnostics": [],
                    "only": ["refactor.extract"]
                }
            }
        }),
    );
    send(
        &mut input_bytes,
        json!({ "jsonrpc": "2.0", "id": 5, "method": "shutdown", "params": null }),
    );
    send(
        &mut input_bytes,
        json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    );

    let options = SpellOptions {
        dict_dirs: vec![dict_dir.path().to_path_buf()],
        ensure_installed: Vec::new(),
        min_word_length: 4,
        severity: SpellSeverity::Hint,
        user_dict_path: None,
    };

    let mut output_bytes = Vec::new();
    run_server_io(Cursor::new(input_bytes), &mut output_bytes, options).unwrap();

    let mut reader = Cursor::new(output_bytes);
    let mut msgs = Vec::new();
    while let Some(m) = read_lsp_message(&mut reader).unwrap() {
        msgs.push(m);
    }

    // Normal codeAction on valid word returns empty.
    let resp_normal = msgs
        .iter()
        .find(|m| m.get("id") == Some(&json!(2)))
        .unwrap();
    assert_eq!(
        resp_normal["result"].as_array().unwrap().len(),
        0,
        "regular codeAction must not spam suggestions on valid words"
    );

    // Explicit `quickfix.spell` on valid word returns replacement suggestions (without add-to-dict).
    let resp_spell = msgs
        .iter()
        .find(|m| m.get("id") == Some(&json!(3)))
        .unwrap();
    let actions = resp_spell["result"].as_array().unwrap();
    let titles: Vec<&str> = actions
        .iter()
        .filter_map(|a| a.get("title").and_then(Value::as_str))
        .collect();
    assert!(
        titles.iter().any(|t| t.contains("cello")),
        "expected 'cello' suggestion for valid word 'hello', got: {titles:?}"
    );
    assert!(
        titles.iter().any(|t| t.contains("hells")),
        "expected 'hells' suggestion for valid word 'hello', got: {titles:?}"
    );
    assert!(
        !titles.iter().any(|t| t.contains("Add \"hello\"")),
        "already-valid word should not offer Add-to-dictionary action: {titles:?}"
    );

    // Unrelated kind returns empty.
    let resp_extract = msgs
        .iter()
        .find(|m| m.get("id") == Some(&json!(4)))
        .unwrap();
    assert_eq!(resp_extract["result"].as_array().unwrap().len(), 0);
}

#[test]
fn word_at_position_handles_plain_and_camelcase_words() {
    let (full, sub) = vee_spell::word_at_position("hello world", 0, 1).unwrap();
    assert_eq!(full.word, "hello");
    assert_eq!((full.start_col, full.end_col), (0, 5));
    assert!(sub.is_none());

    // CamelCase subword selection
    let (full2, sub2) = vee_spell::word_at_position("helloWorld", 0, 6).unwrap();
    assert_eq!(full2.word, "helloWorld");
    let sub2 = sub2.expect("expected camelCase subword");
    assert_eq!(sub2.word, "World");
    assert_eq!((sub2.start_col, sub2.end_col), (5, 10));

    // Whitespace returns None
    assert!(vee_spell::word_at_position("hello world", 0, 5).is_none());
}

#[test]
fn discovers_and_parses_all_cspell_config_flavours() {
    // Test YAML, YML, JSON, JSONC, TOML, dot-variants, `.vscode/`, `.config/`, and `package.json`.
    let cases: &[(&str, &str)] = &[
        (".cspell.yaml", "version: \"0.2\"\nwords:\n  - yamlword\n"),
        ("cspell.yml", "version: \"0.2\"\nwords:\n  - ymlword\n"),
        (".cspell.config.yaml", "words:\n  - dotcfgyaml\n"),
        ("cspell.config.yml", "words:\n  - cfgyml\n"),
        (
            ".cspell.jsonc",
            "// comment\n{ \"words\": [\"jsoncword\",] }\n",
        ),
        (".cspell.config.json", "{ \"words\": [\"dotcfgjson\"] }\n"),
        (
            "cspell.config.toml",
            "version = \"0.2\"\nwords = [\"tomlword\"]\n",
        ),
        (".cspell.config.toml", "words = [\"dottomlword\"]\n"),
        (".vscode/cspell.json", "{ \"words\": [\"vscodeword\"] }\n"),
        (".config/cspell.yaml", "words:\n  - dotconfigyaml\n"),
        (
            ".config/.cspell.config.jsonc",
            "/* block */ { \"words\": [\"dotconfigjsonc\"] }\n",
        ),
        (
            "package.json",
            "{ \"name\": \"demo\", \"cspell\": { \"words\": [\"pkgjsonword\"] } }\n",
        ),
    ];

    for (rel_path, contents) in cases {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(rel_path);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&file, contents).unwrap();

        let cfg = CspellProjectConfig::discover(dir.path());
        assert_eq!(
            cfg.path.as_deref(),
            Some(file.as_path()),
            "failed to discover config flavour {rel_path}"
        );
        assert_eq!(
            cfg.words.len(),
            1,
            "failed to parse words from config flavour {rel_path}"
        );
    }

    // `package.json` WITHOUT a `"cspell"` key must be skipped so `.cspell.yaml` is discovered.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("package.json"),
        r#"{ "name": "no-cspell-here", "version": "1.0.0" }"#,
    )
    .unwrap();
    std::fs::write(
        dir.path().join(".cspell.yaml"),
        "version: \"0.2\"\nwords:\n  - fallbackyaml\n",
    )
    .unwrap();
    let cfg = CspellProjectConfig::discover(dir.path());
    assert_eq!(
        cfg.path.as_deref(),
        Some(dir.path().join(".cspell.yaml").as_path())
    );
    assert!(cfg.words.contains("fallbackyaml"));
}

#[test]
fn add_word_to_project_config_preserves_native_format() {
    // 1. YAML
    let dir_yaml = tempfile::tempdir().unwrap();
    let yaml_path = dir_yaml.path().join(".cspell.yaml");
    std::fs::write(&yaml_path, "version: \"0.2\"\nwords:\n  - alpha\n").unwrap();
    add_word_to_project_config(Some(&yaml_path), dir_yaml.path(), "beta").unwrap();
    add_word_to_project_config(Some(&yaml_path), dir_yaml.path(), "BETA").unwrap(); // dedup
    let loaded_yaml = CspellProjectConfig::load_from_file(&yaml_path).unwrap();
    assert!(loaded_yaml.words.contains("alpha"));
    assert!(loaded_yaml.words.contains("beta"));
    assert_eq!(loaded_yaml.words.len(), 2);

    // 2. TOML
    let dir_toml = tempfile::tempdir().unwrap();
    let toml_path = dir_toml.path().join("cspell.config.toml");
    std::fs::write(&toml_path, "version = \"0.2\"\nwords = [\"alpha\"]\n").unwrap();
    add_word_to_project_config(Some(&toml_path), dir_toml.path(), "gamma").unwrap();
    let loaded_toml = CspellProjectConfig::load_from_file(&toml_path).unwrap();
    assert!(loaded_toml.words.contains("alpha"));
    assert!(loaded_toml.words.contains("gamma"));

    // 3. package.json (must preserve unrelated keys!)
    let dir_pkg = tempfile::tempdir().unwrap();
    let pkg_path = dir_pkg.path().join("package.json");
    std::fs::write(
        &pkg_path,
        r#"{ "name": "my-app", "version": "1.2.3", "cspell": { "words": ["alpha"] } }"#,
    )
    .unwrap();
    add_word_to_project_config(Some(&pkg_path), dir_pkg.path(), "delta").unwrap();
    let pkg_raw: Value =
        serde_json::from_str(&std::fs::read_to_string(&pkg_path).unwrap()).unwrap();
    assert_eq!(pkg_raw["name"], "my-app");
    assert_eq!(pkg_raw["version"], "1.2.3");
    let loaded_pkg = CspellProjectConfig::load_from_file(&pkg_path).unwrap();
    assert!(loaded_pkg.words.contains("alpha"));
    assert!(loaded_pkg.words.contains("delta"));
}

#[test]
fn project_dictionary_definitions_add_words_true_and_lsp_code_action() {
    let ws = tempfile::tempdir().unwrap();
    let dict_dir = tempfile::tempdir().unwrap();

    // Base English dictionary.
    let en_dir = dict_dir.path().join("en_US");
    std::fs::create_dir_all(&en_dir).unwrap();
    std::fs::write(en_dir.join("en.txt"), "hello\nworld\n").unwrap();

    // Project custom dictionaries configured in `.cspell.yaml`:
    // - `project-words`: `addWords: true` (writable, preserves comments)
    // - `readonly-terms`: `addWords: false`, `noSuggest: true` (valid for checking, not writable/suggested)
    let cspell_dir = ws.path().join(".cspell");
    std::fs::create_dir_all(&cspell_dir).unwrap();
    let project_dict_file = cspell_dir.join("project-words.txt");
    std::fs::write(&project_dict_file, "# Domain terms\npreexisting\n").unwrap();
    std::fs::write(cspell_dir.join("readonly.txt"), "secretterm\n").unwrap();

    std::fs::write(
        ws.path().join(".cspell.yaml"),
        r#"version: "0.2"
dictionaries:
  - project-words
  - readonly-terms
dictionaryDefinitions:
  - name: project-words
    path: ./.cspell/project-words.txt
    addWords: true
  - name: readonly-terms
    path: ./.cspell/readonly.txt
    addWords: false
    noSuggest: true
"#,
    )
    .unwrap();

    let root_uri = url::Url::from_directory_path(ws.path())
        .unwrap()
        .to_string();
    let file_uri = url::Url::from_file_path(ws.path().join("notes.md"))
        .unwrap()
        .to_string();

    let mut input_bytes = Vec::new();
    let send = |buf: &mut Vec<u8>, msg: Value| {
        write_lsp_message(buf, &msg).unwrap();
    };

    send(
        &mut input_bytes,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "rootUri": root_uri }
        }),
    );
    send(
        &mut input_bytes,
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
    );
    // `preexisting` and `secretterm` come from project dictionaryDefinitions; `quuxterm` is unknown.
    send(
        &mut input_bytes,
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": file_uri,
                    "languageId": "markdown",
                    "version": 1,
                    "text": "hello preexisting secretterm quuxterm"
                }
            }
        }),
    );
    // Request code actions on `quuxterm` (col 29..37).
    send(
        &mut input_bytes,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/codeAction",
            "params": {
                "textDocument": { "uri": file_uri },
                "range": {
                    "start": { "line": 0, "character": 30 },
                    "end": { "line": 0, "character": 30 }
                },
                "context": { "diagnostics": [] }
            }
        }),
    );
    // Execute `vee-spell.addToDictionary` targeting `project-words`.
    send(
        &mut input_bytes,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "workspace/executeCommand",
            "params": {
                "command": vee_spell::CMD_ADD_TO_DICTIONARY,
                "arguments": ["quuxterm", "project-words"]
            }
        }),
    );
    send(
        &mut input_bytes,
        json!({ "jsonrpc": "2.0", "id": 4, "method": "shutdown", "params": null }),
    );
    send(
        &mut input_bytes,
        json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    );

    let options = SpellOptions {
        dict_dirs: vec![dict_dir.path().to_path_buf()],
        ensure_installed: Vec::new(),
        min_word_length: 4,
        severity: SpellSeverity::Hint,
        user_dict_path: None,
    };

    let mut output_bytes = Vec::new();
    run_server_io(Cursor::new(input_bytes), &mut output_bytes, options).unwrap();

    let mut reader = Cursor::new(output_bytes);
    let mut msgs = Vec::new();
    while let Some(m) = read_lsp_message(&mut reader).unwrap() {
        msgs.push(m);
    }

    // 1. Initial diagnostics flag ONLY `quuxterm` (`preexisting` & `secretterm` are valid!).
    let diag_notifs: Vec<&Value> = msgs
        .iter()
        .filter(|m| {
            m.get("method").and_then(Value::as_str) == Some("textDocument/publishDiagnostics")
        })
        .collect();
    assert!(diag_notifs.len() >= 2);
    let initial_diags = diag_notifs[0]["params"]["diagnostics"].as_array().unwrap();
    assert_eq!(initial_diags.len(), 1);
    assert!(
        initial_diags[0]["message"]
            .as_str()
            .unwrap()
            .contains("quuxterm")
    );

    // 2. Code actions offer `project-words` (addWords: true), user dict, and `.cspell.yaml`,
    //    and do NOT offer `readonly-terms` (addWords: false).
    let ca_resp = msgs
        .iter()
        .find(|m| m.get("id") == Some(&json!(2)))
        .unwrap();
    let actions = ca_resp["result"].as_array().unwrap();
    let titles: Vec<&str> = actions
        .iter()
        .filter_map(|a| a.get("title").and_then(Value::as_str))
        .collect();
    assert!(
        titles.contains(&"Add \"quuxterm\" to dictionary \"project-words\""),
        "expected addWords: true dictionary code action, got: {titles:?}"
    );
    assert!(
        !titles.iter().any(|t| t.contains("readonly-terms")),
        "addWords: false dictionary must not be offered as writable: {titles:?}"
    );
    assert!(
        titles.contains(&"Add \"quuxterm\" to project .cspell.yaml"),
        "expected actual YAML config filename in action title, got: {titles:?}"
    );

    // 3. After executing `vee-spell.addToDictionary`, `project-words.txt` contains `quuxterm`
    //    while preserving comments, and diagnostics are cleared!
    let updated_dict = std::fs::read_to_string(&project_dict_file).unwrap();
    assert_eq!(updated_dict, "# Domain terms\npreexisting\nquuxterm\n");
    let final_diags = diag_notifs.last().unwrap()["params"]["diagnostics"]
        .as_array()
        .unwrap();
    assert!(
        final_diags.is_empty(),
        "expected diagnostics to clear after adding to project-words"
    );

    // 4. Verify `noSuggest: true` dictionary is accepted for lookup but excluded from suggestions.
    let engine = SpellEngine::load(
        SpellOptions {
            dict_dirs: vec![dict_dir.path().to_path_buf()],
            ..SpellOptions::default()
        },
        Some(ws.path().to_path_buf()),
    );
    assert_eq!(engine.check_word("secretterm", None), LookupResult::Valid);
    assert!(
        !engine
            .suggest("secretter", None, 10)
            .iter()
            .any(|s| s == "secretterm"),
        "noSuggest: true dictionary words must not appear in suggestions"
    );
}

#[test]
fn camelcase_with_all_short_subwords_does_not_false_positive() {
    let trie = Trie::from_word_list("const\nfunction\nreturn\nclick\nonward\n");
    let engine = SpellEngine::from_tries(vec![trie], SpellOptions::default());

    let ts = "const toDo = spyOn(apiKey, useRef, getId, isDOM, XMLId);\n\
              const ok = onClick + spyOnward;\n\
              const bad = spyOnwrd + baddword;\n";
    let issues = engine.check_text(ts, Some("typescript"));
    let words: Vec<&str> = issues.iter().map(|i| i.word.as_str()).collect();
    assert_eq!(
        words,
        vec!["Onwrd", "baddword"],
        "short-part camelCase identifiers like toDo and spyOn must not be flagged"
    );

    // Explicit flagWords on a short-part camelCase identifier still flags it.
    let mut engine_flagged = SpellEngine::from_tries(
        vec![Trie::from_word_list("const\n")],
        SpellOptions::default(),
    );
    engine_flagged
        .project_config
        .flag_words
        .insert("todo".into());
    let flagged = engine_flagged.check_text("const toDo = spyOn;", Some("typescript"));
    assert_eq!(flagged.len(), 1);
    assert_eq!(flagged[0].word, "toDo");
    assert!(flagged[0].is_forbidden);
}

#[test]
fn cspell_import_inherits_words_ignores_paths_regexes_and_handles_cycles() {
    let ws = tempfile::tempdir().unwrap();
    let dict_dir = tempfile::tempdir().unwrap();
    let en_dir = dict_dir.path().join("en_US");
    std::fs::create_dir_all(&en_dir).unwrap();
    std::fs::write(en_dir.join("en.txt"), "hello\nworld\nconst\n").unwrap();

    // Monorepo root `.cspell.json`.
    std::fs::write(
        ws.path().join(".cspell.json"),
        r#"{
            "version": "0.2",
            "minWordLength": 4,
            "words": ["testrail", "testids", "rootword"],
            "userWords": ["userword"],
            "ignoreWords": ["rootignored"],
            "flagWords": ["badterm"],
            "ignorePaths": ["dist/**", "!dist/kept.ts"],
            "ignoreRegExpList": ["/TOK_[0-9]+/"]
        }"#,
    )
    .unwrap();

    // Nested package directory importing both root `.cspell.json` and a sibling YAML config.
    let pkg_dir = ws.path().join("libs/automation");
    std::fs::create_dir_all(pkg_dir.join("src/generated")).unwrap();
    std::fs::create_dir_all(ws.path().join("dist")).unwrap();

    std::fs::write(
        pkg_dir.join("shared.yaml"),
        "version: \"0.2\"\nwords:\n  - sharedword\nignoreWords:\n  - badterm\n",
    )
    .unwrap();
    std::fs::write(
        pkg_dir.join(".cspell.json"),
        r#"{
            "version": "0.2",
            "import": ["../../.cspell.json", "./shared.yaml"],
            "minWordLength": 5,
            "ignorePaths": ["src/generated"],
            "words": ["localword"]
        }"#,
    )
    .unwrap();

    let engine = SpellEngine::load(
        SpellOptions {
            dict_dirs: vec![dict_dir.path().to_path_buf()],
            ..SpellOptions::default()
        },
        Some(pkg_dir.clone()),
    );

    // Primary path stays the local config (for `addToProjectDictionary`), while source_paths tracks all 3.
    assert_eq!(
        engine.project_config.path.as_deref(),
        Some(pkg_dir.join(".cspell.json").as_path())
    );
    assert_eq!(engine.project_config.source_paths.len(), 3);

    // Words from root, userWords, shared.yaml, local, ignoreWords, and regex are all accepted.
    // `badterm` is in root `flagWords` AND `shared.yaml` `ignoreWords`: `ignoreWords` wins!
    let issues = engine.check_document(
        "const testrail testids rootword userword sharedword localword rootignored badterm TOK_999",
        Some("typescript"),
        Some(&pkg_dir.join("src/annotations.ts")),
    );
    assert!(
        issues.is_empty(),
        "expected inherited + ignored words to pass, got: {issues:?}"
    );

    // `ignoreWords` must NOT appear in completion suggestions, while `words` DO appear.
    let comp_ignored = engine.complete("rootign", Some("typescript"), 5);
    assert!(
        !comp_ignored.iter().any(|w| w == "rootignored"),
        "ignoreWords must not be suggested in completions: {comp_ignored:?}"
    );
    let comp_word = engine.complete("testra", Some("typescript"), 5);
    assert!(
        comp_word.iter().any(|w| w == "testrail"),
        "inherited words must appear in completions: {comp_word:?}"
    );

    // Child scalar override `minWordLength: 5` overrides root's `4`.
    let len_issues = engine.check_document(
        "xyzw xyzwa",
        Some("typescript"),
        Some(&pkg_dir.join("src/annotations.ts")),
    );
    assert_eq!(len_issues.len(), 1);
    assert_eq!(len_issues[0].word, "xyzwa");

    // Anchored `ignorePaths`: package-local `src/generated` and root `dist/**` with `!dist/kept.ts`.
    assert!(
        engine
            .check_document(
                "unknownword",
                Some("typescript"),
                Some(&pkg_dir.join("src/generated/client.ts")),
            )
            .is_empty()
    );
    assert!(
        engine
            .check_document(
                "unknownword",
                Some("typescript"),
                Some(&ws.path().join("dist/bundle.ts")),
            )
            .is_empty()
    );
    assert_eq!(
        engine
            .check_document(
                "unknownword",
                Some("typescript"),
                Some(&ws.path().join("dist/kept.ts")),
            )
            .len(),
        1,
        "negated `!dist/kept.ts` must re-include the file"
    );

    // Circular imports must terminate cleanly without infinite recursion.
    let cyc = tempfile::tempdir().unwrap();
    std::fs::write(
        cyc.path().join("a.json"),
        r#"{ "import": "./b.json", "words": ["alphacyc"] }"#,
    )
    .unwrap();
    std::fs::write(
        cyc.path().join("b.json"),
        r#"{ "import": "./a.json", "words": ["betacyc"] }"#,
    )
    .unwrap();
    let cyc_cfg = CspellProjectConfig::load_from_file(&cyc.path().join("a.json")).unwrap();
    assert!(cyc_cfg.words.contains("alphacyc"));
    assert!(cyc_cfg.words.contains("betacyc"));
}

#[test]
fn compound_non_alphabetic_words_and_inline_directives() {
    let ws = tempfile::tempdir().unwrap();
    let dict_dir = tempfile::tempdir().unwrap();
    let en_dir = dict_dir.path().join("en_US");
    std::fs::create_dir_all(&en_dir).unwrap();
    std::fs::write(
        en_dir.join("en.txt"),
        "hello\nworld\nconst\nobj\ncfg\ngenerate\n",
    )
    .unwrap();

    std::fs::write(
        ws.path().join(".cspell.json"),
        r#"{
            "version": "0.2",
            "words": [
                "bellsouth.net",
                "uuidv4",
                "b25lyw1ledpmbg93zxix",
                "amex-au",
                "dd't'kk"
            ],
            "flagWords": ["foo-bar"]
        }"#,
    )
    .unwrap();

    let engine = SpellEngine::load(
        SpellOptions {
            dict_dirs: vec![dict_dir.path().to_path_buf()],
            ..SpellOptions::default()
        },
        Some(ws.path().to_path_buf()),
    );

    let doc = "\
// cspell:ignore-words custom.host token99x
// cspell:words extraident
const a = \"bellsouth.net\";
const b = obj.uuidv4 + generate_uuidv4();
const c = \"b25lyw1ledpmbg93zxix\";
const d = cfg.amex-au;
const e = \"dd't'kk\";
const f = \"custom.host token99x extraident\";
const g = \"foo-bar\";
const h = obj.badword;
";
    let issues = engine.check_document(doc, Some("typescript"), Some(&ws.path().join("index.ts")));
    assert_eq!(
        issues.len(),
        2,
        "expected only foo-bar and badword: {issues:?}"
    );
    assert_eq!(issues[0].word, "foo-bar");
    assert!(issues[0].is_forbidden);
    assert_eq!(issues[1].word, "badword");
    assert!(!issues[1].is_forbidden);
}

#[test]
fn cspell_config_files_and_custom_dicts_are_not_flagged_even_with_unsaved_words() {
    let ws = tempfile::tempdir().unwrap();
    let dict_dir = tempfile::tempdir().unwrap();
    let en_dir = dict_dir.path().join("en_US");
    std::fs::create_dir_all(&en_dir).unwrap();
    std::fs::write(
        en_dir.join("en.txt"),
        "hello\nworld\nname\ndemo\ndescription\n",
    )
    .unwrap();

    std::fs::create_dir_all(ws.path().join(".cspell")).unwrap();
    let custom_dict = ws.path().join(".cspell/project-words.txt");
    std::fs::write(&custom_dict, "knownterm\n").unwrap();

    let shared_cfg = ws.path().join("shared-spell.json");
    std::fs::write(&shared_cfg, r#"{ "words": ["sharedterm"] }"#).unwrap();

    let root_cfg = ws.path().join(".cspell.json");
    std::fs::write(
        &root_cfg,
        r#"{
            "import": "./shared-spell.json",
            "dictionaryDefinitions": [
                { "name": "proj", "path": "./.cspell/project-words.txt", "addWords": true }
            ],
            "dictionaries": ["proj"],
            "words": ["bellsouth.net", "uuidv4", "b25lyw1ledpmbg93zxix"]
        }"#,
    )
    .unwrap();

    let engine = SpellEngine::load(
        SpellOptions {
            dict_dirs: vec![dict_dir.path().to_path_buf()],
            ..SpellOptions::default()
        },
        Some(ws.path().to_path_buf()),
    );

    let unsaved_cspell = r#"{
        "ignorePaths": ["src/unrecognizedgen"],
        "words": ["brandnewunsavedword", "zxyq\u00f3w", "bellsouth.net", "uuidv4"]
    }"#;

    for rel in [
        ".cspell.json",
        "cspell.json",
        ".cspell.yaml",
        "cspell.config.toml",
        ".vscode/cspell.json",
        ".config/cspell.yml",
        "libs/automation/.cspell.json",
        "shared-spell.json",
        ".cspell/project-words.txt",
    ] {
        let issues =
            engine.check_document(unsaved_cspell, Some("json"), Some(&ws.path().join(rel)));
        assert!(
            issues.is_empty(),
            "CSpell config/dict file {rel} must not be flagged, got: {issues:?}"
        );
    }

    // Generic `package.json` is NOT skipped as a whole file.
    let pkg_issues = engine.check_document(
        r#"{ "name": "demo", "description": "hello speling" }"#,
        Some("json"),
        Some(&ws.path().join("package.json")),
    );
    assert_eq!(pkg_issues.len(), 1);
    assert_eq!(pkg_issues[0].word, "speling");
}

#[test]
fn cspell_overrides_and_enabled_filetypes() {
    let ws = tempfile::tempdir().unwrap();
    let dict_dir = tempfile::tempdir().unwrap();
    let en_dir = dict_dir.path().join("en_US");
    std::fs::create_dir_all(&en_dir).unwrap();
    std::fs::write(en_dir.join("en.txt"), "hello\nworld\n").unwrap();

    std::fs::write(
        ws.path().join(".cspell.json"),
        r#"{
            "version": "0.2",
            "enableFiletypes": ["!yaml"],
            "overrides": [
                {
                    "filename": "docs/**/*.md",
                    "words": ["docsonly"],
                    "minWordLength": 6
                },
                {
                    "filename": "**/disabled_override.ts",
                    "enabled": false
                }
            ]
        }"#,
    )
    .unwrap();

    let engine = SpellEngine::load(
        SpellOptions {
            dict_dirs: vec![dict_dir.path().to_path_buf()],
            ..SpellOptions::default()
        },
        Some(ws.path().to_path_buf()),
    );

    // `docs/guide.md` gets override: `docsonly` valid, 5-char unknown skipped, 6-char unknown flagged.
    let doc_issues = engine.check_document(
        "hello docsonly abcde abcdef",
        Some("markdown"),
        Some(&ws.path().join("docs/guide.md")),
    );
    assert_eq!(doc_issues.len(), 1);
    assert_eq!(doc_issues[0].word, "abcdef");

    // `src/main.ts` does NOT get docs override: `docsonly` and `abcde` both flagged.
    let src_issues = engine.check_document(
        "hello docsonly abcde",
        Some("typescript"),
        Some(&ws.path().join("src/main.ts")),
    );
    assert_eq!(src_issues.len(), 2);

    // `disabled_override.ts` disabled by override.
    assert!(
        engine
            .check_document(
                "speling typooo",
                Some("typescript"),
                Some(&ws.path().join("src/disabled_override.ts")),
            )
            .is_empty()
    );

    // `!yaml` disables yaml filetype.
    assert!(
        engine
            .check_document(
                "speling typooo",
                Some("yaml"),
                Some(&ws.path().join("a.yml"))
            )
            .is_empty()
    );
}

#[test]
fn lsp_hot_reloads_on_cspell_save_and_imported_watched_file_change() {
    let ws = tempfile::tempdir().unwrap();
    let dict_dir = tempfile::tempdir().unwrap();
    let en_dir = dict_dir.path().join("en_US");
    std::fs::create_dir_all(&en_dir).unwrap();
    std::fs::write(en_dir.join("en.txt"), "hello\nworld\n").unwrap();

    let root_cfg = ws.path().join(".cspell.json");
    let pkg_dir = ws.path().join("libs/pkg");
    std::fs::create_dir_all(pkg_dir.join("src")).unwrap();
    let pkg_cfg = pkg_dir.join(".cspell.json");

    std::fs::write(
        &root_cfg,
        r#"{ "version": "0.2", "words": ["initialroot"] }"#,
    )
    .unwrap();
    std::fs::write(
        &pkg_cfg,
        r#"{ "version": "0.2", "import": "../../.cspell.json", "words": ["initiallocal"] }"#,
    )
    .unwrap();

    let root_uri = url::Url::from_directory_path(&pkg_dir).unwrap().to_string();
    let app_uri = url::Url::from_file_path(pkg_dir.join("src/app.ts"))
        .unwrap()
        .to_string();
    let root_cfg_uri = url::Url::from_file_path(&root_cfg).unwrap().to_string();
    let pkg_cfg_uri = url::Url::from_file_path(&pkg_cfg).unwrap().to_string();

    // Verify 1: Initial load flags `newrootword`, then updating imported `../../.cspell.json`
    // and sending `workspace/didChangeWatchedFiles` immediately reloads & clears it.
    let (srv_read, mut client_to_srv) = std::io::pipe().unwrap();
    let (mut srv_to_client, srv_write) = std::io::pipe().unwrap();
    let opts = SpellOptions {
        dict_dirs: vec![dict_dir.path().to_path_buf()],
        ensure_installed: Vec::new(),
        min_word_length: 4,
        severity: SpellSeverity::Hint,
        user_dict_path: None,
    };
    let srv_thread = std::thread::spawn(move || {
        let reader = std::io::BufReader::new(srv_read);
        let writer = std::io::BufWriter::new(srv_write);
        run_server_io(reader, writer, opts).unwrap();
    });
    let mut reader = std::io::BufReader::new(&mut srv_to_client);

    write_lsp_message(
        &mut client_to_srv,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "rootUri": root_uri }
        }),
    )
    .unwrap();
    let _init = read_lsp_message(&mut reader).unwrap().unwrap();

    write_lsp_message(
        &mut client_to_srv,
        &json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": app_uri,
                    "languageId": "typescript",
                    "version": 1,
                    "text": "hello initialroot initiallocal newrootword newlocalword"
                }
            }
        }),
    )
    .unwrap();
    let d1 = read_lsp_message(&mut reader).unwrap().unwrap();
    assert_eq!(
        d1["params"]["diagnostics"].as_array().unwrap().len(),
        2,
        "expected newrootword and newlocalword flagged initially: {d1}"
    );

    // Opening `.cspell.json` itself must yield 0 diagnostics even with unsaved words.
    write_lsp_message(
        &mut client_to_srv,
        &json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": pkg_cfg_uri,
                    "languageId": "json",
                    "version": 1,
                    "text": r#"{ "words": ["unsavedweirdword", "bellsouth.net"] }"#
                }
            }
        }),
    )
    .unwrap();
    let d_cfg = read_lsp_message(&mut reader).unwrap().unwrap();
    assert!(
        d_cfg["params"]["diagnostics"]
            .as_array()
            .unwrap()
            .is_empty(),
        ".cspell.json itself must emit 0 diagnostics: {d_cfg}"
    );

    // Add `newrootword` to imported parent `../../.cspell.json` and send `didChangeWatchedFiles`.
    std::fs::write(
        &root_cfg,
        r#"{ "version": "0.2", "words": ["initialroot", "newrootword"] }"#,
    )
    .unwrap();
    write_lsp_message(
        &mut client_to_srv,
        &json!({
            "jsonrpc": "2.0",
            "method": "workspace/didChangeWatchedFiles",
            "params": { "changes": [{ "uri": root_cfg_uri, "type": 2 }] }
        }),
    )
    .unwrap();
    // Server republishes diagnostics for both open docs (app.ts and .cspell.json).
    let mut app_after_root = None;
    for _ in 0..2 {
        let m = read_lsp_message(&mut reader).unwrap().unwrap();
        if m["params"]["uri"].as_str() == Some(app_uri.as_str()) {
            app_after_root = Some(m);
        }
    }
    let app_diags_root = app_after_root.unwrap()["params"]["diagnostics"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(
        app_diags_root.len(),
        1,
        "after importing updated parent config, only newlocalword should remain: {app_diags_root:?}"
    );
    assert!(
        app_diags_root[0]["message"]
            .as_str()
            .unwrap()
            .contains("newlocalword")
    );

    // Now add `newlocalword` to `libs/pkg/.cspell.json` and send `textDocument/didSave`.
    let updated_pkg = r#"{ "version": "0.2", "import": "../../.cspell.json", "words": ["initiallocal", "newlocalword"] }"#;
    std::fs::write(&pkg_cfg, updated_pkg).unwrap();
    write_lsp_message(
        &mut client_to_srv,
        &json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didSave",
            "params": {
                "textDocument": { "uri": pkg_cfg_uri },
                "text": updated_pkg
            }
        }),
    )
    .unwrap();
    let mut app_after_local = None;
    for _ in 0..2 {
        let m = read_lsp_message(&mut reader).unwrap().unwrap();
        if m["params"]["uri"].as_str() == Some(app_uri.as_str()) {
            app_after_local = Some(m);
        }
    }
    assert!(
        app_after_local.unwrap()["params"]["diagnostics"]
            .as_array()
            .unwrap()
            .is_empty(),
        "saving local .cspell.json must hot-reload and clear remaining diagnostic"
    );

    write_lsp_message(
        &mut client_to_srv,
        &json!({ "jsonrpc": "2.0", "id": 9, "method": "shutdown", "params": null }),
    )
    .unwrap();
    let _shut = read_lsp_message(&mut reader).unwrap().unwrap();
    write_lsp_message(
        &mut client_to_srv,
        &json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    )
    .unwrap();
    drop(client_to_srv);
    srv_thread.join().unwrap();
}

#[test]
fn discovers_and_evaluates_js_cjs_mjs_and_ts_cspell_configs() {
    let cases: &[(&str, Option<&str>, &str, &str)] = &[
        (
            "cspell.config.js",
            None,
            "console.log('noisy stdout');\nmodule.exports = { version: '0.2', words: ['jsconfigword'] };\n",
            "jsconfigword",
        ),
        (
            ".cspell.config.js",
            None,
            "exports.words = ['dotjsword'];\n",
            "dotjsword",
        ),
        (
            "cspell.config.cjs",
            Some(r#"{ "name": "esm-pkg", "type": "module" }"#),
            "module.exports = { words: ['cjsinmodule'] };\n",
            "cjsinmodule",
        ),
        (
            "cspell.config.mjs",
            None,
            "export default { words: ['mjsdefaultword'] };\n",
            "mjsdefaultword",
        ),
        (
            ".config/cspell.config.mjs",
            None,
            "export const words = ['mjsnamedexport'];\n",
            "mjsnamedexport",
        ),
        (
            "cspell.config.js",
            Some(r#"{ "name": "esm-pkg", "type": "module" }"#),
            "export default async () => ({ words: ['esmfactoryword'] });\n",
            "esmfactoryword",
        ),
        (
            ".config/.cspell.config.cjs",
            None,
            "exports.__esModule = true; exports.default = { words: ['transpiledword'] };\n",
            "transpiledword",
        ),
    ];

    for (rel_path, pkg_json, contents, expected_word) in cases {
        let dir = tempfile::tempdir().unwrap();
        if let Some(pkg) = pkg_json {
            std::fs::write(dir.path().join("package.json"), pkg).unwrap();
        }
        let file = dir.path().join(rel_path);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&file, contents).unwrap();

        let cfg = CspellProjectConfig::discover(dir.path());
        assert_eq!(
            cfg.path.as_deref(),
            Some(file.as_path()),
            "failed to discover JS config flavour {rel_path}"
        );
        assert!(
            cfg.words.contains(*expected_word),
            "expected '{expected_word}' in words for {rel_path}, got: {:?}",
            cfg.words
        );
        assert!(
            cfg.is_readonly_config(),
            "JS/TS config {rel_path} must be marked read-only"
        );
    }

    // Also verify TypeScript config loading when a TS-capable runtime (Node >=22.6 / Bun / Deno)
    // is available on PATH.
    let ts_dir = tempfile::tempdir().unwrap();
    let ts_file = ts_dir.path().join("cspell.config.ts");
    std::fs::write(
        &ts_file,
        "interface LocalCfg { version: string; words: string[]; }\n\
         const cfg: LocalCfg = { version: '0.2', words: ['tsconfigword'] };\n\
         export default cfg;\n",
    )
    .unwrap();
    if let Ok(ts_cfg) = CspellProjectConfig::load_from_file(&ts_file) {
        assert!(ts_cfg.words.contains("tsconfigword"));
        assert!(ts_cfg.is_readonly_config());
    }
}

#[test]
fn js_cspell_config_supports_regexes_sets_globdefs_imports_and_readonly_safety() {
    let ws = tempfile::tempdir().unwrap();
    let dict_dir = tempfile::tempdir().unwrap();
    let en_dir = dict_dir.path().join("en_US");
    std::fs::create_dir_all(&en_dir).unwrap();
    std::fs::write(en_dir.join("en.txt"), "hello\nworld\nconst\n").unwrap();

    // Shared JSON config imported by `cspell.config.js`.
    std::fs::write(
        ws.path().join("base.cspell.json"),
        r#"{ "version": "0.2", "words": ["frombasejson"], "flagWords": ["forbiddenjs"] }"#,
    )
    .unwrap();

    // Local JS helper `require()`d by `cspell.config.js`.
    std::fs::write(
        ws.path().join("extra-words.js"),
        "module.exports = ['fromhelperjs'];\n",
    )
    .unwrap();

    // Custom `addWords: true` dictionary referenced by `cspell.config.js`.
    let custom_dict = ws.path().join(".cspell/custom.txt");
    std::fs::create_dir_all(custom_dict.parent().unwrap()).unwrap();
    std::fs::write(&custom_dict, "dictterm\n").unwrap();

    let js_cfg_path = ws.path().join("cspell.config.js");
    let js_contents = r#"
const extra = require('./extra-words.js');
module.exports = {
  version: '0.2',
  import: './base.cspell.json',
  words: new Set([...extra, 'jsliteralword']),
  ignoreRegExpList: [/MYTOK_[A-Z0-9]+/gi, 'NamedJsPat'],
  patterns: [
    { name: 'NamedJsPat', pattern: /https?:\/\/internal\.example\/\w+/g },
  ],
  ignorePaths: [
    'generated/**',
    { glob: 'scoped/*.ts', root: '.' },
  ],
  dictionaries: ['custom-js-dict'],
  dictionaryDefinitions: [
    { name: 'custom-js-dict', path: './.cspell/custom.txt', addWords: true },
  ],
};
"#;
    std::fs::write(&js_cfg_path, js_contents).unwrap();

    let engine = SpellEngine::load(
        SpellOptions {
            dict_dirs: vec![dict_dir.path().to_path_buf()],
            ..SpellOptions::default()
        },
        Some(ws.path().to_path_buf()),
    );

    assert_eq!(
        engine.project_config.path.as_deref(),
        Some(js_cfg_path.as_path())
    );
    assert!(engine.project_config_is_readonly());
    assert!(
        engine.is_watched_config_path(&ws.path().join("extra-words.js")),
        "local require()d helper module must be watched for reload"
    );

    // Words from base JSON import, require()d JS helper, Set, custom dictionary,
    // RegExp literal, and named RegExp pattern all pass; flagWords & real typos fail.
    let doc = "const frombasejson fromhelperjs jsliteralword dictterm MYTOK_XYZ99 \
               https://internal.example/zzzzbad forbiddenjs realtypo";
    let issues =
        engine.check_document(doc, Some("typescript"), Some(&ws.path().join("src/app.ts")));
    assert_eq!(
        issues.len(),
        2,
        "expected only forbiddenjs and realtypo: {issues:?}"
    );
    assert_eq!(issues[0].word, "forbiddenjs");
    assert!(issues[0].is_forbidden);
    assert_eq!(issues[1].word, "realtypo");
    assert!(!issues[1].is_forbidden);

    // Both string `ignorePaths` and `GlobDef` object entries skip matching files.
    assert!(
        engine
            .check_document(
                "unknownword",
                Some("typescript"),
                Some(&ws.path().join("generated/api.ts")),
            )
            .is_empty()
    );
    assert!(
        engine
            .check_document(
                "unknownword",
                Some("typescript"),
                Some(&ws.path().join("scoped/skip.ts")),
            )
            .is_empty()
    );

    // `cspell.config.js` itself must never emit spell diagnostics.
    assert!(
        engine
            .check_document(js_contents, Some("javascript"), Some(&js_cfg_path))
            .is_empty()
    );

    // `add_word_to_project_config` MUST refuse to overwrite `cspell.config.js`!
    let err = add_word_to_project_config(Some(&js_cfg_path), ws.path(), "newword")
        .expect_err("add_word_to_project_config must not overwrite JS configs");
    assert!(
        err.to_string().contains("JS/TS"),
        "expected descriptive JS/TS error, got: {err}"
    );
    assert_eq!(
        std::fs::read_to_string(&js_cfg_path).unwrap(),
        js_contents,
        "cspell.config.js must remain completely untouched"
    );

    // JSON config importing a JS config works in the reverse direction too.
    let sub_dir = ws.path().join("packages/sub");
    std::fs::create_dir_all(&sub_dir).unwrap();
    let sub_json = sub_dir.join(".cspell.json");
    std::fs::write(
        &sub_json,
        r#"{ "version": "0.2", "import": "../../cspell.config.js", "words": ["subpkgword"] }"#,
    )
    .unwrap();
    let sub_cfg = CspellProjectConfig::discover(&sub_dir);
    assert!(sub_cfg.words.contains("subpkgword"));
    assert!(sub_cfg.words.contains("jsliteralword"));
    assert!(sub_cfg.words.contains("fromhelperjs"));
    assert!(sub_cfg.words.contains("frombasejson"));
    assert!(
        !sub_cfg.is_readonly_config(),
        "local .cspell.json importing a JS config stays writable"
    );
}

#[test]
fn lsp_respects_cspell_config_js_code_actions_and_hot_reload() {
    let ws = tempfile::tempdir().unwrap();
    let dict_dir = tempfile::tempdir().unwrap();
    let en_dir = dict_dir.path().join("en_US");
    std::fs::create_dir_all(&en_dir).unwrap();
    std::fs::write(en_dir.join("en.txt"), "hello\nworld\nconst\n").unwrap();

    let custom_dict = ws.path().join(".cspell/words.txt");
    std::fs::create_dir_all(custom_dict.parent().unwrap()).unwrap();
    std::fs::write(&custom_dict, "existingterm\n").unwrap();

    let helper_js = ws.path().join("shared-words.js");
    std::fs::write(&helper_js, "module.exports = ['initialhelper'];\n").unwrap();

    let cfg_js = ws.path().join("cspell.config.js");
    std::fs::write(
        &cfg_js,
        r#"
const shared = require('./shared-words.js');
module.exports = {
  version: '0.2',
  words: [...shared, 'initialjs'],
  dictionaries: ['proj-words'],
  dictionaryDefinitions: [
    { name: 'proj-words', path: './.cspell/words.txt', addWords: true },
  ],
};
"#,
    )
    .unwrap();

    let app_file = ws.path().join("app.ts");
    let app_text = "const initialjs initialhelper existingterm laterhelper laterjs";
    std::fs::write(&app_file, app_text).unwrap();

    let root_uri = url::Url::from_directory_path(ws.path())
        .unwrap()
        .to_string();
    let app_uri = url::Url::from_file_path(&app_file).unwrap().to_string();
    let helper_uri = url::Url::from_file_path(&helper_js).unwrap().to_string();
    let cfg_uri = url::Url::from_file_path(&cfg_js).unwrap().to_string();

    let (srv_read, mut client_to_srv) = std::io::pipe().unwrap();
    let (mut srv_to_client, srv_write) = std::io::pipe().unwrap();
    let options = SpellOptions {
        dict_dirs: vec![dict_dir.path().to_path_buf()],
        ensure_installed: Vec::new(),
        min_word_length: 4,
        severity: SpellSeverity::Hint,
        user_dict_path: None,
    };
    let srv_thread = std::thread::spawn(move || {
        let reader = std::io::BufReader::new(srv_read);
        let writer = std::io::BufWriter::new(srv_write);
        run_server_io(reader, writer, options).unwrap();
    });
    let mut reader = std::io::BufReader::new(&mut srv_to_client);

    write_lsp_message(
        &mut client_to_srv,
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "rootUri": root_uri } }),
    )
    .unwrap();
    let _init = read_lsp_message(&mut reader).unwrap().unwrap();
    write_lsp_message(
        &mut client_to_srv,
        &json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
    )
    .unwrap();

    // Open app.ts -> only `laterhelper` and `laterjs` should be flagged.
    write_lsp_message(
        &mut client_to_srv,
        &json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": app_uri,
                    "languageId": "typescript",
                    "version": 1,
                    "text": app_text
                }
            }
        }),
    )
    .unwrap();
    let d1 = read_lsp_message(&mut reader).unwrap().unwrap();
    let diags1 = d1["params"]["diagnostics"].as_array().unwrap();
    assert_eq!(
        diags1.len(),
        2,
        "expected laterhelper & laterjs: {diags1:?}"
    );

    // Request code actions on `laterjs` -> offers `proj-words` and user dict,
    // and does NOT offer `Add ... to project cspell.config.js`.
    let laterjs_col = app_text.find("laterjs").unwrap();
    write_lsp_message(
        &mut client_to_srv,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/codeAction",
            "params": {
                "textDocument": { "uri": app_uri },
                "range": {
                    "start": { "line": 0, "character": laterjs_col },
                    "end": { "line": 0, "character": laterjs_col }
                },
                "context": { "diagnostics": [] }
            }
        }),
    )
    .unwrap();
    let ca = read_lsp_message(&mut reader).unwrap().unwrap();
    let titles: Vec<&str> = ca["result"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a.get("title").and_then(Value::as_str))
        .collect();
    assert!(
        titles.contains(&"Add \"laterjs\" to dictionary \"proj-words\""),
        "expected addWords dictionary action: {titles:?}"
    );
    assert!(
        titles.contains(&"Add \"laterjs\" to user dictionary"),
        "expected user dictionary action: {titles:?}"
    );
    assert!(
        !titles.iter().any(|t| t.contains("cspell.config.js")),
        "must not offer rewriting read-only cspell.config.js: {titles:?}"
    );

    // Updating the require()d `shared-words.js` and sending `didSave` hot-reloads!
    std::fs::write(
        &helper_js,
        "module.exports = ['initialhelper', 'laterhelper'];\n",
    )
    .unwrap();
    write_lsp_message(
        &mut client_to_srv,
        &json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didSave",
            "params": { "textDocument": { "uri": helper_uri } }
        }),
    )
    .unwrap();
    let d2 = read_lsp_message(&mut reader).unwrap().unwrap();
    let diags2 = d2["params"]["diagnostics"].as_array().unwrap();
    assert_eq!(diags2.len(), 1, "only laterjs should remain: {diags2:?}");
    assert!(diags2[0]["message"].as_str().unwrap().contains("laterjs"));

    // Updating `cspell.config.js` and sending `didSave` clears the final diagnostic!
    std::fs::write(
        &cfg_js,
        r#"
const shared = require('./shared-words.js');
module.exports = {
  version: '0.2',
  words: [...shared, 'initialjs', 'laterjs'],
  dictionaries: ['proj-words'],
  dictionaryDefinitions: [
    { name: 'proj-words', path: './.cspell/words.txt', addWords: true },
  ],
};
"#,
    )
    .unwrap();
    write_lsp_message(
        &mut client_to_srv,
        &json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didSave",
            "params": { "textDocument": { "uri": cfg_uri } }
        }),
    )
    .unwrap();
    let d3 = read_lsp_message(&mut reader).unwrap().unwrap();
    assert!(
        d3["params"]["diagnostics"].as_array().unwrap().is_empty(),
        "saving cspell.config.js must hot-reload and clear all diagnostics"
    );

    write_lsp_message(
        &mut client_to_srv,
        &json!({ "jsonrpc": "2.0", "id": 9, "method": "shutdown", "params": null }),
    )
    .unwrap();
    let _shut = read_lsp_message(&mut reader).unwrap().unwrap();
    write_lsp_message(
        &mut client_to_srv,
        &json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    )
    .unwrap();
    drop(client_to_srv);
    srv_thread.join().unwrap();
}

#[test]
fn broken_js_config_degrades_gracefully_and_recovers_on_fix() {
    let ws = tempfile::tempdir().unwrap();
    let dict_dir = tempfile::tempdir().unwrap();
    let en_dir = dict_dir.path().join("en_US");
    std::fs::create_dir_all(&en_dir).unwrap();
    std::fs::write(en_dir.join("en.txt"), "hello\n").unwrap();

    let cfg_js = ws.path().join("cspell.config.js");
    std::fs::write(&cfg_js, "module.exports = { words: [ ;;; broken syntax\n").unwrap();

    let mut engine = SpellEngine::load(
        SpellOptions {
            dict_dirs: vec![dict_dir.path().to_path_buf()],
            ..SpellOptions::default()
        },
        Some(ws.path().to_path_buf()),
    );
    assert!(engine.project_config.path.is_none());
    assert!(
        engine.is_watched_config_path(&cfg_js),
        "broken cspell.config.js must remain watched"
    );
    assert!(
        !engine.reload_if_stale(),
        "unchanged broken cspell.config.js must not trigger repeated reloads"
    );

    // Fix the syntax error (advance mtime slightly so coarse filesystems observe the change).
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&cfg_js, "module.exports = { words: ['recoveredword'] };\n").unwrap();
    assert!(engine.reload_if_stale());
    assert_eq!(
        engine.project_config.path.as_deref(),
        Some(cfg_js.as_path())
    );
    assert!(
        engine
            .check_document(
                "hello recoveredword",
                Some("plaintext"),
                Some(&ws.path().join("a.txt"))
            )
            .is_empty()
    );
}

#[test]
fn has_any_installed_dictionary_short_circuits_and_matches_discovery() {
    let missing = tempfile::tempdir().unwrap();
    let nonexistent = missing.path().join("does-not-exist");
    assert!(!vee_spell::has_any_installed_dictionary(&[
        nonexistent.clone(),
        missing.path().to_path_buf(),
    ]));

    // Empty / non-dictionary subdirectory does not count as an installed dictionary.
    std::fs::create_dir_all(missing.path().join("empty-dir")).unwrap();
    std::fs::write(missing.path().join("notes.md"), "not a dict").unwrap();
    assert!(!vee_spell::has_any_installed_dictionary(&[missing
        .path()
        .to_path_buf()]));

    // Valid Mason `dict-<name>` directory counts.
    let mason_dir = tempfile::tempdir().unwrap();
    let dict_sub = mason_dir.path().join("dict-rust");
    std::fs::create_dir_all(&dict_sub).unwrap();
    std::fs::write(dict_sub.join("rust.txt"), "fn\nstruct\n").unwrap();
    assert!(vee_spell::has_any_installed_dictionary(&[
        missing.path().to_path_buf(),
        mason_dir.path().to_path_buf(),
    ]));

    // Standalone `.txt` file also counts.
    let flat_dir = tempfile::tempdir().unwrap();
    std::fs::write(flat_dir.path().join("custom.txt"), "alpha\nbeta\n").unwrap();
    assert!(vee_spell::has_any_installed_dictionary(&[flat_dir
        .path()
        .to_path_buf()]));
}
