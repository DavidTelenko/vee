use super::*;

#[tokio::test]
async fn e2e_lsp_diagnostics_clear_on_save_and_undo() {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    let dir = tempdir().unwrap();
    let file = dir.path().join("lib.rs");
    std::fs::write(&file, "fn main() {}\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.spell.enabled = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    // Open via relative `./lib.rs` to also exercise path normalization
    ed.open_path("./lib.rs").await.unwrap();

    // Wire an in-process mock LSP server that checks whether the saved document contains "ERR".
    let (client_io, server_io) = tokio::io::duplex(16384);
    let (c_read, c_write) = tokio::io::split(client_io);
    let (s_read, mut s_write) = tokio::io::split(server_io);

    tokio::spawn(async move {
        let mut reader = BufReader::new(s_read);
        let mut latest_text = String::new();
        let mut latest_ver: i64 = 0;

        async fn read_msg<R: tokio::io::AsyncRead + Unpin>(
            r: &mut BufReader<R>,
        ) -> Option<serde_json::Value> {
            let mut len = None;
            let mut line = String::new();
            loop {
                line.clear();
                if r.read_line(&mut line).await.ok()? == 0 {
                    return None;
                }
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    break;
                }
                if let Some(rest) = trimmed.strip_prefix("Content-Length:") {
                    len = rest.trim().parse::<usize>().ok();
                }
            }
            let mut buf = vec![0u8; len?];
            r.read_exact(&mut buf).await.ok()?;
            serde_json::from_slice(&buf).ok()
        }

        while let Some(msg) = read_msg(&mut reader).await {
            let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
            let id = msg.get("id").and_then(|v| v.as_i64());
            match method {
                "initialize" => {
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": {
                            "capabilities": {
                                "textDocumentSync": {
                                    "openClose": true,
                                    "change": 1,
                                    "save": { "includeText": true }
                                }
                            }
                        }
                    })
                    .to_string();
                    let framed = format!("Content-Length: {}\r\n\r\n{}", resp.len(), resp);
                    s_write.write_all(framed.as_bytes()).await.unwrap();
                }
                "textDocument/didOpen" => {
                    latest_text = msg["params"]["textDocument"]["text"]
                        .as_str()
                        .unwrap_or("")
                        .to_string();
                    latest_ver = msg["params"]["textDocument"]["version"]
                        .as_i64()
                        .unwrap_or(0);
                }
                "textDocument/didChange" => {
                    latest_text = msg["params"]["contentChanges"][0]["text"]
                        .as_str()
                        .unwrap_or("")
                        .to_string();
                    latest_ver = msg["params"]["textDocument"]["version"]
                        .as_i64()
                        .unwrap_or(0);
                }
                "textDocument/didSave" => {
                    let uri = msg["params"]["textDocument"]["uri"].as_str().unwrap();
                    let text = msg["params"]
                        .get("text")
                        .and_then(|v| v.as_str())
                        .unwrap_or(&latest_text);
                    let diags = if text.contains("ERR") {
                        serde_json::json!([{
                            "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 3 } },
                            "severity": 1,
                            "message": "syntax error: ERR"
                        }])
                    } else {
                        serde_json::json!([])
                    };
                    let notif = serde_json::json!({
                        "jsonrpc": "2.0",
                        "method": "textDocument/publishDiagnostics",
                        "params": {
                            "uri": uri,
                            "version": latest_ver,
                            "diagnostics": diags
                        }
                    })
                    .to_string();
                    let framed = format!("Content-Length: {}\r\n\r\n{}", notif.len(), notif);
                    s_write.write_all(framed.as_bytes()).await.unwrap();
                }
                _ => {}
            }
        }
    });

    let client = Arc::new(LspClient::from_streams(
        "rust",
        c_write,
        c_read,
        ed.lsp_events_tx.clone(),
    ));
    client.initialize(dir.path()).await.unwrap();
    let _ = ed.lsp_events_tx.send(LspEvent::ClientReady {
        server: "rust".into(),
        root_dir: PathBuf::new(),
        language: "rust".into(),
        client,
    });
    ed.poll_lsp_events();

    // 1. Introduce an error and save -> server reports 1 error diagnostic
    send_keys(
        &mut ed,
        &[
            key('i'),
            key('E'),
            key('R'),
            key('R'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    ed.execute_ex_command("w").await;
    for _ in 0..40 {
        ed.poll_lsp_events();
        if !ed.active().diagnostics.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    assert_eq!(ed.active().diagnostics.len(), 1);
    assert_eq!(ed.active().diagnostics[0].message, "syntax error: ERR");

    // 2. Fix the error via `u` (undo) and save -> resync_after_undo must send didChange,
    //    and didSave must clear diagnostics to empty!
    send_keys(&mut ed, &[key('u')]).await;
    ed.execute_ex_command("w").await;
    for _ in 0..40 {
        ed.poll_lsp_events();
        if ed.active().diagnostics.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    assert!(
        ed.active().diagnostics.is_empty(),
        "diagnostics should be cleared after fixing via undo and saving"
    );

    // 3. Stale versioned diagnostic from an older buffer version must be ignored
    let stale_ver = (ed.active().version as i64) - 1;
    let _ = ed.lsp_events_tx.send(LspEvent::Diagnostics {
        server: "rust".into(),
        root_dir: PathBuf::new(),
        path: file.clone(),
        version: Some(stale_ver),
        diagnostics: vec![vee_lsp::LspDiagnostic::from_diagnostic(
            vee_core::Diagnostic {
                line: 0,
                col: 0,
                end_line: 0,
                end_col: 3,
                severity: DiagnosticSeverity::Error,
                message: "stale error".into(),
                source: None,
                code: None,
            },
        )],
    });
    ed.poll_lsp_events();
    assert!(
        ed.active().diagnostics.is_empty(),
        "stale versioned diagnostics must not overwrite newer buffer state"
    );
}

#[tokio::test]
async fn e2e_lsp_hover_async_and_range_cache() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    let dir = tempdir().unwrap();
    let file = dir.path().join("lib.rs");
    std::fs::write(&file, "pub fn compute_0(x: usize) -> usize { x + 1 }\n").unwrap();

    let (client_io, server_io) = tokio::io::duplex(65536);
    let (c_read, c_write) = tokio::io::split(client_io);
    let (s_read, mut s_write) = tokio::io::split(server_io);
    let hover_calls = Arc::new(AtomicUsize::new(0));
    let hover_calls_srv = hover_calls.clone();

    tokio::spawn(async move {
        let mut reader = BufReader::new(s_read);
        let mut header = String::new();
        let mut body = Vec::new();
        loop {
            let mut content_len = None;
            loop {
                header.clear();
                let Ok(n) = reader.read_line(&mut header).await else {
                    return;
                };
                if n == 0 {
                    return;
                }
                let trimmed = header.trim();
                if trimmed.is_empty() {
                    break;
                }
                if let Some(rest) = trimmed.strip_prefix("Content-Length:") {
                    content_len = rest.trim().parse::<usize>().ok();
                }
            }
            let Some(len) = content_len else { return };
            body.resize(len, 0);
            if reader.read_exact(&mut body).await.is_err() {
                return;
            }
            let Ok(msg) = serde_json::from_slice::<serde_json::Value>(&body) else {
                return;
            };
            if msg.get("method").and_then(|v| v.as_str()) == Some("textDocument/hover") {
                hover_calls_srv.fetch_add(1, Ordering::SeqCst);
                let id = msg["id"].as_i64().unwrap_or(0);
                let resp = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "contents": {
                            "kind": "markdown",
                            "value": "```rust\npub fn compute_0(x: usize) -> usize\n```"
                        },
                        "range": {
                            "start": { "line": 0, "character": 7 },
                            "end": { "line": 0, "character": 16 }
                        }
                    }
                })
                .to_string();
                let framed = format!("Content-Length: {}\r\n\r\n{}", resp.len(), resp);
                if s_write.write_all(framed.as_bytes()).await.is_err() {
                    return;
                }
                let _ = s_write.flush().await;
            }
        }
    });

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.spell.enabled = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();
    let client = Arc::new(LspClient::from_streams(
        "rust",
        c_write,
        c_read,
        ed.lsp_events_tx.clone(),
    ));
    ed.lsp_clients
        .insert(LspClientKey::new("rust", PathBuf::new()), client);

    // Move cursor onto `compute_0` (col 7)
    send_keys(&mut ed, &[key('w'), key('w')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (0, 7)
    );

    // 1. First `K` dispatches asynchronously without blocking handle_key
    ed.handle_key(KeyEvent::new(KeyCode::Char('K'), KeyModifiers::SHIFT))
        .await;
    assert!(ed.has_pending_async_work());

    for _ in 0..100 {
        ed.poll_lsp_events();
        if ed.cursor_popup.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    }
    assert!(
        ed.cursor_popup.is_some(),
        "expected async hover popup to open"
    );
    assert_eq!(hover_calls.load(Ordering::SeqCst), 1);

    // 2. Move right 3 chars (still inside HoverRange 7..16 -> col 10), dismisses popup
    send_keys(&mut ed, &[key('l'), key('l'), key('l')]).await;
    assert!(ed.cursor_popup.is_none());
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (0, 10)
    );

    // 3. Pressing `K` at col 10 hits the range-aware cache synchronously (ZERO new LSP calls!)
    ed.handle_key(KeyEvent::new(KeyCode::Char('K'), KeyModifiers::SHIFT))
        .await;
    assert!(
        ed.cursor_popup.is_some(),
        "expected instant synchronous cache hit within HoverRange"
    );
    assert!(!ed.has_pending_async_work());
    assert_eq!(hover_calls.load(Ordering::SeqCst), 1);

    // 4. Editing the buffer increments version and invalidates the cached hover
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            key('a'),
            key(' '),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            key('h'),
        ],
    )
    .await;
    assert!(
        ed.hover_cache_lookup(ed.active_buffer, ed.active().version, 0, 10)
            .is_none(),
        "editing buffer must invalidate hover cache for old version"
    );
}

