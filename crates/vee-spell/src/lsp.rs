use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::PathBuf;

use anyhow::{Context, Result, anyhow};
use serde_json::{Value, json};
use url::Url;

use crate::config::{add_word_to_custom_dict, add_word_to_project_config, add_word_to_user_dict};
use crate::engine::{SpellEngine, SpellIssue, SpellOptions};
use crate::trie::LookupResult;

pub const CODE_ACTION_KIND_SPELL: &str = "quickfix.spell";
pub const CMD_ADD_USER_WORD: &str = "vee-spell.addToUserDictionary";
pub const CMD_ADD_PROJECT_WORD: &str = "vee-spell.addToProjectDictionary";
pub const CMD_ADD_TO_DICTIONARY: &str = "vee-spell.addToDictionary";

struct OpenDocument {
    uri: String,
    file_path: Option<PathBuf>,
    language_id: Option<String>,
    text: String,
    issues: Vec<SpellIssue>,
}

/// Runs the `vee-spell` LSP server over standard input/output.
pub fn run_stdio_server(options: SpellOptions) -> Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let reader = BufReader::new(stdin.lock());
    let writer = BufWriter::new(stdout.lock());
    run_server_io(reader, writer, options)
}

/// Runs the `vee-spell` LSP server over arbitrary `BufRead` / `Write` streams (testable in-memory).
pub fn run_server_io<R: BufRead, W: Write>(
    mut reader: R,
    mut writer: W,
    options: SpellOptions,
) -> Result<()> {
    let mut engine = SpellEngine::load(options.clone(), None);
    let mut docs: HashMap<String, OpenDocument> = HashMap::new();
    let mut shutdown_requested = false;

    while let Some(msg) = read_lsp_message(&mut reader)? {
        let method = msg.get("method").and_then(Value::as_str);
        let id = msg.get("id").cloned();

        match method {
            Some("initialize") => {
                let root_path = extract_root_path(msg.get("params"));
                engine = SpellEngine::load(options.clone(), root_path.clone());
                crate::log::log_info(format!(
                    "initialize: root={:?}, loaded_dictionaries={:?}",
                    root_path,
                    engine.loaded_dictionary_names()
                ));

                let result = json!({
                    "capabilities": {
                        "textDocumentSync": 1,
                        "codeActionProvider": true,
                        "completionProvider": {
                            "resolveProvider": false
                        },
                        "executeCommandProvider": {
                            "commands": [
                                CMD_ADD_USER_WORD,
                                CMD_ADD_PROJECT_WORD,
                                CMD_ADD_TO_DICTIONARY
                            ]
                        }
                    },
                    "serverInfo": {
                        "name": "vee-spell",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                });
                if let Some(req_id) = id {
                    write_lsp_response(&mut writer, req_id, result)?;
                }
            }
            Some("initialized") => {}
            Some("textDocument/didOpen") => {
                if let Some(td) = msg.pointer("/params/textDocument")
                    && let (Some(uri), Some(text)) = (
                        td.get("uri").and_then(Value::as_str),
                        td.get("text").and_then(Value::as_str),
                    )
                {
                    if engine.reload_if_stale() {
                        republish_all_diagnostics(&engine, &mut docs, &mut writer)?;
                    }
                    let lang_id = td
                        .get("languageId")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    let file_path = uri_to_file_path(uri);
                    let issues =
                        engine.check_document(text, lang_id.as_deref(), file_path.as_deref());
                    publish_diagnostics(
                        &mut writer,
                        uri,
                        &issues,
                        engine.options.severity.lsp_code(),
                    )?;
                    docs.insert(
                        uri.to_string(),
                        OpenDocument {
                            uri: uri.to_string(),
                            file_path,
                            language_id: lang_id,
                            text: text.to_string(),
                            issues,
                        },
                    );
                }
            }
            Some("textDocument/didChange") => {
                if let Some(uri) = msg
                    .pointer("/params/textDocument/uri")
                    .and_then(Value::as_str)
                    && let Some(changes) = msg
                        .pointer("/params/contentChanges")
                        .and_then(Value::as_array)
                    && let Some(last_text) = changes
                        .last()
                        .and_then(|c| c.get("text"))
                        .and_then(Value::as_str)
                {
                    let lang_id = docs.get(uri).and_then(|d| d.language_id.clone());
                    let file_path = docs
                        .get(uri)
                        .and_then(|d| d.file_path.clone())
                        .or_else(|| uri_to_file_path(uri));
                    let issues =
                        engine.check_document(last_text, lang_id.as_deref(), file_path.as_deref());
                    publish_diagnostics(
                        &mut writer,
                        uri,
                        &issues,
                        engine.options.severity.lsp_code(),
                    )?;
                    if let Some(doc) = docs.get_mut(uri) {
                        doc.text = last_text.to_string();
                        doc.issues = issues;
                    } else {
                        docs.insert(
                            uri.to_string(),
                            OpenDocument {
                                uri: uri.to_string(),
                                file_path,
                                language_id: lang_id,
                                text: last_text.to_string(),
                                issues,
                            },
                        );
                    }
                }
            }
            Some("textDocument/didSave") => {
                if let Some(uri) = msg
                    .pointer("/params/textDocument/uri")
                    .and_then(Value::as_str)
                {
                    if let Some(doc) = docs.get_mut(uri)
                        && let Some(text) = msg.pointer("/params/text").and_then(Value::as_str)
                    {
                        doc.text = text.to_string();
                    }
                    let saved_path = docs
                        .get(uri)
                        .and_then(|d| d.file_path.clone())
                        .or_else(|| uri_to_file_path(uri));
                    let config_saved = saved_path
                        .as_deref()
                        .is_some_and(|p| engine.is_watched_config_path(p));
                    if config_saved {
                        engine.reload_project_config();
                        republish_all_diagnostics(&engine, &mut docs, &mut writer)?;
                    } else if engine.reload_if_stale() {
                        republish_all_diagnostics(&engine, &mut docs, &mut writer)?;
                    } else if let Some(doc) = docs.get_mut(uri) {
                        doc.issues = engine.check_document(
                            &doc.text,
                            doc.language_id.as_deref(),
                            doc.file_path.as_deref(),
                        );
                        publish_diagnostics(
                            &mut writer,
                            uri,
                            &doc.issues,
                            engine.options.severity.lsp_code(),
                        )?;
                    }
                }
            }
            Some("workspace/didChangeWatchedFiles") => {
                let mut should_reload = false;
                if let Some(changes) = msg.pointer("/params/changes").and_then(Value::as_array) {
                    for change in changes {
                        if let Some(uri) = change.get("uri").and_then(Value::as_str)
                            && let Some(path) = uri_to_file_path(uri)
                            && engine.is_watched_config_path(&path)
                        {
                            // For files not open in this LSP instance (e.g. an imported parent
                            // `.cspell.json` edited in a sibling root), always reload even if
                            // filesystem mtime granularity is coarse.
                            if !docs.contains_key(uri) {
                                should_reload = true;
                                break;
                            }
                        }
                    }
                }
                if should_reload {
                    engine.reload_project_config();
                    republish_all_diagnostics(&engine, &mut docs, &mut writer)?;
                } else if engine.reload_if_stale() {
                    republish_all_diagnostics(&engine, &mut docs, &mut writer)?;
                }
            }
            Some("textDocument/didClose") => {
                if let Some(uri) = msg
                    .pointer("/params/textDocument/uri")
                    .and_then(Value::as_str)
                {
                    docs.remove(uri);
                    publish_diagnostics(&mut writer, uri, &[], engine.options.severity.lsp_code())?;
                }
            }
            Some("textDocument/codeAction") => {
                let actions = build_code_actions(&engine, &docs, msg.get("params"));
                if let Some(req_id) = id {
                    write_lsp_response(&mut writer, req_id, Value::Array(actions))?;
                }
            }
            Some("textDocument/completion") => {
                let items = build_completions(&engine, &docs, msg.get("params"));
                if let Some(req_id) = id {
                    write_lsp_response(&mut writer, req_id, Value::Array(items))?;
                }
            }
            Some("workspace/executeCommand") => {
                let cmd = msg.pointer("/params/command").and_then(Value::as_str);
                let first_arg = msg
                    .pointer("/params/arguments/0")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let second_arg = msg
                    .pointer("/params/arguments/1")
                    .and_then(Value::as_str)
                    .map(str::to_string);

                if let (Some(cmd_name), Some(word)) = (cmd, first_arg) {
                    let changed = match cmd_name {
                        CMD_ADD_USER_WORD => {
                            if let Some(user_path) = engine.options.user_dict_path.clone() {
                                if let Err(err) = add_word_to_user_dict(&user_path, &word) {
                                    crate::log::log_error(format!(
                                        "failed to add '{word}' to user dictionary {}: {err:#}",
                                        user_path.display()
                                    ));
                                } else {
                                    engine.refresh_watched_mtime(&user_path);
                                }
                            }
                            engine.add_user_word_in_memory(&word);
                            true
                        }
                        CMD_ADD_PROJECT_WORD => {
                            if let Some(root) = engine.workspace_root.clone() {
                                match add_word_to_project_config(
                                    engine.project_config.path.as_deref(),
                                    &root,
                                    &word,
                                ) {
                                    Ok(cfg_path) => {
                                        engine.refresh_watched_mtime(&cfg_path);
                                        if !engine.project_config.source_paths.contains(&cfg_path) {
                                            engine
                                                .project_config
                                                .source_paths
                                                .push(cfg_path.clone());
                                        }
                                        engine.project_config.path = Some(cfg_path);
                                    }
                                    Err(err) => {
                                        crate::log::log_error(format!(
                                            "failed to add '{word}' to project cspell config in {}: {err:#}",
                                            root.display()
                                        ));
                                    }
                                }
                            }
                            engine.add_project_word_in_memory(&word);
                            true
                        }
                        CMD_ADD_TO_DICTIONARY => {
                            if let Some(dict_name) = second_arg {
                                if let Some(def) =
                                    engine.project_config.find_writable_dictionary(&dict_name)
                                    && let Some(dict_path) = def.path.clone()
                                {
                                    if let Err(err) = add_word_to_custom_dict(&dict_path, &word) {
                                        crate::log::log_error(format!(
                                            "failed to add '{word}' to dictionary '{}' ({}): {err:#}",
                                            dict_name,
                                            dict_path.display()
                                        ));
                                    } else {
                                        engine.refresh_watched_mtime(&dict_path);
                                    }
                                    engine.add_dictionary_word_in_memory(&dict_name, &word);
                                    true
                                } else {
                                    crate::log::log_warn(format!(
                                        "writable dictionary '{dict_name}' not found for '{word}'"
                                    ));
                                    false
                                }
                            } else {
                                false
                            }
                        }
                        _ => false,
                    };

                    if changed {
                        republish_all_diagnostics(&engine, &mut docs, &mut writer)?;
                    }
                }

                if let Some(req_id) = id {
                    write_lsp_response(&mut writer, req_id, Value::Null)?;
                }
            }
            Some("shutdown") => {
                shutdown_requested = true;
                if let Some(req_id) = id {
                    write_lsp_response(&mut writer, req_id, Value::Null)?;
                }
            }
            Some("exit") => {
                break;
            }
            _ => {
                if let Some(req_id) = id {
                    write_lsp_response(&mut writer, req_id, Value::Null)?;
                }
            }
        }

        if shutdown_requested && method == Some("exit") {
            break;
        }
    }

    Ok(())
}

fn republish_all_diagnostics<W: Write>(
    engine: &SpellEngine,
    docs: &mut HashMap<String, OpenDocument>,
    writer: &mut W,
) -> Result<()> {
    let sev = engine.options.severity.lsp_code();
    let mut uris: Vec<String> = docs.keys().cloned().collect();
    uris.sort();
    for uri in uris {
        if let Some(doc) = docs.get_mut(&uri) {
            doc.issues = engine.check_document(
                &doc.text,
                doc.language_id.as_deref(),
                doc.file_path.as_deref(),
            );
            publish_diagnostics(writer, &doc.uri, &doc.issues, sev)?;
        }
    }
    Ok(())
}

fn uri_to_file_path(uri: &str) -> Option<PathBuf> {
    Url::parse(uri)
        .ok()?
        .to_file_path()
        .ok()
        .map(vee_core::path::normalize_path)
}

fn extract_root_path(params: Option<&Value>) -> Option<PathBuf> {
    let params = params?;
    if let Some(uri) = params.get("rootUri").and_then(Value::as_str)
        && let Ok(url) = Url::parse(uri)
        && let Ok(path) = url.to_file_path()
    {
        return Some(vee_core::path::normalize_path(path));
    }
    if let Some(p) = params.get("rootPath").and_then(Value::as_str) {
        return Some(vee_core::path::normalize_path(p));
    }
    None
}

fn build_completions(
    engine: &SpellEngine,
    docs: &HashMap<String, OpenDocument>,
    params: Option<&Value>,
) -> Vec<Value> {
    let Some(params) = params else {
        return Vec::new();
    };
    let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) else {
        return Vec::new();
    };
    let Some(doc) = docs.get(uri) else {
        return Vec::new();
    };
    let line = params
        .pointer("/position/line")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    let character = params
        .pointer("/position/character")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;

    let Some(raw_line) = doc.text.split('\n').nth(line) else {
        return Vec::new();
    };
    let line_str = raw_line.strip_suffix('\r').unwrap_or(raw_line);
    // Walk UTF-16 code units up to `character`.
    let mut utf16 = 0usize;
    let mut byte_end = line_str.len();
    for (bidx, ch) in line_str.char_indices() {
        if utf16 >= character {
            byte_end = bidx;
            break;
        }
        utf16 += ch.len_utf16();
    }
    let before = &line_str[..byte_end];
    let mut start = before.len();
    for (bidx, ch) in before.char_indices().rev() {
        if ch.is_alphabetic() || ch == '\'' {
            start = bidx;
        } else {
            break;
        }
    }
    let prefix = before[start..].trim_matches('\'');
    if prefix.is_empty() {
        return Vec::new();
    }

    let words = engine.complete(prefix, doc.language_id.as_deref(), 20);
    words
        .into_iter()
        .map(|w| {
            json!({
                "label": w,
                "kind": 1,
                "detail": "spell"
            })
        })
        .collect()
}