#[tokio::test]
async fn jump_diagnostic_visits_same_line_and_multi_line_forward_and_backward() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("spell.txt");
    std::fs::write(&file, "first speling and typooo here\nsecond wrold line\n").unwrap();
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.spell.enabled = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // Intentionally unsorted to verify `jump_diagnostic` orders by (line, col).
    ed.active_mut().diagnostics = vec![
        vee_core::Diagnostic {
            line: 1,
            col: 7,
            end_line: 1,
            end_col: 12,
            severity: DiagnosticSeverity::Hint,
            message: "Unknown word: \"wrold\"".into(),
            source: Some("vee-spell".into()),
            code: None,
        },
        vee_core::Diagnostic {
            line: 0,
            col: 18,
            end_line: 0,
            end_col: 24,
            severity: DiagnosticSeverity::Hint,
            message: "Unknown word: \"typooo\"".into(),
            source: Some("vee-spell".into()),
            code: None,
        },
        vee_core::Diagnostic {
            line: 0,
            col: 6,
            end_line: 0,
            end_col: 13,
            severity: DiagnosticSeverity::Hint,
            message: "Unknown word: \"speling\"".into(),
            source: Some("vee-spell".into()),
            code: None,
        },
    ];

    let cur = |e: &Editor| {
        e.active()
            .cursor_line_col(e.active().cursors.primary().head)
    };
    assert_eq!(cur(&ed), (0, 0));

    // Forward visits every word including same-line diagnostics, then wraps.
    ed.jump_diagnostic(true, None);
    assert_eq!(cur(&ed), (0, 6));
    ed.jump_diagnostic(true, None);
    assert_eq!(cur(&ed), (0, 18));
    ed.jump_diagnostic(true, None);
    assert_eq!(cur(&ed), (1, 7));
    ed.jump_diagnostic(true, None);
    assert_eq!(cur(&ed), (0, 6));

    // Backward visits every word in reverse including same-line diagnostics, wrapping cleanly.
    ed.jump_diagnostic(false, None);
    assert_eq!(cur(&ed), (1, 7));
    ed.jump_diagnostic(false, None);
    assert_eq!(cur(&ed), (0, 18));
    ed.jump_diagnostic(false, None);
    assert_eq!(cur(&ed), (0, 6));
}

#[tokio::test]
async fn e2e_diagnostic_float_popup_and_double_press_focus() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("diag.rs");
    std::fs::write(&file, "let x: i32 = \"oops\";\nlet ok = 1;\n").unwrap();
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.spell.enabled = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();
    ed.last_surface_size = (80, 24);
    let orig_buf = ed.active_buffer;

    ed.active_mut().diagnostics = vec![
        vee_core::Diagnostic {
            line: 0,
            col: 13,
            end_line: 0,
            end_col: 19,
            severity: DiagnosticSeverity::Warning,
            message: "unused variable `x`".into(),
            source: Some("rustc".into()),
            code: Some("unused_variables".into()),
        },
        vee_core::Diagnostic {
            line: 0,
            col: 13,
            end_line: 0,
            end_col: 19,
            severity: DiagnosticSeverity::Error,
            message: "mismatched types: expected `i32`, found `&str` because this string literal cannot be assigned to an integer binding".into(),
            source: Some("rust-analyzer".into()),
            code: Some("E0308".into()),
        },
    ];

    // `<leader>e` opens DiagnosticFloat popup with Error sorted before Warning and wrapped text
    send_keys(&mut ed, &[key(' '), key('e')]).await;
    let popup = ed
        .cursor_popup
        .as_ref()
        .expect("diagnostic float should open");
    assert_eq!(popup.kind, CursorPopupKind::DiagnosticFloat);
    assert!(!popup.focused);
    let popup_text = ed.buffers[&popup.buffer_id].text();
    let err_idx = popup_text.find("ERROR [rust-analyzer E0308]").unwrap();
    let warn_idx = popup_text.find("WARN [rustc unused_variables]").unwrap();
    assert!(
        err_idx < warn_idx,
        "errors should be sorted before warnings"
    );
    assert!(popup_text.lines().all(|l| l.chars().count() <= 80));

    // Second `<leader>e` focuses the popup; `<Esc>` dismisses and restores parent buffer
    send_keys(&mut ed, &[key(' '), key('e')]).await;
    assert!(ed.cursor_popup.as_ref().unwrap().focused);
    assert_ne!(ed.active_buffer, orig_buf);

    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    assert!(ed.cursor_popup.is_none());
    assert_eq!(ed.active_buffer, orig_buf);

    // On a line without diagnostics, `<leader>e` shows status message and does not open popup
    send_keys(&mut ed, &[key('j'), key(' '), key('e')]).await;
    assert!(ed.cursor_popup.is_none());
    assert!(ed.status_message.contains("No diagnostics"));
}

#[tokio::test]
async fn e2e_lsp_workspace_edit_multifile_and_utf16_and_code_action_menu() {
    let dir = tempdir().unwrap();
    let f1 = dir.path().join("a.rs");
    let f2 = dir.path().join("b.rs");
    // Line 0 contains a 4-byte emoji (2 UTF-16 code units!) before `foo`
    std::fs::write(&f1, "let s = \"🦀\"; let foo = 1;\n").unwrap();
    std::fs::write(&f2, "fn use_foo() { foo }\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.spell.enabled = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    let id1 = ed.open_path(&f1).await.unwrap();

    // Compute UTF-16 column of `foo` in f1: `let s = "` (9) + `🦀` (2 UTF-16) + `"; let ` (7) = 18
    let edit = vee_lsp::WorkspaceEdit::from_file_edits(vec![
        (
            f1.clone(),
            vec![vee_lsp::LspTextEdit {
                start_line: 0,
                start_col: 18,
                end_line: 0,
                end_col: 21,
                new_text: "bar".into(),
            }],
        ),
        (
            f2.clone(),
            vec![vee_lsp::LspTextEdit {
                start_line: 0,
                start_col: 15,
                end_line: 0,
                end_col: 18,
                new_text: "bar".into(),
            }],
        ),
    ]);

    let (files, edits) = ed.apply_workspace_edit(edit, "LSP rename");
    assert_eq!((files, edits), (2, 2));
    assert_eq!(ed.buffers[&id1].text(), "let s = \"🦀\"; let bar = 1;\n");

    // Unopened file f2 was loaded as an undoable dirty buffer with the edit applied
    let id2 = ed
        .buffers
        .iter()
        .find_map(|(&id, b)| (b.kind.file_path() == Some(f2.as_path())).then_some(id))
        .expect("f2 should be loaded into buffers");
    assert_eq!(ed.buffers[&id2].text(), "fn use_foo() { bar }\n");
    assert!(ed.buffers[&id2].dirty);

    // Undo reverts f1 cleanly in 1 step
    send_keys(&mut ed, &[key('u')]).await;
    assert_eq!(ed.buffers[&id1].text(), "let s = \"🦀\"; let foo = 1;\n");

    // Code action menu navigation (`j` + `<CR>`) applies selected extract action
    ed.open_code_action_menu(
        "LSP Extract".into(),
        vec![
            (
                LspClientKey::new("rust", PathBuf::new()),
                vee_lsp::CodeActionItem {
                    title: "Extract variable".into(),
                    kind: Some("refactor.extract".into()),
                    is_preferred: false,
                    is_command: false,
                    disabled: None,
                    edit: None,
                    command: None,
                    raw: serde_json::Value::Null,
                },
            ),
            (
                LspClientKey::new("rust", PathBuf::new()),
                vee_lsp::CodeActionItem {
                    title: "Extract into function".into(),
                    kind: Some("refactor.extract".into()),
                    is_preferred: true,
                    is_command: false,
                    disabled: None,
                    edit: Some(vee_lsp::WorkspaceEdit::from_file_edits(vec![(
                        f1.clone(),
                        vec![vee_lsp::LspTextEdit {
                            start_line: 0,
                            start_col: 24,
                            end_line: 0,
                            end_col: 25,
                            new_text: "compute()".into(),
                        }],
                    )])),
                    command: None,
                    raw: serde_json::Value::Null,
                },
            ),
        ],
    );
    assert!(ed.code_action_menu.is_some());
    send_keys(
        &mut ed,
        &[key('j'), KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)],
    )
    .await;
    assert!(ed.code_action_menu.is_none());
    assert!(ed.overlay.is_none());
    assert_eq!(
        ed.buffers[&id1].text(),
        "let s = \"🦀\"; let foo = compute();\n"
    );
}

#[tokio::test]
async fn e2e_lsp_rename_uses_editable_floating_buffer_popup() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("rename.rs");
    std::fs::write(&file, "let old_name = 1;\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.spell.enabled = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    let orig_buf = ed.open_path(&file).await.unwrap();

    // Open rename buffer popup pre-filled with a short symbol "x":
    // top border must fit the full `Rename [focused]` title without truncating `focused`.
    ed.open_lsp_rename_popup("x".into());
    let mut surf = Surface::new(60, 14);
    ed.render(&mut surf);
    let rendered_rows: Vec<String> = (0..14)
        .map(|y| (0..60).map(|x| surf.cell_at(x, y).unwrap().ch).collect())
        .collect();
    assert!(
        rendered_rows.iter().any(|r| r.contains("Rename [focused]")),
        "focused rename popup must display full `Rename [focused]` title, got:\n{}",
        rendered_rows.join("\n")
    );

    // Open rename buffer popup pre-filled with "old_name"
    ed.open_lsp_rename_popup("old_name".into());
    assert_eq!(ed.mode, Mode::Insert);
    let popup = ed
        .cursor_popup
        .as_ref()
        .expect("rename popup should be open");
    assert_eq!(popup.kind, CursorPopupKind::LspRename);
    assert!(popup.focused);
    assert_ne!(ed.active_buffer, orig_buf);
    assert_eq!(ed.active().text(), "old_name");

    // Type in Insert mode
    send_keys(&mut ed, &[key('_'), key('v'), key('2')]).await;
    assert_eq!(ed.active().text(), "old_name_v2");
    assert_eq!(ed.buffers[&orig_buf].text(), "let old_name = 1;\n");

    // `<Esc>` exits Insert -> Normal mode inside the rename buffer popup (does not cancel yet)
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    assert_eq!(ed.mode, Mode::Normal);
    assert!(ed.cursor_popup.is_some());
    assert_ne!(ed.active_buffer, orig_buf);

    // Full Vim motions work inside the rename popup (`0` then `c$` -> "new_name")
    send_keys(&mut ed, &[key('0'), key('c'), key('$')]).await;
    for ch in "new_name".chars() {
        ed.handle_key(key(ch)).await;
    }
    assert_eq!(ed.active().text(), "new_name");

    // `<Esc>` to Normal then `<Esc>` again cancels and restores parent buffer
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert!(ed.cursor_popup.is_none());
    assert_eq!(ed.active_buffer, orig_buf);
    assert_eq!(ed.mode, Mode::Normal);

    // Re-open and press `<CR>` in Insert mode -> confirms and dismisses popup cleanly
    ed.open_lsp_rename_popup("old_name".into());
    send_keys(
        &mut ed,
        &[key('2'), KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)],
    )
    .await;
    assert!(ed.cursor_popup.is_none());
    assert_eq!(ed.active_buffer, orig_buf);
    assert_eq!(ed.mode, Mode::Normal);
}

#[tokio::test]
async fn e2e_lsp_display_name_and_lsp_info_popup() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("index.html");
    std::fs::write(&file, "<div>hello</div>\n").unwrap();

    let toml_src = r#"
hide_cmdline = true

[[lsp.servers.html]]
command = "vscode-html-language-server"
args = ["--stdio"]
display_name = "html-ls"

[[lsp.servers.html]]
command = "emmet-language-server"
args = ["--stdio"]
display_name = "emmet"
"#;
    let cfg = EditorConfig::from_toml_str(toml_src).unwrap();
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();
    assert!(ed.config.hide_cmdline);

    // Attach mock clients keyed by their resolved server ids (binary basenames).
    let (ac_w, _as_r) = tokio::io::duplex(4096);
    let (_as_w, ac_r) = tokio::io::duplex(4096);
    let client_a = Arc::new(LspClient::from_streams_named(
        "vscode-html-language-server",
        "html",
        ac_w,
        ac_r,
        ed.lsp_events_tx.clone(),
    ));
    let (bc_w, _bs_r) = tokio::io::duplex(4096);
    let (_bs_w, bc_r) = tokio::io::duplex(4096);
    let client_b = Arc::new(LspClient::from_streams_named(
        "emmet-language-server",
        "html",
        bc_w,
        bc_r,
        ed.lsp_events_tx.clone(),
    ));
    ed.lsp_clients.insert(
        LspClientKey::new("vscode-html-language-server", dir.path()),
        client_a,
    );
    ed.lsp_clients.insert(
        LspClientKey::new("emmet-language-server", dir.path()),
        client_b,
    );

    // 1. Lualine renders custom display_names ("html-ls" and "emmet") instead of binary names.
    let mut surface = Surface::new(100, 20);
    let _ = ed.render(&mut surface);
    let bottom_row: String = (0..100)
        .map(|x| surface.cell_at(x, 19).unwrap().ch)
        .collect();
    assert!(
        bottom_row.contains("html-ls") && bottom_row.contains("emmet"),
        "expected custom display_name in lualine, got: {bottom_row:?}"
    );
    assert!(
        !bottom_row.contains("vscode-html-language-server"),
        "did not expect raw binary name in lualine, got: {bottom_row:?}"
    );

    // 2. `:lsp info` opens a visible centered popup even when `hide_cmdline = true`,
    //    displaying custom display names, active state, and command paths.
    ed.execute_ex_command("lsp info").await;
    assert!(
        matches!(ed.overlay, Some(Overlay::Popup { ref title, .. }) if title == "LSP Info"),
        "expected LSP Info popup overlay, got: {:?}",
        ed.overlay
    );
    let mut popup_surface = Surface::new(100, 20);
    let _ = ed.render(&mut popup_surface);
    let screen: String = (0..20)
        .map(|y| {
            (0..100)
                .map(|x| popup_surface.cell_at(x, y).unwrap().ch)
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        screen.contains("LSP Info"),
        "popup title missing:\n{screen}"
    );
    assert!(screen.contains("html-ls"), "html-ls missing:\n{screen}");
    assert!(screen.contains("emmet"), "emmet missing:\n{screen}");
    assert!(
        screen.contains("[active]"),
        "active status missing:\n{screen}"
    );
    assert!(
        screen.contains("vscode-html-language-server"),
        "command path missing:\n{screen}"
    );

    // 3. Pressing `q` dismisses the `:lsp info` popup.
    send_keys(&mut ed, &[key('q')]).await;
    assert!(ed.overlay.is_none());

    // 4. Re-opening `:lsp info` and dismissing with `Esc` also works.
    ed.execute_ex_command("lsp info").await;
    assert!(matches!(ed.overlay, Some(Overlay::Popup { ref title, .. }) if title == "LSP Info"));
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    assert!(ed.overlay.is_none());

    // 5. `:lsp restart` reports custom display_names in status_message.
    ed.execute_ex_command("lsp restart").await;
    assert!(
        ed.status_message.contains("html-ls") && ed.status_message.contains("emmet"),
        "expected display names in restart message, got: {}",
        ed.status_message
    );
}

#[test]
fn lsp_language_id_maps_react_and_shell_languages() {
    assert_eq!(
        lsp_language_id(Some("tsx"), Path::new("App.tsx")),
        "typescriptreact"
    );
    assert_eq!(
        lsp_language_id(Some("jsx"), Path::new("App.jsx")),
        "javascriptreact"
    );
    assert_eq!(
        lsp_language_id(Some("javascript"), Path::new("App.jsx")),
        "javascriptreact"
    );
    assert_eq!(
        lsp_language_id(Some("typescript"), Path::new("index.ts")),
        "typescript"
    );
    assert_eq!(
        lsp_language_id(Some("bash"), Path::new("run.sh")),
        "shellscript"
    );
    assert_eq!(lsp_language_id(Some("rust"), Path::new("main.rs")), "rust");
    assert_eq!(lsp_language_id(None, Path::new("notes")), "plaintext");
}

#[tokio::test]
async fn lsp_pull_diagnostics_populate_buffer_and_external_format_error_skips_lsp_fallback() {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    let dir = tempfile::tempdir().unwrap();
    let ts_path = dir.path().join("broken.ts");
    let original = "const x: number = \"hello\";\nfunction foo( { broken\n";
    std::fs::write(&ts_path, original).unwrap();

    let (client_io, server_io) = tokio::io::duplex(16384);
    let (c_read, c_write) = tokio::io::split(client_io);
    let (s_read, mut s_write) = tokio::io::split(server_io);

    let format_called = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let format_called_srv = format_called.clone();

    tokio::spawn(async move {
        let mut reader = BufReader::new(s_read);
        loop {
            let mut header = String::new();
            let mut len = None;
            loop {
                header.clear();
                let n = reader.read_line(&mut header).await.unwrap_or(0);
                if n == 0 {
                    return;
                }
                let t = header.trim();
                if t.is_empty() {
                    break;
                }
                if let Some(rest) = t.strip_prefix("Content-Length:") {
                    len = rest.trim().parse::<usize>().ok();
                }
            }
            let Some(n) = len else {
                return;
            };
            let mut body = vec![0u8; n];
            if reader.read_exact(&mut body).await.is_err() {
                return;
            }
            let msg: serde_json::Value = serde_json::from_slice(&body).unwrap();
            let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
            let id = msg.get("id").and_then(|v| v.as_i64());
            match method {
                "initialize" => {
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": {
                            "capabilities": {
                                "documentFormattingProvider": true,
                                "diagnosticProvider": {
                                    "identifier": "typescript",
                                    "interFileDependencies": true,
                                    "workspaceDiagnostics": false
                                }
                            }
                        }
                    })
                    .to_string();
                    let framed = format!("Content-Length: {}\r\n\r\n{}", resp.len(), resp);
                    let _ = s_write.write_all(framed.as_bytes()).await;
                }
                "textDocument/diagnostic" => {
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": {
                            "kind": "full",
                            "items": [{
                                "range": {
                                    "start": { "line": 0, "character": 6 },
                                    "end": { "line": 0, "character": 7 }
                                },
                                "severity": 1,
                                "code": 2322,
                                "source": "ts",
                                "message": "Type 'string' is not assignable to type 'number'."
                            }]
                        }
                    })
                    .to_string();
                    let framed = format!("Content-Length: {}\r\n\r\n{}", resp.len(), resp);
                    let _ = s_write.write_all(framed.as_bytes()).await;
                }
                "textDocument/formatting" => {
                    format_called_srv.store(true, std::sync::atomic::Ordering::SeqCst);
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": [{
                            "range": {
                                "start": { "line": 0, "character": 0 },
                                "end": { "line": 2, "character": 0 }
                            },
                            "newText": "MANGLED_BY_LSP\n"
                        }]
                    })
                    .to_string();
                    let framed = format!("Content-Length: {}\r\n\r\n{}", resp.len(), resp);
                    let _ = s_write.write_all(framed.as_bytes()).await;
                }
                _ => {}
            }
        }
    });

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.format.enabled = true;
    cfg.format.lsp_fallback = true;
    // Configure an external formatter that exits non-zero (simulating oxfmt syntax error)
    cfg.format.formatters.insert(
        "typescript".to_string(),
        crate::config::FormatterEntryConfig {
            command: "false".to_string(),
            args: Vec::new(),
            enabled: true,
            on_save: Some(true),
            timeout_ms: Some(2000),
        },
    );
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&ts_path).await.unwrap();

    let client = Arc::new(LspClient::from_streams_named(
        "tsc",
        "typescript",
        c_write,
        c_read,
        ed.lsp_events_tx.clone(),
    ));
    client.initialize(dir.path()).await.unwrap();
    assert!(client.supports_pull_diagnostics());
    assert!(client.supports_formatting());

    // Deliver ClientReady and poll until pull diagnostics arrive
    let _ = ed.lsp_events_tx.send(LspEvent::ClientReady {
        server: "tsc".to_string(),
        root_dir: dir.path().to_path_buf(),
        language: "typescript".to_string(),
        client,
    });
    for _ in 0..40 {
        ed.poll_lsp_events();
        if !ed.active().diagnostics.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(15)).await;
    }
    assert_eq!(ed.active().diagnostics.len(), 1);
    assert_eq!(ed.active().diagnostics[0].code.as_deref(), Some("2322"));

    // Run format: external formatter (`false`) fails, must NOT fall back to LSP formatting!
    assert!(ed.format_active_buffer(false).await);
    for _ in 0..40 {
        ed.poll_lsp_events();
        if !ed.format_in_flight.contains_key(&ed.active_buffer) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(15)).await;
    }
    assert!(
        !format_called.load(std::sync::atomic::Ordering::SeqCst),
        "must not fall back to LSP formatting when configured external formatter fails"
    );
    assert_eq!(ed.active().text(), original);
}