fn build_code_actions(
    engine: &SpellEngine,
    docs: &HashMap<String, OpenDocument>,
    params: Option<&Value>,
) -> Vec<Value> {
    let Some(params) = params else {
        return Vec::new();
    };
    let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) else {
        return Vec::new();
    };
    let Some(doc) = docs.get(uri) else {
        return Vec::new();
    };

    let only_kinds: Vec<&str> = params
        .pointer("/context/only")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();

    let explicit_spell = only_kinds.contains(&CODE_ACTION_KIND_SPELL);
    if !only_kinds.is_empty()
        && !only_kinds.iter().any(|k| {
            *k == "quickfix"
                || *k == CODE_ACTION_KIND_SPELL
                || CODE_ACTION_KIND_SPELL.starts_with(&format!("{k}."))
        })
    {
        return Vec::new();
    }

    let req_start_line = params
        .pointer("/range/start/line")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    let req_start_col = params
        .pointer("/range/start/character")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    let req_end_line = params
        .pointer("/range/end/line")
        .and_then(Value::as_u64)
        .unwrap_or(req_start_line as u64) as usize;
    let req_end_col = params
        .pointer("/range/end/character")
        .and_then(Value::as_u64)
        .unwrap_or(req_start_col as u64) as usize;

    let sugg_limit = if explicit_spell { 9 } else { 5 };
    let action_kind = if explicit_spell {
        CODE_ACTION_KIND_SPELL
    } else {
        "quickfix"
    };

    let mut actions = Vec::new();
    let mut handled_words = std::collections::HashSet::new();

    for issue in &doc.issues {
        if !ranges_overlap(
            (issue.line, issue.start_col),
            (issue.line, issue.end_col),
            (req_start_line, req_start_col),
            (req_end_line, req_end_col),
        ) {
            continue;
        }
        if !handled_words.insert((issue.line, issue.start_col, issue.word.clone())) {
            continue;
        }

        let suggestions = engine.suggest(&issue.word, doc.language_id.as_deref(), sugg_limit);
        for (idx, sugg) in suggestions.into_iter().enumerate() {
            actions.push(json!({
                "title": format!("Change \"{}\" to \"{}\"", issue.word, sugg),
                "kind": action_kind,
                "isPreferred": idx == 0,
                "edit": {
                    "changes": {
                        uri: [{
                            "range": {
                                "start": { "line": issue.line, "character": issue.start_col },
                                "end": { "line": issue.line, "character": issue.end_col }
                            },
                            "newText": sugg
                        }]
                    }
                }
            }));
        }

        push_add_word_actions(
            engine,
            &issue.word,
            doc.language_id.as_deref(),
            action_kind,
            &mut actions,
        );
    }

    // Explicit `z=` spell suggestion request: suggest alternatives for the word under
    // the cursor (or visual selection) even when it has no diagnostic (already correct).
    if explicit_spell
        && actions.is_empty()
        && req_start_line == req_end_line
        && let Some(raw_line) = doc.text.split('\n').nth(req_start_line)
        && let Some(span) = engine.word_span_at_line(
            raw_line,
            req_start_line,
            req_start_col,
            req_end_col,
            doc.language_id.as_deref(),
        )
    {
        let suggestions = engine.suggest(&span.word, doc.language_id.as_deref(), sugg_limit);
        for (idx, sugg) in suggestions.into_iter().enumerate() {
            actions.push(json!({
                "title": format!("Change \"{}\" to \"{}\"", span.word, sugg),
                "kind": CODE_ACTION_KIND_SPELL,
                "isPreferred": idx == 0,
                "edit": {
                    "changes": {
                        uri: [{
                            "range": {
                                "start": { "line": span.line, "character": span.start_col },
                                "end": { "line": span.line, "character": span.end_col }
                            },
                            "newText": sugg
                        }]
                    }
                }
            }));
        }

        if engine.check_word(&span.word, doc.language_id.as_deref()) != LookupResult::Valid {
            push_add_word_actions(
                engine,
                &span.word,
                doc.language_id.as_deref(),
                CODE_ACTION_KIND_SPELL,
                &mut actions,
            );
        }
    }

    actions
}

fn push_add_word_actions(
    engine: &SpellEngine,
    word: &str,
    language_id: Option<&str>,
    action_kind: &str,
    actions: &mut Vec<Value>,
) {
    for dict in engine.writable_dictionaries(language_id) {
        actions.push(json!({
            "title": format!("Add \"{}\" to dictionary \"{}\"", word, dict.name),
            "kind": action_kind,
            "command": {
                "title": format!("Add to dictionary \"{}\"", dict.name),
                "command": CMD_ADD_TO_DICTIONARY,
                "arguments": [word, dict.name]
            }
        }));
    }

    actions.push(json!({
        "title": format!("Add \"{}\" to user dictionary", word),
        "kind": action_kind,
        "command": {
            "title": "Add to user dictionary",
            "command": CMD_ADD_USER_WORD,
            "arguments": [word]
        }
    }));

    if engine.workspace_root.is_some() && !engine.project_config_is_readonly() {
        let cfg_name = engine.project_config_display_name();
        actions.push(json!({
            "title": format!("Add \"{}\" to project {}", word, cfg_name),
            "kind": action_kind,
            "command": {
                "title": format!("Add to project {}", cfg_name),
                "command": CMD_ADD_PROJECT_WORD,
                "arguments": [word]
            }
        }));
    }
}