#[tokio::test]
async fn lsp_stop_start_restart_target_and_autocomplete() {
    let dir = tempfile::tempdir().unwrap();
    let html_path = dir.path().join("page.html");
    std::fs::write(&html_path, "<div>hello</div>\n").unwrap();

    let toml_src = r#"
enable_lsp = false

[spell]
enabled = false

[[lsp.servers.html]]
command = "vscode-html-language-server"
args = ["--stdio"]
display_name = "html-ls"

[[lsp.servers.html]]
command = "emmet-language-server"
args = ["--stdio"]
display_name = "emmet"
"#;
    let cfg = EditorConfig::from_toml_str(toml_src).unwrap();
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&html_path).await.unwrap();
    let html_key = LspClientKey::new("vscode-html-language-server", dir.path());
    let emmet_key = LspClientKey::new("emmet-language-server", dir.path());
    ed.lsp_spawning.insert(html_key.clone());
    ed.lsp_spawning.insert(emmet_key.clone());

    // 1. `:lsp ` suggests info, restart, stop, start
    ed.mode = Mode::Command(CmdKind::Ex);
    ed.cmd_set_input("lsp ".into());
    ed.update_cmdline_suggestions_inner(true);
    let subs: Vec<String> = ed.cmd_suggestions.iter().map(|s| s.label.clone()).collect();
    for expected in ["info", "restart", "stop", "start"] {
        assert!(
            subs.iter().any(|s| s == expected),
            "expected '{expected}' in :lsp suggestions, got {subs:?}"
        );
    }

    // 2. `:lsp restart ` suggests both buffer LSP display names
    ed.cmd_set_input("lsp restart ".into());
    ed.update_cmdline_suggestions_inner(true);
    let targets: Vec<String> = ed.cmd_suggestions.iter().map(|s| s.label.clone()).collect();
    assert!(targets.contains(&"html-ls".to_string()), "got {targets:?}");
    assert!(targets.contains(&"emmet".to_string()), "got {targets:?}");

    // 3. `:lsp stop emmet` stops only `emmet`, leaves `html-ls` untouched
    ed.execute_ex_command("lsp stop emmet").await;
    assert!(
        ed.status_message.contains("emmet"),
        "got: {}",
        ed.status_message
    );
    assert!(!ed.lsp_spawning.contains(&emmet_key));
    assert!(ed.lsp_spawning.contains(&html_key));
    assert!(ed.lsp_manually_stopped.contains(&emmet_key));
    assert!(!ed.lsp_manually_stopped.contains(&html_key));

    // `:lsp stop ` now only suggests running servers (`html-ls`), not stopped `emmet`
    ed.cmd_set_input("lsp stop ".into());
    ed.update_cmdline_suggestions_inner(true);
    let stop_targets: Vec<String> = ed.cmd_suggestions.iter().map(|s| s.label.clone()).collect();
    assert_eq!(stop_targets, vec!["html-ls".to_string()]);

    // 4. `:lsp start emmet` clears manually_stopped and starts emmet (when enable_lsp is true)
    ed.config.enable_lsp = true;
    ed.execute_ex_command("lsp start emmet").await;
    assert!(!ed.lsp_manually_stopped.contains(&emmet_key));
    assert!(
        ed.status_message.contains("LSP starting: emmet"),
        "got: {}",
        ed.status_message
    );

    // 5. `:lsp restart html-ls` restarts only `html-ls`
    ed.execute_ex_command("lsp restart html-ls").await;
    assert_eq!(ed.status_message, "LSP restarting: html-ls");

    // 6. Unknown server reports error clearly
    ed.execute_ex_command("lsp restart nonexistent").await;
    assert!(
        ed.status_message.contains("unknown server 'nonexistent'"),
        "got: {}",
        ed.status_message
    );
}

#[tokio::test]
async fn e2e_sibling_root_markers_isolate_clients_did_open_diagnostics_and_commands() {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    let dir = tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join(".git")).unwrap();

    let nvim_dir = root.join("configs/nvim");
    let wez_dir = root.join("configs/wezterm");
    std::fs::create_dir_all(&nvim_dir).unwrap();
    std::fs::create_dir_all(&wez_dir).unwrap();
    std::fs::write(nvim_dir.join(".luarc.json"), "{}").unwrap();
    std::fs::write(wez_dir.join(".luarc.json"), "{}").unwrap();

    let nvim_file = nvim_dir.join("init.lua");
    let wez_file = wez_dir.join("wezterm.lua");
    std::fs::write(&nvim_file, "vim.opt.number = true\n").unwrap();
    std::fs::write(&wez_file, "local wezterm = require 'wezterm'\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.spell.enabled = false;
    let mut ed = Editor::new(root.to_path_buf(), cfg, LanguagesConfig::default(), false);
    let nvim_buf = ed.open_path(&nvim_file).await.unwrap();
    let wez_buf = ed.open_path(&wez_file).await.unwrap();

    // 1. Each buffer resolves to its own sibling `.luarc.json` root directory.
    let nvim_resolved = ed.resolved_servers_for_buffer(nvim_buf);
    let wez_resolved = ed.resolved_servers_for_buffer(wez_buf);
    assert_eq!(nvim_resolved.len(), 1);
    assert_eq!(wez_resolved.len(), 1);
    assert_eq!(
        nvim_resolved[0].root_dir,
        vee_lsp::normalize_root_dir(&nvim_dir)
    );
    assert_eq!(
        wez_resolved[0].root_dir,
        vee_lsp::normalize_root_dir(&wez_dir)
    );
    assert_ne!(nvim_resolved[0].key(), wez_resolved[0].key());

    // Helper spawning an in-process mock LuaLS that records opened URIs and publishes a tagged diagnostic.
    async fn spawn_mock_luals(
        root_dir: &Path,
        tag: &'static str,
        events_tx: tokio::sync::mpsc::UnboundedSender<LspEvent>,
    ) -> (
        Arc<LspClient>,
        Arc<std::sync::Mutex<Vec<String>>>,
        Arc<std::sync::Mutex<Option<String>>>,
    ) {
        let (client_io, server_io) = tokio::io::duplex(16384);
        let (c_read, c_write) = tokio::io::split(client_io);
        let (s_read, mut s_write) = tokio::io::split(server_io);
        let opened = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let init_root_uri = Arc::new(std::sync::Mutex::new(None::<String>));
        let opened_bg = opened.clone();
        let init_bg = init_root_uri.clone();

        tokio::spawn(async move {
            let mut reader = BufReader::new(s_read);
            async fn read_msg<R: tokio::io::AsyncRead + Unpin>(
                r: &mut BufReader<R>,
            ) -> Option<serde_json::Value> {
                let mut len = None;
                let mut line = String::new();
                loop {
                    line.clear();
                    if r.read_line(&mut line).await.ok()? == 0 {
                        return None;
                    }
                    let t = line.trim();
                    if t.is_empty() {
                        break;
                    }
                    if let Some(rest) = t.strip_prefix("Content-Length:") {
                        len = rest.trim().parse::<usize>().ok();
                    }
                }
                let mut buf = vec![0u8; len?];
                r.read_exact(&mut buf).await.ok()?;
                serde_json::from_slice(&buf).ok()
            }

            while let Some(msg) = read_msg(&mut reader).await {
                let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
                let id = msg.get("id").and_then(|v| v.as_i64());
                match method {
                    "initialize" => {
                        *init_bg.lock().unwrap() =
                            msg["params"]["rootUri"].as_str().map(str::to_string);
                        let resp = serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": id.unwrap(),
                            "result": { "capabilities": { "textDocumentSync": 1 } }
                        })
                        .to_string();
                        let framed = format!("Content-Length: {}\r\n\r\n{}", resp.len(), resp);
                        let _ = s_write.write_all(framed.as_bytes()).await;
                    }
                    "textDocument/didOpen" => {
                        let uri = msg["params"]["textDocument"]["uri"]
                            .as_str()
                            .unwrap()
                            .to_string();
                        opened_bg.lock().unwrap().push(uri.clone());
                        let notif = serde_json::json!({
                            "jsonrpc": "2.0",
                            "method": "textDocument/publishDiagnostics",
                            "params": {
                                "uri": uri,
                                "diagnostics": [{
                                    "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 3 } },
                                    "severity": 2,
                                    "message": format!("from {tag}")
                                }]
                            }
                        })
                        .to_string();
                        let framed = format!("Content-Length: {}\r\n\r\n{}", notif.len(), notif);
                        let _ = s_write.write_all(framed.as_bytes()).await;
                    }
                    _ => {}
                }
            }
        });

        let client = Arc::new(LspClient::from_streams_with_root(
            "lua-language-server",
            "lua",
            root_dir,
            c_write,
            c_read,
            events_tx,
        ));
        client.initialize(root_dir).await.unwrap();
        (client, opened, init_root_uri)
    }

    let (nvim_client, nvim_opened, nvim_init_uri) =
        spawn_mock_luals(&nvim_dir, "nvim-root", ed.lsp_events_tx.clone()).await;
    let (wez_client, wez_opened, wez_init_uri) =
        spawn_mock_luals(&wez_dir, "wezterm-root", ed.lsp_events_tx.clone()).await;

    assert!(
        nvim_init_uri
            .lock()
            .unwrap()
            .as_deref()
            .unwrap()
            .ends_with("/configs/nvim")
    );
    assert!(
        wez_init_uri
            .lock()
            .unwrap()
            .as_deref()
            .unwrap()
            .ends_with("/configs/wezterm")
    );

    let _ = ed.lsp_events_tx.send(LspEvent::ClientReady {
        server: "lua-language-server".into(),
        root_dir: nvim_dir.clone(),
        language: "lua".into(),
        client: nvim_client,
    });
    let _ = ed.lsp_events_tx.send(LspEvent::ClientReady {
        server: "lua-language-server".into(),
        root_dir: wez_dir.clone(),
        language: "lua".into(),
        client: wez_client,
    });

    for _ in 0..40 {
        ed.poll_lsp_events();
        if !ed.buffers[&nvim_buf].diagnostics.is_empty()
            && !ed.buffers[&wez_buf].diagnostics.is_empty()
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }

    // 2. Each sibling server ONLY received didOpen for its own project's buffer.
    {
        let n = nvim_opened.lock().unwrap();
        let w = wez_opened.lock().unwrap();
        assert_eq!(n.len(), 1, "nvim server opened wrong files: {n:?}");
        assert!(n[0].ends_with("/configs/nvim/init.lua"));
        assert_eq!(w.len(), 1, "wezterm server opened wrong files: {w:?}");
        assert!(w[0].ends_with("/configs/wezterm/wezterm.lua"));
    }

    // 3. clients_for_buffer and diagnostics are completely isolated per root.
    assert_eq!(ed.clients_for_buffer(nvim_buf).len(), 1);
    assert_eq!(
        ed.clients_for_buffer(nvim_buf)[0].0.root_dir,
        vee_lsp::normalize_root_dir(&nvim_dir)
    );
    assert_eq!(ed.clients_for_buffer(wez_buf).len(), 1);
    assert_eq!(
        ed.clients_for_buffer(wez_buf)[0].0.root_dir,
        vee_lsp::normalize_root_dir(&wez_dir)
    );
    assert_eq!(
        ed.buffers[&nvim_buf].diagnostics[0].message,
        "from nvim-root"
    );
    assert_eq!(
        ed.buffers[&wez_buf].diagnostics[0].message,
        "from wezterm-root"
    );

    // 4. `:lsp info` shows buffer's resolved root and both active sibling instances.
    ed.switch_buffer(wez_buf);
    ed.execute_ex_command("lsp info").await;
    if let Some(Overlay::Popup { lines, .. }) = &ed.overlay {
        let joined = lines.join("\n");
        assert!(
            joined.contains(&vee_lsp::normalize_root_dir(&wez_dir).display().to_string()),
            "expected wezterm root in :lsp info, got:\n{joined}"
        );
        assert!(
            joined.contains("configs/nvim") && joined.contains("configs/wezterm"),
            "expected both sibling roots in Active workspace servers, got:\n{joined}"
        );
    } else {
        panic!("expected LSP Info popup");
    }

    // 5. `:lsp stop` on wezterm stops ONLY the wezterm instance, leaving nvim running!
    ed.execute_ex_command("lsp stop").await;
    assert!(ed.clients_for_buffer(wez_buf).is_empty());
    assert_eq!(ed.clients_for_buffer(nvim_buf).len(), 1);
    assert_eq!(ed.buffers[&wez_buf].diagnostics.len(), 0);
    assert_eq!(ed.buffers[&nvim_buf].diagnostics.len(), 1);
}