#[inline]
fn ranges_overlap(
    a_start: (usize, usize),
    a_end: (usize, usize),
    b_start: (usize, usize),
    b_end: (usize, usize),
) -> bool {
    a_start <= b_end && b_start <= a_end
}

fn publish_diagnostics<W: Write>(
    writer: &mut W,
    uri: &str,
    issues: &[SpellIssue],
    severity: u8,
) -> Result<()> {
    let diags: Vec<Value> = issues
        .iter()
        .map(|issue| {
            let msg = if issue.is_forbidden {
                format!("Forbidden word: \"{}\"", issue.word)
            } else {
                format!("Unknown word: \"{}\"", issue.word)
            };
            json!({
                "range": {
                    "start": { "line": issue.line, "character": issue.start_col },
                    "end": { "line": issue.line, "character": issue.end_col }
                },
                "severity": severity,
                "source": "vee-spell",
                "message": msg
            })
        })
        .collect();

    let notif = json!({
        "jsonrpc": "2.0",
        "method": "textDocument/publishDiagnostics",
        "params": {
            "uri": uri,
            "diagnostics": diags
        }
    });
    write_lsp_message(writer, &notif)
}

fn write_lsp_response<W: Write>(writer: &mut W, id: Value, result: Value) -> Result<()> {
    let resp = json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    });
    write_lsp_message(writer, &resp)
}

pub fn write_lsp_message<W: Write>(writer: &mut W, msg: &Value) -> Result<()> {
    let body = serde_json::to_vec(msg)?;
    write!(writer, "Content-Length: {}\r\n\r\n", body.len())?;
    writer.write_all(&body)?;
    writer.flush()?;
    Ok(())
}

pub fn read_lsp_message<R: BufRead>(reader: &mut R) -> Result<Option<Value>> {
    let mut content_length: Option<usize> = None;
    let mut header_line = String::new();

    loop {
        header_line.clear();
        let n = reader.read_line(&mut header_line)?;
        if n == 0 {
            return Ok(None);
        }
        let trimmed = header_line.trim();
        if trimmed.is_empty() {
            if content_length.is_some() {
                break;
            }
            continue;
        }
        if let Some((k, v)) = trimmed.split_once(':')
            && k.trim().eq_ignore_ascii_case("Content-Length")
        {
            content_length = Some(
                v.trim()
                    .parse::<usize>()
                    .with_context(|| format!("invalid Content-Length header: {v}"))?,
            );
        }
    }

    let len = content_length.ok_or_else(|| anyhow!("missing Content-Length header"))?;
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body)?;
    let val: Value = serde_json::from_slice(&body)?;
    Ok(Some(val))
}