#[cfg(unix)]
#[tokio::test]
async fn symlinked_project_paths_share_single_canonical_lsp_client_key() {
    let dir = tempdir().unwrap();
    let real_nvim = dir.path().join("configs/nvim");
    std::fs::create_dir_all(&real_nvim).unwrap();
    std::fs::write(real_nvim.join(".luarc.json"), "{}").unwrap();
    std::fs::write(real_nvim.join("init.lua"), "").unwrap();

    let symlink_parent = dir.path().join("dotconfig");
    std::fs::create_dir_all(&symlink_parent).unwrap();
    let link_nvim = symlink_parent.join("nvim");
    std::os::unix::fs::symlink(&real_nvim, &link_nvim).unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.spell.enabled = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    let b1 = ed.open_path(&real_nvim.join("init.lua")).await.unwrap();
    let b2 = ed.open_path(&link_nvim.join("init.lua")).await.unwrap();

    assert_eq!(
        ed.resolved_servers_for_buffer(b1)[0].key(),
        ed.resolved_servers_for_buffer(b2)[0].key()
    );
}

#[tokio::test]
async fn e2e_lsp_document_color_virtual_text_and_toml_config() {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    // 1. Pin TOML configuration parsing (table + boolean shorthand)
    let cfg_custom: EditorConfig = toml::from_str(
        r#"
        enable_lsp = false
        [listchars]
        enabled = false
        [spell]
        enabled = false
        [lsp.document_color]
        enabled = true
        style = "virtual"
        symbol = "● "
        "#,
    )
    .unwrap();
    assert!(cfg_custom.lsp.document_color.enabled);
    assert_eq!(cfg_custom.lsp.document_color.symbol, "● ");
    assert_eq!(
        cfg_custom.lsp.document_color.to_options().style,
        vee_ui::DocumentColorStyle::Virtual
    );

    let cfg_disabled: EditorConfig = toml::from_str(
        r#"
        [lsp]
        document_color = false
        "#,
    )
    .unwrap();
    assert!(!cfg_disabled.lsp.document_color.enabled);

    let dir = tempdir().unwrap();
    let css = dir.path().join("app.css");
    // Include an astral-plane emoji (`🎨`, 2 UTF-16 code units, 1 char) before `#ff0000`
    // to verify exact UTF-16 -> char column conversion!
    std::fs::write(&css, "/* 🎨 */ color: #ff0000;\n").unwrap();

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg_custom,
        LanguagesConfig::default(),
        false,
    );
    let bid = ed.open_path(&css).await.unwrap();

    let (client_io, server_io) = tokio::io::duplex(16384);
    let (c_read, c_write) = tokio::io::split(client_io);
    let (s_read, mut s_write) = tokio::io::split(server_io);

    tokio::spawn(async move {
        let mut reader = BufReader::new(s_read);
        let mut latest_text = String::new();

        async fn read_msg<R: tokio::io::AsyncRead + Unpin>(
            r: &mut BufReader<R>,
        ) -> Option<serde_json::Value> {
            let mut len = None;
            let mut line = String::new();
            loop {
                line.clear();
                if r.read_line(&mut line).await.ok()? == 0 {
                    return None;
                }
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    break;
                }
                if let Some(rest) = trimmed.strip_prefix("Content-Length:") {
                    len = rest.trim().parse::<usize>().ok();
                }
            }
            let mut buf = vec![0u8; len?];
            r.read_exact(&mut buf).await.ok()?;
            serde_json::from_slice(&buf).ok()
        }

        while let Some(msg) = read_msg(&mut reader).await {
            let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
            let id = msg.get("id").and_then(|v| v.as_i64());
            match method {
                "initialize" => {
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": {
                            "capabilities": {
                                "textDocumentSync": 1,
                                "colorProvider": true
                            }
                        }
                    })
                    .to_string();
                    let framed = format!("Content-Length: {}\r\n\r\n{}", resp.len(), resp);
                    s_write.write_all(framed.as_bytes()).await.unwrap();
                }
                "textDocument/didOpen" => {
                    latest_text = msg["params"]["textDocument"]["text"]
                        .as_str()
                        .unwrap_or("")
                        .to_string();
                }
                "textDocument/didChange" => {
                    latest_text = msg["params"]["contentChanges"][0]["text"]
                        .as_str()
                        .unwrap_or("")
                        .to_string();
                }
                "textDocument/documentColor" => {
                    let mut items = Vec::new();
                    for (line_idx, line_str) in latest_text.lines().enumerate() {
                        if let Some(byte_pos) = line_str.find("#ff0000") {
                            let start_u16: usize =
                                line_str[..byte_pos].chars().map(char::len_utf16).sum();
                            items.push(serde_json::json!({
                                "range": {
                                    "start": { "line": line_idx, "character": start_u16 },
                                    "end": { "line": line_idx, "character": start_u16 + 7 }
                                },
                                "color": { "red": 1.0, "green": 0.0, "blue": 0.0, "alpha": 1.0 }
                            }));
                        }
                        if let Some(byte_pos) = line_str.find("#00ff00") {
                            let start_u16: usize =
                                line_str[..byte_pos].chars().map(char::len_utf16).sum();
                            items.push(serde_json::json!({
                                "range": {
                                    "start": { "line": line_idx, "character": start_u16 },
                                    "end": { "line": line_idx, "character": start_u16 + 7 }
                                },
                                "color": { "red": 0.0, "green": 1.0, "blue": 0.0, "alpha": 1.0 }
                            }));
                        }
                    }
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": items
                    })
                    .to_string();
                    let framed = format!("Content-Length: {}\r\n\r\n{}", resp.len(), resp);
                    s_write.write_all(framed.as_bytes()).await.unwrap();
                }
                _ => {}
            }
        }
    });

    let client = Arc::new(LspClient::from_streams_named(
        "css",
        "css",
        c_write,
        c_read,
        ed.lsp_events_tx.clone(),
    ));
    client.initialize(dir.path()).await.unwrap();
    ed.lsp_events_tx
        .send(LspEvent::ClientReady {
            server: "css".into(),
            root_dir: PathBuf::new(),
            language: "css".into(),
            client,
        })
        .unwrap();

    // Poll until initial documentColor response arrives
    for _ in 0..40 {
        ed.poll_lsp_events();
        if !ed.buffers[&bid].document_colors.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }

    let expected_col = "/* 🎨 */ color: ".chars().count();
    assert_eq!(ed.buffers[&bid].document_colors.len(), 1);
    assert_eq!(ed.buffers[&bid].document_colors[0].col, expected_col);
    assert_eq!(ed.buffers[&bid].document_colors[0].r, 255);

    // Render and verify inline virtual swatch `● ` appears directly before `#ff0000` in red,
    // without mutating buffer text.
    let mut surface = Surface::new(80, 10);
    ed.render(&mut surface);
    let row0: String = (0..80).map(|x| surface.cell_at(x, 0).unwrap().ch).collect();
    assert!(row0.contains("color: ● #ff0000;"), "row0: {row0:?}");
    let swatch_x = row0.chars().position(|c| c == '●').unwrap() as u16;
    assert_eq!(
        surface.cell_at(swatch_x, 0).unwrap().style.fg,
        crossterm::style::Color::Rgb { r: 255, g: 0, b: 0 }
    );
    assert_eq!(ed.buffers[&bid].text(), "/* 🎨 */ color: #ff0000;\n");

    // Edit buffer to change `#ff0000` -> `#00ff00` and verify live refresh via didChange
    let pos = ed.buffers[&bid].text().find("#ff0000").unwrap();
    let char_pos = ed.buffers[&bid].rope.byte_to_char(pos);
    ed.apply_tx(
        Transaction::from_changes(vec![Change::new(char_pos, char_pos + 7, "#00ff00")]),
        "change color",
        Assoc::Before,
    );
    for _ in 0..40 {
        ed.poll_lsp_events();
        if ed.buffers[&bid]
            .document_colors
            .first()
            .is_some_and(|c| c.g == 255 && c.r == 0)
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(ed.buffers[&bid].document_colors[0].g, 255);
    assert_eq!(ed.buffers[&bid].document_colors[0].r, 0);
}

#[tokio::test]
async fn e2e_lsp_code_actions_tsc_integer_codes_per_server_isolation_and_source_actions() {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    let dir = tempdir().unwrap();
    let ts_file = dir.path().join("app.ts");
    std::fs::write(
        &ts_file,
        "import { unused } from \"./helper\";\nconst x = greet(\"hi\");\n",
    )
    .unwrap();
    let ts_uri = url::Url::from_file_path(&ts_file).unwrap().to_string();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.spell.enabled = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    let bid = ed.open_path(&ts_file).await.unwrap();

    // Server 1: strict `tsc`-like pull-diagnostics server requiring integer `code: 2304`,
    // verbatim `data`, and NO foreign diagnostics from other servers.
    let (tsc_c_io, tsc_s_io) = tokio::io::duplex(16384);
    let (tsc_c_read, tsc_c_write) = tokio::io::split(tsc_c_io);
    let (tsc_s_read, mut tsc_s_write) = tokio::io::split(tsc_s_io);
    let ts_uri_clone = ts_uri.clone();
    tokio::spawn(async move {
        let mut reader = BufReader::new(tsc_s_read);
        while let Some(msg) = {
            let mut cl = None;
            loop {
                let mut h = String::new();
                if reader.read_line(&mut h).await.unwrap_or(0) == 0 {
                    break;
                }
                let t = h.trim();
                if t.is_empty() {
                    break;
                }
                if let Some(rest) = t.strip_prefix("Content-Length:") {
                    cl = rest.trim().parse::<usize>().ok();
                }
            }
            if let Some(len) = cl {
                let mut body = vec![0u8; len];
                reader
                    .read_exact(&mut body)
                    .await
                    .ok()
                    .map(|_| serde_json::from_slice::<serde_json::Value>(&body).unwrap())
            } else {
                None
            }
        } {
            let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
            let id = msg.get("id").and_then(|v| v.as_i64());
            match method {
                "initialize" => {
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": {
                            "capabilities": {
                                "diagnosticProvider": { "identifier": "typescript" },
                                "codeActionProvider": {
                                    "codeActionKinds": [
                                        "quickfix",
                                        "source.organizeImports",
                                        "source.fixAll"
                                    ]
                                }
                            }
                        }
                    })
                    .to_string();
                    let framed = format!("Content-Length: {}\r\n\r\n{}", resp.len(), resp);
                    tsc_s_write.write_all(framed.as_bytes()).await.unwrap();
                }
                "textDocument/diagnostic" => {
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": {
                            "kind": "full",
                            "items": [{
                                "range": {
                                    "start": { "line": 1, "character": 10 },
                                    "end": { "line": 1, "character": 15 }
                                },
                                "severity": 1,
                                "code": 2304,
                                "source": "ts",
                                "message": "Cannot find name 'greet'.",
                                "data": { "fix": "import-greet" }
                            }]
                        }
                    })
                    .to_string();
                    let framed = format!("Content-Length: {}\r\n\r\n{}", resp.len(), resp);
                    tsc_s_write.write_all(framed.as_bytes()).await.unwrap();
                }
                "textDocument/codeAction" => {
                    let ctx = &msg["params"]["context"];
                    assert_eq!(ctx["triggerKind"], serde_json::json!(1));
                    let diags = ctx["diagnostics"].as_array().unwrap();
                    let is_source = ctx
                        .get("only")
                        .and_then(|v| v.as_array())
                        .is_some_and(|a| a.iter().any(|x| x == "source"));

                    // Must NEVER receive foreign server diagnostics
                    assert!(
                        diags.iter().all(|d| d["source"] == "ts"),
                        "tsc received non-ts diagnostic: {diags:?}"
                    );

                    let result = if is_source {
                        serde_json::json!([
                            {
                                "title": "Organize Imports",
                                "kind": "source.organizeImports",
                                "edit": {
                                    "changes": {
                                        ts_uri_clone.clone(): [{
                                            "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 1, "character": 0 } },
                                            "newText": ""
                                        }]
                                    }
                                }
                            },
                            {
                                "title": "Irrelevant quickfix ignored by client filter",
                                "kind": "quickfix"
                            }
                        ])
                    } else {
                        // Strict tsc check: only return quickfix if integer code 2304 + data arrived intact
                        let has_ts_2304 = diags.iter().any(|d| {
                            d["code"].as_i64() == Some(2304) && d["data"]["fix"] == "import-greet"
                        });
                        if has_ts_2304 {
                            serde_json::json!([{
                                "title": "Update import from \"./helper\"",
                                "kind": "quickfix",
                                "isPreferred": true,
                                "edit": {
                                    "changes": {
                                        ts_uri_clone.clone(): [{
                                            "range": { "start": { "line": 0, "character": 15 }, "end": { "line": 0, "character": 15 } },
                                            "newText": ", greet"
                                        }]
                                    }
                                }
                            }])
                        } else {
                            serde_json::json!([])
                        }
                    };
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": result
                    })
                    .to_string();
                    let framed = format!("Content-Length: {}\r\n\r\n{}", resp.len(), resp);
                    tsc_s_write.write_all(framed.as_bytes()).await.unwrap();
                }
                _ => {}
            }
        }
    });

    // Server 2: second attached server (e.g. linter) with its own string-code diagnostic on line 1
    let (lint_c_io, lint_s_io) = tokio::io::duplex(16384);
    let (lint_c_read, lint_c_write) = tokio::io::split(lint_c_io);
    let (lint_s_read, mut lint_s_write) = tokio::io::split(lint_s_io);
    tokio::spawn(async move {
        let mut reader = BufReader::new(lint_s_read);
        while let Some(msg) = {
            let mut cl = None;
            loop {
                let mut h = String::new();
                if reader.read_line(&mut h).await.unwrap_or(0) == 0 {
                    break;
                }
                let t = h.trim();
                if t.is_empty() {
                    break;
                }
                if let Some(rest) = t.strip_prefix("Content-Length:") {
                    cl = rest.trim().parse::<usize>().ok();
                }
            }
            if let Some(len) = cl {
                let mut body = vec![0u8; len];
                reader
                    .read_exact(&mut body)
                    .await
                    .ok()
                    .map(|_| serde_json::from_slice::<serde_json::Value>(&body).unwrap())
            } else {
                None
            }
        } {
            let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
            let id = msg.get("id").and_then(|v| v.as_i64());
            match method {
                "initialize" => {
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": {
                            "capabilities": {
                                "codeActionProvider": true
                            }
                        }
                    })
                    .to_string();
                    let framed = format!("Content-Length: {}\r\n\r\n{}", resp.len(), resp);
                    lint_s_write.write_all(framed.as_bytes()).await.unwrap();
                }
                "textDocument/codeAction" => {
                    let ctx = &msg["params"]["context"];
                    let diags = ctx["diagnostics"].as_array().unwrap();
                    assert!(
                        diags.iter().all(|d| d["source"] == "mock-lint"),
                        "linter must only receive its own diagnostics, got: {diags:?}"
                    );
                    let is_source = ctx
                        .get("only")
                        .and_then(|v| v.as_array())
                        .is_some_and(|a| a.iter().any(|x| x == "source"));
                    let result = if is_source {
                        serde_json::json!([])
                    } else {
                        serde_json::json!([{
                            "title": "Disable lint rule",
                            "kind": "quickfix"
                        }])
                    };
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": result
                    })
                    .to_string();
                    let framed = format!("Content-Length: {}\r\n\r\n{}", resp.len(), resp);
                    lint_s_write.write_all(framed.as_bytes()).await.unwrap();
                }
                _ => {}
            }
        }
    });

    let tsc_client = Arc::new(LspClient::from_streams_named(
        "tsc",
        "typescript",
        tsc_c_write,
        tsc_c_read,
        ed.lsp_events_tx.clone(),
    ));
    tsc_client.initialize(dir.path()).await.unwrap();
    let lint_client = Arc::new(LspClient::from_streams_named(
        "mock-lint",
        "typescript",
        lint_c_write,
        lint_c_read,
        ed.lsp_events_tx.clone(),
    ));
    lint_client.initialize(dir.path()).await.unwrap();

    ed.lsp_clients
        .insert(LspClientKey::new("tsc", PathBuf::new()), tsc_client);
    ed.lsp_clients
        .insert(LspClientKey::new("mock-lint", PathBuf::new()), lint_client);

    // Seed only mock-lint's diagnostic; tsc has NOT pulled diagnostics yet — lsp_code_actions
    // must automatically pull fresh diagnostics for tsc before querying codeAction!
    ed.lsp_events_tx
        .send(LspEvent::Diagnostics {
            server: "mock-lint".into(),
            root_dir: PathBuf::new(),
            path: ts_file.clone(),
            version: Some(ed.buffers[&bid].version as i64),
            diagnostics: vec![vee_lsp::LspDiagnostic {
                diagnostic: vee_core::Diagnostic {
                    line: 1,
                    col: 0,
                    end_line: 1,
                    end_col: 5,
                    severity: DiagnosticSeverity::Warning,
                    message: "lint warning".into(),
                    source: Some("mock-lint".into()),
                    code: Some("no-foo".into()),
                },
                raw: serde_json::json!({
                    "range": { "start": { "line": 1, "character": 0 }, "end": { "line": 1, "character": 5 } },
                    "severity": 2,
                    "code": "no-foo",
                    "source": "mock-lint",
                    "message": "lint warning"
                }),
            }],
        })
        .unwrap();
    ed.poll_lsp_events();

    // Move cursor to line 1 (`const x = greet("hi");`) and press `<leader>ca`
    send_keys(&mut ed, &[key('j'), key(' '), key('c'), key('a')]).await;

    let menu = ed
        .code_action_menu
        .as_ref()
        .expect("code action menu should open with actions from both servers");
    assert_eq!(menu.items.len(), 2);
    // Preferred tsc quickfix is sorted first
    assert_eq!(menu.items[0].1.title, "Update import from \"./helper\"");
    assert_eq!(menu.items[1].1.title, "Disable lint rule");

    // Multi-server overlay includes server attribution tags
    if let Some(Overlay::Popup { lines, .. }) = &ed.overlay {
        assert!(lines[0].contains("(tsc)"), "line 0: {}", lines[0]);
        assert!(lines[1].contains("(mock-lint)"), "line 1: {}", lines[1]);
    } else {
        panic!("expected code action popup overlay");
    }

    // Press Enter to apply preferred tsc quickfix
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)],
    )
    .await;
    assert_eq!(
        ed.buffers[&bid].text(),
        "import { unused, greet } from \"./helper\";\nconst x = greet(\"hi\");\n"
    );

    // Command completion for `:lsp action ` surfaces advertised kinds
    ed.mode = Mode::Command(CmdKind::Ex);
    ed.cmd_set_input("lsp action ".into());
    ed.update_cmdline_suggestions_inner(true);
    assert!(
        ed.cmd_suggestions
            .iter()
            .any(|s| s.label == "source.organizeImports"),
        "expected source.organizeImports in :lsp action completion, got: {:?}",
        ed.cmd_suggestions
    );
    ed.mode = Mode::Normal;

    // `:lsp action source` filters out the non-source quickfix client-side and auto-applies
    // the sole matching `source.organizeImports` action!
    ed.execute_ex_command("lsp action source").await;
    assert_eq!(ed.buffers[&bid].text(), "const x = greet(\"hi\");\n");
}

#[tokio::test]
async fn e2e_lsp_code_actions_resolve_disabled_raw_command_visual_line_and_ordered_doc_changes() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    let dir = tempdir().unwrap();
    let src_file = dir.path().join("mod.rs");
    let created_file = dir.path().join("extracted.rs");
    std::fs::write(&src_file, "fn main() {\n    let a = 1;\n}\n").unwrap();
    let src_uri = url::Url::from_file_path(&src_file).unwrap().to_string();
    let created_uri = url::Url::from_file_path(&created_file).unwrap().to_string();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.spell.enabled = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    let bid = ed.open_path(&src_file).await.unwrap();

    let resolved_called = Arc::new(AtomicBool::new(false));
    let resolved_called_srv = resolved_called.clone();
    let cmd_called = Arc::new(AtomicBool::new(false));
    let cmd_called_srv = cmd_called.clone();

    let (c_io, s_io) = tokio::io::duplex(16384);
    let (c_read, c_write) = tokio::io::split(c_io);
    let (s_read, mut s_write) = tokio::io::split(s_io);

    let src_uri_srv = src_uri.clone();
    let created_uri_srv = created_uri.clone();
    tokio::spawn(async move {
        let mut reader = BufReader::new(s_read);
        while let Some(msg) = {
            let mut cl = None;
            loop {
                let mut h = String::new();
                if reader.read_line(&mut h).await.unwrap_or(0) == 0 {
                    break;
                }
                let t = h.trim();
                if t.is_empty() {
                    break;
                }
                if let Some(rest) = t.strip_prefix("Content-Length:") {
                    cl = rest.trim().parse::<usize>().ok();
                }
            }
            if let Some(len) = cl {
                let mut body = vec![0u8; len];
                reader
                    .read_exact(&mut body)
                    .await
                    .ok()
                    .map(|_| serde_json::from_slice::<serde_json::Value>(&body).unwrap())
            } else {
                None
            }
        } {
            let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
            let id = msg.get("id").and_then(|v| v.as_i64());
            match method {
                "initialize" => {
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": {
                            "capabilities": {
                                "codeActionProvider": { "resolveProvider": true }
                            }
                        }
                    })
                    .to_string();
                    let framed = format!("Content-Length: {}\r\n\r\n{}", resp.len(), resp);
                    s_write.write_all(framed.as_bytes()).await.unwrap();
                }
                "textDocument/codeAction" => {
                    let range = &msg["params"]["range"];
                    // VisualLine selection on line 1 must cover full line (0..14)
                    let is_full_line1 = range["start"]["line"] == 1
                        && range["start"]["character"] == 0
                        && range["end"]["line"] == 1
                        && range["end"]["character"].as_u64().unwrap_or(0) >= 14;
                    let result = if is_full_line1 {
                        serde_json::json!([
                            {
                                "title": "Move to new file (lazy resolve)",
                                "kind": "refactor.extract",
                                "isPreferred": true,
                                "data": { "target": "extracted.rs" }
                            },
                            {
                                "title": "Raw server command",
                                "command": "mock.apply",
                                "arguments": ["ok"]
                            },
                            {
                                "title": "Unavailable action",
                                "kind": "refactor",
                                "disabled": { "reason": "Cannot extract empty selection" }
                            }
                        ])
                    } else {
                        serde_json::json!([])
                    };
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": result
                    })
                    .to_string();
                    let framed = format!("Content-Length: {}\r\n\r\n{}", resp.len(), resp);
                    s_write.write_all(framed.as_bytes()).await.unwrap();
                }
                "codeAction/resolve" => {
                    // Must NEVER be called for raw Command items!
                    assert_eq!(msg["params"]["title"], "Move to new file (lazy resolve)");
                    resolved_called_srv.store(true, Ordering::SeqCst);
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": {
                            "title": "Move to new file (lazy resolve)",
                            "kind": "refactor.extract",
                            "edit": {
                                "documentChanges": [
                                    {
                                        "kind": "create",
                                        "uri": created_uri_srv.clone(),
                                        "options": { "overwrite": true }
                                    },
                                    {
                                        "textDocument": { "uri": created_uri_srv.clone(), "version": null },
                                        "edits": [{
                                            "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } },
                                            "newText": "pub const A: i32 = 1;\n"
                                        }]
                                    },
                                    {
                                        "textDocument": { "uri": src_uri_srv.clone(), "version": null },
                                        "edits": [{
                                            "range": { "start": { "line": 1, "character": 4 }, "end": { "line": 1, "character": 14 } },
                                            "newText": "let a = A;"
                                        }]
                                    }
                                ]
                            }
                        }
                    })
                    .to_string();
                    let framed = format!("Content-Length: {}\r\n\r\n{}", resp.len(), resp);
                    s_write.write_all(framed.as_bytes()).await.unwrap();
                }
                "workspace/executeCommand" => {
                    assert_eq!(msg["params"]["command"], "mock.apply");
                    cmd_called_srv.store(true, Ordering::SeqCst);
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": null
                    })
                    .to_string();
                    let framed = format!("Content-Length: {}\r\n\r\n{}", resp.len(), resp);
                    s_write.write_all(framed.as_bytes()).await.unwrap();
                }
                _ => {}
            }
        }
    });

    let client = Arc::new(LspClient::from_streams_named(
        "rust",
        "rust",
        c_write,
        c_read,
        ed.lsp_events_tx.clone(),
    ));
    client.initialize(dir.path()).await.unwrap();
    ed.lsp_clients
        .insert(LspClientKey::new("rust", PathBuf::new()), client);

    // 1. VisualLine (`V`) on line 1 + `<leader>ca` -> selects full line 1
    send_keys(&mut ed, &[key('j'), key('V'), key(' '), key('c'), key('a')]).await;
    let menu = ed.code_action_menu.as_ref().expect("menu should open");
    assert_eq!(menu.items.len(), 3);
    // Disabled item sorted last
    assert_eq!(menu.items[2].1.title, "Unavailable action");

    // Selecting disabled item #3 reports reason without crashing or resolving
    send_keys(&mut ed, &[key('3')]).await;
    assert!(ed.status_message.contains("Cannot extract empty selection"));
    assert!(!resolved_called.load(Ordering::SeqCst));

    // 2. Re-open and select raw Command (#2) -> executes command directly WITHOUT calling resolve
    send_keys(&mut ed, &[key('V'), key(' '), key('c'), key('a')]).await;
    send_keys(&mut ed, &[key('2')]).await;
    assert!(cmd_called.load(Ordering::SeqCst));
    assert!(!resolved_called.load(Ordering::SeqCst));

    // 3. Re-open and select lazy-resolved action (#1) -> Create runs BEFORE TextEdits on new file!
    send_keys(&mut ed, &[key('V'), key(' '), key('c'), key('a')]).await;
    send_keys(&mut ed, &[key('1')]).await;
    assert!(resolved_called.load(Ordering::SeqCst));
    assert!(created_file.exists());
    let created_buf = ed
        .buffers
        .values()
        .find(|b| {
            b.kind
                .file_path()
                .is_some_and(|p| p == created_file.as_path())
        })
        .expect("newly created file should be opened with applied text edits");
    assert_eq!(created_buf.text(), "pub const A: i32 = 1;\n");
    assert_eq!(ed.buffers[&bid].text(), "fn main() {\n    let a = A;\n}\n");

    // 4. EOF line out-of-bounds edit (no trailing newline) appends cleanly at EOF
    let eof_file = dir.path().join("eof.txt");
    std::fs::write(&eof_file, "line1\nline2").unwrap();
    let eof_bid = ed.open_path(&eof_file).await.unwrap();
    ed.apply_workspace_edit(
        vee_lsp::WorkspaceEdit::from_file_edits(vec![(
            eof_file.clone(),
            vec![vee_lsp::LspTextEdit {
                start_line: 2,
                start_col: 0,
                end_line: 2,
                end_col: 0,
                new_text: "\nline3".into(),
            }],
        )]),
        "EOF append",
    );
    assert_eq!(ed.buffers[&eof_bid].text(), "line1\nline2\nline3");
}

#[tokio::test]
async fn e2e_lsp_ts_optional_chaining_completion_tab_cycle_abort_and_additional_edits() {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    let dir = tempfile::tempdir().unwrap();
    let ts_file = dir.path().join("app.ts");
    std::fs::write(
        &ts_file,
        "const namespace = 1;\ndeclare const user: { id: number } | undefined;\n\n",
    )
    .unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&ts_file).await.unwrap();

    let (client_io, server_io) = tokio::io::duplex(16384);
    let (c_read, c_write) = tokio::io::split(client_io);
    let (s_read, mut s_write) = tokio::io::split(server_io);

    let saw_utf16_col_18 = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let saw_utf16_col_18_srv = saw_utf16_col_18.clone();

    tokio::spawn(async move {
        let mut reader = BufReader::new(s_read);
        let mut latest_text = String::new();
        while let Some(msg) = {
            let mut cl = None;
            loop {
                let mut h = String::new();
                if reader.read_line(&mut h).await.unwrap_or(0) == 0 {
                    break;
                }
                let t = h.trim();
                if t.is_empty() {
                    break;
                }
                if let Some(rest) = t.strip_prefix("Content-Length:") {
                    cl = rest.trim().parse::<usize>().ok();
                }
            }
            if let Some(len) = cl {
                let mut body = vec![0u8; len];
                reader
                    .read_exact(&mut body)
                    .await
                    .ok()
                    .map(|_| serde_json::from_slice::<serde_json::Value>(&body).unwrap())
            } else {
                None
            }
        } {
            let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
            let id = msg.get("id").and_then(|v| v.as_i64());
            match method {
                "initialize" => {
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": {
                            "capabilities": {
                                "completionProvider": { "triggerCharacters": ["."] }
                            }
                        }
                    })
                    .to_string();
                    let framed = format!("Content-Length: {}\r\n\r\n{}", resp.len(), resp);
                    s_write.write_all(framed.as_bytes()).await.unwrap();
                }
                "textDocument/didOpen" => {
                    if let Some(t) = msg
                        .pointer("/params/textDocument/text")
                        .and_then(|v| v.as_str())
                    {
                        latest_text = t.to_string();
                    }
                }
                "textDocument/didChange" => {
                    if let Some(t) = msg
                        .pointer("/params/contentChanges/0/text")
                        .and_then(|v| v.as_str())
                    {
                        latest_text = t.to_string();
                    }
                }
                "textDocument/completion" => {
                    let line = msg["params"]["position"]["line"].as_u64().unwrap_or(0) as usize;
                    let col = msg["params"]["position"]["character"].as_u64().unwrap_or(0) as usize;
                    let line_text = latest_text.lines().nth(line).unwrap_or("");
                    let items = if line_text.contains('😀') {
                        if col == 18 {
                            saw_utf16_col_18_srv.store(true, std::sync::atomic::Ordering::SeqCst);
                        }
                        serde_json::json!([{
                            "label": "opt?",
                            "kind": 5,
                            "filterText": ".opt",
                            "insertText": "?.opt",
                            "textEdit": {
                                "range": {
                                    "start": { "line": line, "character": 17 },
                                    "end": { "line": line, "character": col }
                                },
                                "newText": "?.opt"
                            }
                        }])
                    } else if line_text.starts_with("imp") {
                        serde_json::json!([{
                            "label": "ImportedHelper",
                            "kind": 3,
                            "insertText": "ImportedHelper",
                            "additionalTextEdits": [{
                                "range": {
                                    "start": { "line": 0, "character": 0 },
                                    "end": { "line": 0, "character": 0 }
                                },
                                "newText": "import { ImportedHelper } from './helper';\n"
                            }]
                        }])
                    } else if let Some(dot_pos) = line_text.rfind('.') {
                        serde_json::json!([
                            {
                                "label": "name?",
                                "kind": 5,
                                "filterText": ".name",
                                "insertText": "?.name",
                                "textEdit": {
                                    "range": {
                                        "start": { "line": line, "character": dot_pos },
                                        "end": { "line": line, "character": col }
                                    },
                                    "newText": "?.name"
                                }
                            },
                            {
                                "label": "foo-bar?",
                                "kind": 5,
                                "filterText": ".foo-bar",
                                "insertText": "?.[\"foo-bar\"]",
                                "textEdit": {
                                    "range": {
                                        "start": { "line": line, "character": dot_pos },
                                        "end": { "line": line, "character": dot_pos + 1 }
                                    },
                                    "newText": "?.[\"foo-bar\"]"
                                }
                            }
                        ])
                    } else {
                        serde_json::json!([])
                    };
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": { "isIncomplete": false, "items": items }
                    })
                    .to_string();
                    let framed = format!("Content-Length: {}\r\n\r\n{}", resp.len(), resp);
                    s_write.write_all(framed.as_bytes()).await.unwrap();
                }
                _ => {}
            }
        }
    });

    let client = Arc::new(LspClient::from_streams_named(
        "typescript",
        "typescript",
        c_write,
        c_read,
        ed.lsp_events_tx.clone(),
    ));
    client.initialize(dir.path()).await.unwrap();
    ed.lsp_clients
        .insert(LspClientKey::new("typescript", PathBuf::new()), client);

    async fn wait_for_lsp_cmp(ed: &mut Editor, expected_label: &str) {
        for _ in 0..50 {
            ed.poll_lsp_events();
            if ed
                .cmp
                .as_ref()
                .is_some_and(|c| c.items.iter().any(|it| it.label == expected_label))
            {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!(
            "timed out waiting for LSP cmp item `{expected_label}`, got: {:?}",
            ed.cmp
                .as_ref()
                .map(|c| c.items.iter().map(|i| &i.label).collect::<Vec<_>>())
        );
    }

    // 1. Type `user.` and press `<Tab>` -> must produce `user?.["foo-bar"]`, NEVER `user.?.["foo-bar"]`!
    send_keys(&mut ed, &[key('G'), key('o')]).await;
    for ch in "user.".chars() {
        ed.handle_key(key(ch)).await;
    }
    wait_for_lsp_cmp(&mut ed, "foo-bar?").await;
    let foo_idx = ed
        .cmp
        .as_ref()
        .unwrap()
        .items
        .iter()
        .position(|i| i.label == "foo-bar?")
        .unwrap();
    ed.cmp.as_mut().unwrap().selected = foo_idx;
    ed.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE))
        .await;
    assert_eq!(
        ed.active().rope.line(3).to_string().trim_end(),
        "user?.[\"foo-bar\"]"
    );

    // 2. Type `user.na` -> LSP `name?` (replaces `.na`) + buffer `namespace` (replaces `na`).
    // Cycle `<Down>` -> `user.namespace` (preserves `.`), `<Up>` -> `user?.name`, `<C-e>` -> `user.na`,
    // then re-trigger and `<Tab>` -> `user?.name`.
    ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        .await;
    for ch in "user.na".chars() {
        ed.handle_key(key(ch)).await;
    }
    wait_for_lsp_cmp(&mut ed, "name?").await;
    assert_eq!(ed.cmp.as_ref().unwrap().items[0].label, "name?");
    assert_eq!(ed.cmp.as_ref().unwrap().items[1].label, "namespace");

    ed.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE))
        .await;
    assert_eq!(
        ed.active().rope.line(4).to_string().trim_end(),
        "user.namespace",
        "<Down> to buffer item must preserve preceding dot"
    );
    ed.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE))
        .await;
    assert_eq!(
        ed.active().rope.line(4).to_string().trim_end(),
        "user?.name",
        "<Up> back to LSP optional item must replace `.namespace` with `?.name`"
    );
    ed.handle_key(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL))
        .await;
    assert_eq!(
        ed.active().rope.line(4).to_string().trim_end(),
        "user.na",
        "<C-e> abort must restore original `.na`"
    );
    ed.trigger_cmp(true).await;
    wait_for_lsp_cmp(&mut ed, "name?").await;
    ed.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE))
        .await;
    assert_eq!(
        ed.active().rope.line(4).to_string().trim_end(),
        "user?.name"
    );

    // 3. UTF-16 line with emoji (`const s = '😀'; u.`): sends UTF-16 col 18 and `<Tab>` produces `u?.opt`
    ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        .await;
    for ch in "const s = '😀'; u.".chars() {
        ed.handle_key(key(ch)).await;
    }
    wait_for_lsp_cmp(&mut ed, "opt?").await;
    assert!(
        saw_utf16_col_18.load(std::sync::atomic::Ordering::SeqCst),
        "completion request must send UTF-16 character column (18), not char column (17)"
    );
    ed.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE))
        .await;
    assert_eq!(
        ed.active().rope.line(5).to_string().trim_end(),
        "const s = '😀'; u?.opt"
    );

    // 4. `additionalTextEdits` applies on `<Tab>` confirm (inserting import at line 0)
    ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        .await;
    for ch in "imp".chars() {
        ed.handle_key(key(ch)).await;
    }
    wait_for_lsp_cmp(&mut ed, "ImportedHelper").await;
    ed.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE))
        .await;
    assert!(
        ed.active()
            .text()
            .starts_with("import { ImportedHelper } from './helper';\n"),
        "additionalTextEdits must apply on confirm, got:\n{}",
        ed.active().text()
    );
}

#[tokio::test]
async fn lsp_buffer_cache_reuses_and_invalidates_and_idle_poll_skips_redraw() {
    let dir = tempdir().unwrap();
    let rs = dir.path().join("main.rs");
    std::fs::write(&rs, "fn main() {}\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg.clone(),
        LanguagesConfig::default(),
        false,
    );
    let bid = ed.open_path(&rs).await.unwrap();

    // First resolution populates cache; repeated lookups reuse it without changing entries.
    let first = ed.resolved_servers_for_buffer(bid);
    assert!(ed.lsp_buffer_cache.borrow().contains_key(&bid));
    let second = ed.resolved_servers_for_buffer(bid);
    assert_eq!(first, second);

    // Changing filetype invalidates/recomputes the cache key for the buffer.
    ed.set_active_filetype("python");
    let third = ed.resolved_servers_for_buffer(bid);
    assert_ne!(first, third);
    assert_eq!(
        ed.lsp_buffer_cache
            .borrow()
            .get(&bid)
            .and_then(|c| c.language.as_deref()),
        Some("python")
    );

    // apply_config clears the cache cleanly.
    ed.apply_config(cfg, LanguagesConfig::default());
    assert!(ed.lsp_buffer_cache.borrow().is_empty());

    // Idle poll returns false and no timer is due once rendered.
    let mut surface = Surface::new(80, 24);
    let _ = ed.render(&mut surface);
    assert!(!ed.poll_lsp_events());
    assert!(!ed.has_due_render_timer());

    // Expired yank highlight marks a render timer as due until render clears it.
    ed.yank_highlight = Some((
        bid,
        vec![(0, 2)],
        std::time::Instant::now() - std::time::Duration::from_millis(10),
    ));
    assert!(ed.has_due_render_timer());
    let _ = ed.render(&mut surface);
    assert!(!ed.has_due_render_timer());
}
