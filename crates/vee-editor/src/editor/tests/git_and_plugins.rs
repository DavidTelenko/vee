use super::*;

#[tokio::test]
async fn e2e_simultaneous_multicursor_and_nonlinear_undotree() {
    let dir = tempdir().unwrap();
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );

    // Load initial buffer with 3 occurrences of "foo"
    let id = ed.create_buffer(BufferKind::Scratch("mc".into()), "foo bar foo baz foo");
    ed.switch_buffer(id);

    // Add 2 more cursors on the other "foo" occurrences using <C-n> <C-n>
    send_keys(&mut ed, &[ctrl('n'), ctrl('n')]).await;
    assert_eq!(ed.active().cursors.len(), 3);

    // Simultaneously replace all 3 "foo"s with "rust" using `ciw` + typing + Esc
    send_keys(
        &mut ed,
        &[
            key('c'),
            key('i'),
            key('w'),
            key('r'),
            key('u'),
            key('s'),
            key('t'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), "rust bar rust baz rust");

    // Collapse cursors with <Esc>
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    assert_eq!(ed.active().cursors.len(), 1);

    // Undo the entire grouped "rust" insert back to "foo bar foo baz foo" and create a divergent branch
    send_keys(
        &mut ed,
        &[
            key('u'),
            key('a'),
            key('X'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert!(ed.active().text().contains("fXoo"));

    // Non-linear time-travel with `g-` jumps back to the "rust" branch!
    send_keys(&mut ed, &[key('g'), key('-')]).await;
    assert_eq!(ed.active().text(), "rust bar rust baz rust");

    // Open :undotree buffer and verify it renders as a real buffer
    ed.execute_ex_command("undotree").await;
    assert!(matches!(ed.active().kind, BufferKind::UndoTree { .. }));
    assert!(ed.active().text().contains("Undotree"));
}

#[tokio::test]
async fn e2e_spider_hop_and_zen_signcolumn() {
    let dir = tempdir().unwrap();
    let runtime_cfg_path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../defaults/config.toml");
    let mut cfg = EditorConfig::from_file(&runtime_cfg_path).unwrap();
    cfg.enable_lsp = false;
    assert!(cfg.spider.enabled);
    assert!(cfg.spider.subword_movement);
    assert!(!cfg.spider.skip_insignificant_punctuation);
    assert!(cfg.hop.enabled);
    assert_eq!(cfg.hop.keys, "qazwsxedcrfvtgbyhnujmikolp");
    assert!(cfg.zen.show_signcolumn);

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    let id = ed.create_buffer(
        BufferKind::Scratch("plugins".into()),
        "let myCamelCase = foo_bar;\nsecondLine targetWord",
    );
    ed.switch_buffer(id);

    // 1. Spider motions: `w` moves "let" -> "my" -> "Camel" -> "Case"
    send_keys(&mut ed, &[key('w')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (0, 4)
    );
    send_keys(&mut ed, &[key('w')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (0, 6)
    );
    send_keys(&mut ed, &[key('w')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (0, 11)
    );
    send_keys(&mut ed, &[key('b')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (0, 6)
    );
    // Spider operator-pending `dw` deletes only "Camel" subword
    send_keys(&mut ed, &[key('d'), key('w')]).await;
    assert!(ed.active().text().starts_with("let myCase = foo_bar;"));

    // 2. Hop camelCase (`sd`) activates hints, renders them onto Surface, and jumps on label key!
    send_keys(&mut ed, &[key('s'), key('d')]).await;
    assert!(ed.hop.is_some());
    let target_label = ed
        .hop
        .as_ref()
        .unwrap()
        .targets
        .iter()
        .find(|t| t.line == 1 && t.col == 11) // "target"
        .expect("expected hop target at 'targetWord'")
        .label
        .clone();

    let mut surface = Surface::new(80, 10);
    ed.render(&mut surface);
    let first_ch = target_label.chars().next().unwrap();
    // signcolumn(2) + no linenr(0) + col(11) = x 13, line 1 = y 1
    assert_eq!(surface.cell_at(13, 1).unwrap().ch, first_ch);

    for ch in target_label.chars() {
        send_keys(&mut ed, &[key(ch)]).await;
    }
    assert!(ed.hop.is_none());
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (1, 11)
    );

    // 3. Hop line (`sl`) jumps to line 0
    send_keys(&mut ed, &[key('s'), key('l')]).await;
    let line0_label = ed
        .hop
        .as_ref()
        .unwrap()
        .targets
        .iter()
        .find(|t| t.line == 0)
        .unwrap()
        .label
        .clone();
    for ch in line0_label.chars() {
        send_keys(&mut ed, &[key(ch)]).await;
    }
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        0
    );

    // 4. Hop char1 (`sf` + 'W') jumps to 'W' in "targetWord"
    send_keys(&mut ed, &[key('s'), key('f'), key('W')]).await;
    let w_label = ed
        .hop
        .as_ref()
        .unwrap()
        .targets
        .iter()
        .find(|t| t.line == 1 && t.col == 17)
        .unwrap()
        .label
        .clone();
    for ch in w_label.chars() {
        send_keys(&mut ed, &[key(ch)]).await;
    }
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (1, 17)
    );

    // 5. Zen mode is enabled by default and keeps left virtual text (git status sign) visible on Surface!
    ed.active_mut()
        .git_signs
        .insert(0, vee_core::GitSignKind::Added);
    assert!(ed.zen_mode);
    assert!(ed.config.show_signcolumn);
    assert!(!ed.config.show_line_numbers);
    let mut zen_surface = Surface::new(80, 10);
    ed.render(&mut zen_surface);
    assert_eq!(zen_surface.cell_at(0, 0).unwrap().ch, '+');
    ed.toggle_zen_mode();
    assert!(!ed.zen_mode);
    ed.toggle_zen_mode();
    assert!(ed.zen_mode);
}

#[tokio::test]
async fn e2e_gitsigns_refresh_when_index_changes_while_buffer_hidden() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    vee_git::run_git(root, &["init"]).unwrap();
    vee_git::run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
    vee_git::run_git(root, &["config", "user.name", "Vee Test"]).unwrap();
    let file = root.join("main.rs");
    std::fs::write(&file, "fn main() {}\n").unwrap();
    vee_git::run_git(root, &["add", "."]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "init"]).unwrap();
    std::fs::write(&file, "fn main() {}\nfn extra() {}\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(root.to_path_buf(), cfg, LanguagesConfig::default(), false);
    let id = ed.open_path(&file).await.unwrap();
    assert!(!ed.buffers[&id].git_signs.is_empty());

    // Hide the buffer (without waiting for the 1s tick), commit outside, then re-open.
    ed.execute_ex_command("git").await;
    vee_git::run_git(root, &["commit", "-am", "extra"]).unwrap();
    ed.open_path(&file).await.unwrap();
    assert!(
        ed.buffers[&id].git_signs.is_empty(),
        "stale gitsigns linger after commit + open_path: {:?}",
        ed.buffers[&id].git_signs
    );

    // Make another edit, hide via switch_buffer, commit, then return via switch_buffer.
    std::fs::write(&file, "fn main() {}\nfn extra() {}\nfn more() {}\n").unwrap();
    ed.reload_buffer(id, true);
    assert!(!ed.buffers[&id].git_signs.is_empty());
    let scratch = ed.create_buffer(BufferKind::Scratch("other".into()), "");
    ed.switch_buffer(scratch);
    vee_git::run_git(root, &["commit", "-am", "more"]).unwrap();
    ed.switch_buffer(id);
    assert!(
        ed.buffers[&id].git_signs.is_empty(),
        "stale gitsigns linger after commit + switch_buffer: {:?}",
        ed.buffers[&id].git_signs
    );
}

#[tokio::test]
async fn e2e_gitsigns_hidden_in_gitignored_files_and_dirs() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    vee_git::run_git(root, &["init"]).unwrap();
    vee_git::run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
    vee_git::run_git(root, &["config", "user.name", "Vee Test"]).unwrap();
    std::fs::write(root.join(".gitignore"), "*.log\nbuild/\n").unwrap();
    vee_git::run_git(root, &["add", ".gitignore"]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "init"]).unwrap();

    let ignored_file = root.join("app.log");
    std::fs::write(&ignored_file, "log1\nlog2\n").unwrap();
    let ignored_dir_file = root.join("build").join("out.txt");
    std::fs::create_dir_all(ignored_dir_file.parent().unwrap()).unwrap();
    std::fs::write(&ignored_dir_file, "artifact\n").unwrap();
    let untracked_file = root.join("notes.txt");
    std::fs::write(&untracked_file, "hello\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(root.to_path_buf(), cfg, LanguagesConfig::default(), false);

    let log_id = ed.open_path(&ignored_file).await.unwrap();
    assert!(
        ed.buffers[&log_id].git_signs.is_empty(),
        "gitignored file must not show gitsigns: {:?}",
        ed.buffers[&log_id].git_signs
    );

    let dir_id = ed.open_path(&ignored_dir_file).await.unwrap();
    assert!(
        ed.buffers[&dir_id].git_signs.is_empty(),
        "file in gitignored directory must not show gitsigns: {:?}",
        ed.buffers[&dir_id].git_signs
    );

    // Editing the ignored buffer must also keep gitsigns empty.
    send_keys(
        &mut ed,
        &[
            key('i'),
            key('x'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert!(
        ed.buffers[&dir_id].git_signs.is_empty(),
        "editing ignored buffer must not create gitsigns"
    );

    // Normal untracked file still displays Added gitsigns.
    let untracked_id = ed.open_path(&untracked_file).await.unwrap();
    assert_eq!(
        ed.buffers[&untracked_id].git_signs.get(&0),
        Some(&vee_core::GitSignKind::Added)
    );
}

#[tokio::test]
async fn e2e_fugitive_cc_requires_staged_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    vee_git::run_git(root, &["init"]).unwrap();
    vee_git::run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
    vee_git::run_git(root, &["config", "user.name", "Vee Test"]).unwrap();
    let file = root.join("main.rs");
    std::fs::write(&file, "fn main() {}\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.which_key.delay_ms = 0;
    let mut ed = Editor::new(root.to_path_buf(), cfg, LanguagesConfig::default(), false);
    ed.open_path(&file).await.unwrap();
    ed.execute_ex_command("git").await;
    assert!(matches!(ed.active().kind, BufferKind::GitStatus(_)));

    // With nothing staged, `cc` must NOT open a GitCommit buffer
    send_keys(&mut ed, &[key('c'), key('c')]).await;
    assert!(matches!(ed.active().kind, BufferKind::GitStatus(_)));
    assert!(ed.status_message.contains("nothing staged"));

    // Stage the untracked file with `s`, then `cc` spawns an async `git commit` job
    send_keys(&mut ed, &[key('s')]).await;
    send_keys(&mut ed, &[key('c'), key('c')]).await;
    assert!(ed.has_active_git_jobs());
    ed.wait_for_git_jobs().await;
}

#[tokio::test]
async fn e2e_fugitive_push_and_which_key() {
    let remote_dir = tempfile::tempdir().unwrap();
    let local_dir = tempfile::tempdir().unwrap();
    let remote = remote_dir.path();
    let root = local_dir.path();

    vee_git::run_git(remote, &["init", "--bare"]).unwrap();
    vee_git::run_git(root, &["init"]).unwrap();
    vee_git::run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
    vee_git::run_git(root, &["config", "user.name", "Vee Test"]).unwrap();
    vee_git::run_git(root, &["remote", "add", "origin", remote.to_str().unwrap()]).unwrap();

    let file = root.join("hello.txt");
    std::fs::write(&file, "v1\n").unwrap();
    vee_git::run_git(root, &["add", "hello.txt"]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "first commit"]).unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.which_key.delay_ms = 0;
    let mut ed = Editor::new(root.to_path_buf(), cfg, LanguagesConfig::default(), false);
    ed.open_path(&file).await.unwrap();
    ed.execute_ex_command("git").await;
    assert!(matches!(ed.active().kind, BufferKind::GitStatus(_)));
    assert!(ed.active().text().contains("Unpushed"));

    // 1. Pressing `p` opens `+Fugitive Push` which-key guide
    send_keys(&mut ed, &[key('p')]).await;
    let wk = ed.active_which_key().expect("p should show which-key");
    assert!(wk.title.contains("+Fugitive Push"));
    assert!(wk.items.iter().any(|i| i.key == "p" && i.desc == "Push"));
    assert!(wk.items.iter().any(|i| i.key == "u"));

    // 2. Completing with `u` (`pu`) starts async push with live indicator, then reloads status buffer
    send_keys(&mut ed, &[key('u')]).await;
    assert!(
        ed.is_git_push_in_flight(),
        "push should start asynchronously with in-flight indicator"
    );
    assert!(
        ed.git_push_indicator()
            .is_some_and(|s| s.to_lowercase().contains("push")),
        "push indicator should be active while pushing"
    );
    ed.wait_for_git_push().await;
    assert!(!ed.is_git_push_in_flight());
    assert!(
        ed.status_message.starts_with("git push"),
        "unexpected status after pu: {}",
        ed.status_message
    );
    assert!(
        !ed.active().text().contains("Unpushed"),
        "status buffer should refresh after push:\n{}",
        ed.active().text()
    );

    // 3. Make a second commit, refresh, then `pp` pushes asynchronously and reloads status buffer
    std::fs::write(&file, "v2\n").unwrap();
    vee_git::run_git(root, &["add", "hello.txt"]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "second commit"]).unwrap();
    send_keys(&mut ed, &[key('R')]).await;
    assert!(ed.active().text().contains("Unpushed"));

    send_keys(&mut ed, &[key('p'), key('p')]).await;
    assert!(ed.is_git_push_in_flight());
    ed.wait_for_git_push().await;
    assert!(
        ed.status_message.starts_with("git push"),
        "unexpected status after pp: {}",
        ed.status_message
    );
    assert!(!ed.active().text().contains("Unpushed"));

    // 3b. `:Git push` also pushes asynchronously, reloads unfocused Fugitive buffer, and does NOT replace it
    std::fs::write(&file, "v3\n").unwrap();
    vee_git::run_git(root, &["add", "hello.txt"]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "third commit"]).unwrap();
    send_keys(&mut ed, &[key('R')]).await;
    let status_buf_id = ed.active_buffer;
    assert!(ed.buffers[&status_buf_id].text().contains("Unpushed"));
    // Focus the window below before running `:Git push`
    let mut surf = Surface::new(100, 30);
    ed.render(&mut surf);
    ed.execute_ex_command("git push").await;
    assert!(ed.is_git_push_in_flight());
    ed.wait_for_git_push().await;
    assert!(matches!(
        ed.buffers[&status_buf_id].kind,
        BufferKind::GitStatus(_)
    ));
    assert!(
        !ed.buffers[&status_buf_id].text().contains("Unpushed"),
        "status buffer should reload after :Git push:\n{}",
        ed.buffers[&status_buf_id].text()
    );

    // 4. `p?` opens Push help popup, Esc closes it
    send_keys(&mut ed, &[key('p'), key('?')]).await;
    assert!(matches!(ed.overlay, Some(Overlay::Popup { .. })));
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    assert!(ed.overlay.is_none());

    // 5. `p<Space>` populates `:git push ` on command line
    send_keys(&mut ed, &[key('p'), key(' ')]).await;
    assert!(matches!(ed.mode, Mode::Command(CmdKind::Ex)));
    assert_eq!(ed.cmd_input, "git push ");
}

#[tokio::test]
async fn e2e_fugitive_open_file_replaces_buffer_below() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    vee_git::run_git(root, &["init"]).unwrap();
    vee_git::run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
    vee_git::run_git(root, &["config", "user.name", "Vee Test"]).unwrap();

    let file_a = root.join("a.txt");
    let file_b = root.join("b.txt");
    std::fs::write(&file_a, "alpha\n").unwrap();
    std::fs::write(&file_b, "beta\n").unwrap();
    vee_git::run_git(root, &["add", "a.txt"]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "add a"]).unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.which_key.delay_ms = 0;
    let mut ed = Editor::new(root.to_path_buf(), cfg, LanguagesConfig::default(), false);
    ed.open_path(&file_a).await.unwrap();
    assert_eq!(ed.windows.window_count(), 1);

    // Open Fugitive in top split (now 2 windows: top = GitStatus, bottom = a.txt)
    ed.execute_ex_command("git").await;
    assert_eq!(ed.windows.window_count(), 2);
    let fugitive_win = ed.windows.active;
    let fugitive_buf = ed.active_buffer;
    assert!(matches!(ed.active().kind, BufferKind::GitStatus(_)));

    let mut surf = Surface::new(100, 30);
    ed.render(&mut surf);

    // Cursor starts on untracked `b.txt`; press Enter to open it
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)],
    )
    .await;

    // Window count MUST remain 2 (did not add a new split)
    assert_eq!(ed.windows.window_count(), 2);
    // Active window is now the window below, showing `b.txt`
    assert_ne!(ed.windows.active, fugitive_win);
    assert_eq!(ed.active().kind.file_path(), Some(file_b.as_path()));
    // Top window still holds the Fugitive GitStatus buffer
    assert_eq!(ed.windows.windows[&fugitive_win].buffer, fugitive_buf);
}

#[tokio::test]
async fn e2e_fugitive_edit_command_refreshes_current_view() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    vee_git::run_git(root, &["init"]).unwrap();
    vee_git::run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
    vee_git::run_git(root, &["config", "user.name", "Vee Test"]).unwrap();

    let file_a = root.join("a.txt");
    std::fs::write(&file_a, "alpha\n").unwrap();
    vee_git::run_git(root, &["add", "a.txt"]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "add a"]).unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(root.to_path_buf(), cfg, LanguagesConfig::default(), false);
    ed.open_path(&file_a).await.unwrap();

    // 1. Open Fugitive status window
    ed.execute_ex_command("git").await;
    let fugitive_buf = ed.active_buffer;
    assert!(matches!(ed.active().kind, BufferKind::GitStatus(_)));
    assert!(!ed.active().text().contains("new_file.txt"));

    // Make external repo changes, then issue `:e` in the Fugitive status window
    std::fs::write(root.join("new_file.txt"), "hello\n").unwrap();
    std::fs::write(&file_a, "alpha\nbeta\n").unwrap();
    ed.execute_ex_command("e").await;

    assert_eq!(ed.active_buffer, fugitive_buf);
    let status_text = ed.active().text();
    assert!(
        status_text.contains("new_file.txt"),
        "Expected `:e` to refresh GitStatus with new untracked file:\n{status_text}"
    );
    assert!(
        status_text.contains("a.txt"),
        "Expected `:e` to refresh GitStatus with modified file:\n{status_text}"
    );
    assert_eq!(ed.status_message, "Refreshed git status");

    // Stage externally and verify `:e!` refreshes as well
    vee_git::run_git(root, &["add", "new_file.txt"]).unwrap();
    ed.execute_ex_command("e!").await;
    assert!(ed.active().text().contains("Staged (1)"));

    // 2. Open `:Git diff` and verify `:e` updates the diff view in place
    ed.execute_ex_command("git diff").await;
    let diff_buf = ed.active_buffer;
    assert!(matches!(ed.active().kind, BufferKind::GitDiff { .. }));
    assert!(ed.active().text().contains("+beta"));

    std::fs::write(&file_a, "alpha\ngamma\n").unwrap();
    ed.execute_ex_command("e").await;
    assert_eq!(ed.active_buffer, diff_buf);
    let diff_text = ed.active().text();
    assert!(
        diff_text.contains("+gamma") && !diff_text.contains("+beta"),
        "Expected `:e` to refresh GitDiff:\n{diff_text}"
    );
}

#[tokio::test]
async fn e2e_fugitive_full_workflow_and_highlighting() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    vee_git::run_git(root, &["init"]).unwrap();
    vee_git::run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
    vee_git::run_git(root, &["config", "user.name", "Vee Test"]).unwrap();
    vee_git::run_git(
        root,
        &["remote", "add", "origin", "git@github.com:example/repo.git"],
    )
    .unwrap();

    let file = root.join("main.rs");
    std::fs::write(&file, "fn main() {\n    println!(\"hello\");\n}\n").unwrap();

    let mut ed = Editor::new(
        root.to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // 1. `:Git` opens highlighted status buffer positioned on untracked file
    ed.execute_ex_command("git").await;
    assert!(matches!(ed.active().kind, BufferKind::GitStatus(_)));
    assert!(ed.active().text().contains("Head:"));
    assert!(ed.active().text().contains("Help: g?"));
    assert!(ed.active().text().contains("Untracked (1)"));
    assert!(!ed.active().highlights.is_empty());
    assert!(
        ed.active()
            .highlights
            .iter()
            .any(|h| h.capture == "fugitive.heading.untracked")
    );

    // 2. `g?` opens Fugitive help popup, Esc closes it
    send_keys(&mut ed, &[key('g'), key('?')]).await;
    assert!(matches!(ed.overlay, Some(Overlay::Popup { .. })));
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    assert!(ed.overlay.is_none());

    // 3. `s` stages untracked file -> moves to Staged (1)
    send_keys(&mut ed, &[key('s')]).await;
    assert!(ed.active().text().contains("Staged (1)"));
    assert!(
        ed.active()
            .highlights
            .iter()
            .any(|h| h.capture == "fugitive.heading.staged")
    );

    // 4. Commit staged file via `:Git commit -m "initial commit"` (async runner auto-closes output split)
    ed.execute_ex_command("git commit -m \"initial commit\"")
        .await;
    ed.wait_for_git_jobs().await;
    // Stays in status buffer with commit in Recent/Unpushed
    assert!(matches!(ed.active().kind, BufferKind::GitStatus(_)));

    // 5. Modify file, refresh (`R`), expand inline diff (`=`), verify diff highlights, stash (`czz`) & pop (`czp`)
    std::fs::write(&file, "fn main() {\n    println!(\"world\");\n}\n").unwrap();
    send_keys(&mut ed, &[key('R')]).await;
    assert!(ed.active().text().contains("Unstaged (1)"));
    send_keys(&mut ed, &[key('g'), key('U')]).await;
    send_keys(&mut ed, &[key('=')]).await;
    assert!(ed.active().text().contains("+    println!(\"world\");"));
    assert!(
        ed.active()
            .highlights
            .iter()
            .any(|h| h.capture == "diff.plus")
    );
    assert!(
        ed.active()
            .highlights
            .iter()
            .any(|h| h.capture == "diff.minus")
    );

    // Stash push (`czz`) and verify Stashes (1) appears
    send_keys(&mut ed, &[key('c'), key('z'), key('z')]).await;
    assert!(ed.active().text().contains("Stashes (1)"));

    // Stash pop (`czp`) restores Unstaged (1)
    send_keys(&mut ed, &[key('c'), key('z'), key('p')]).await;
    assert!(ed.active().text().contains("Unstaged (1)"));

    // 6. Test `:Git diff`, `:Git blame`, `:Git log`, `:Git grep`, `:Git edit`, `:Git! browse`
    ed.open_path(&file).await.unwrap();
    ed.execute_ex_command("git diff").await;
    assert!(matches!(ed.active().kind, BufferKind::GitDiff { .. }));
    assert!(
        ed.active()
            .highlights
            .iter()
            .any(|h| h.capture == "diff.plus")
    );

    ed.open_path(&file).await.unwrap();
    ed.execute_ex_command("git blame").await;
    assert!(matches!(ed.active().kind, BufferKind::GitBlame { .. }));
    assert!(!ed.active().highlights.is_empty());

    ed.execute_ex_command("git log").await;
    assert!(matches!(ed.active().kind, BufferKind::GitLog { .. }));
    assert!(
        ed.active()
            .highlights
            .iter()
            .any(|h| h.capture == "fugitive.hash")
    );

    ed.execute_ex_command("git grep println").await;
    assert!(matches!(ed.active().kind, BufferKind::GitGrep { .. }));
    assert!(ed.active().text().contains("main.rs:"));
    assert!(!ed.active().highlights.is_empty());

    ed.open_path(&file).await.unwrap();
    ed.execute_ex_command("git edit HEAD:%").await;
    assert!(matches!(ed.active().kind, BufferKind::GitObject { .. }));
    assert!(ed.active().text().contains("println!(\"hello\")"));

    ed.open_path(&file).await.unwrap();
    ed.execute_ex_command("git! browse").await;
    assert!(
        ed.status_message
            .contains("https://github.com/example/repo/blob/")
    );

    // 7. Legacy `G<command>` and capitalized `Git` aliases are removed; only `:git <command>` is accepted
    for removed in [
        "Git",
        "G",
        "Gstatus",
        "Gdiff",
        "Gdiffsplit",
        "Gblame",
        "Gwrite",
        "GBrowse",
    ] {
        ed.execute_ex_command(removed).await;
        assert_eq!(
            ed.status_message,
            format!("Not an editor command: {removed}")
        );
    }
    send_keys(&mut ed, &[key(':'), key('g')]).await;
    assert!(ed.cmd_suggestions.iter().any(|s| s.label == "git"));
    assert!(!ed.cmd_suggestions.iter().any(|s| s.label == "Git"));
    assert!(!ed.cmd_suggestions.iter().any(|s| s.label == "G"));
    assert!(!ed.cmd_suggestions.iter().any(|s| s.label == "Gdiff"));
    assert!(!ed.cmd_suggestions.iter().any(|s| s.label == "Gblame"));
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
}

#[tokio::test]
async fn e2e_zen_mode_hides_invisible_symbols() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("spaces.txt");
    std::fs::write(&file, "a b  \n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.listchars.enabled = true;
    cfg.zen.start_enabled = true;

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();
    assert!(ed.zen_mode);
    assert!(!ed.config.listchars.enabled);

    // In zen mode, spaces are rendered as plain ' ', not '·'
    let mut zen_surface = Surface::new(40, 10);
    ed.render(&mut zen_surface);
    let row0: String = (0..20)
        .map(|x| zen_surface.cell_at(x, 0).map(|c| c.ch).unwrap_or(' '))
        .collect();
    assert!(
        !row0.contains('·'),
        "zen mode should hide listchars: {row0:?}"
    );

    // Toggle zen mode OFF -> listchars are restored and '·' is rendered
    ed.toggle_zen_mode();
    assert!(!ed.zen_mode);
    assert!(ed.config.listchars.enabled);
    let mut non_zen_surface = Surface::new(40, 10);
    ed.render(&mut non_zen_surface);
    let row0_off: String = (0..20)
        .map(|x| non_zen_surface.cell_at(x, 0).map(|c| c.ch).unwrap_or(' '))
        .collect();
    assert!(
        row0_off.contains('·'),
        "non-zen mode should show listchars: {row0_off:?}"
    );
}

#[tokio::test]
async fn e2e_nvim_surround_add_delete_change_visual_insert_and_keybinds() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("surround.txt");
    std::fs::write(&file, "hello world\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.spider.enabled = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // 1. `ysiw"` -> `"hello" world`
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('w'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('"'), KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), "\"hello\" world\n");

    // 2. `csj'` using custom alias `j` from surround.lua -> `'hello' world`
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('\''), KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), "'hello' world\n");

    // 3. `cs'(` adds padded parens -> `( hello ) world`
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('\''), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('('), KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), "( hello ) world\n");

    // 4. `ds(` removes parens AND inner padding -> `hello world`
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('('), KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), "hello world\n");

    // 5. `yss]` surrounds entire line -> `[hello world]`
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char(']'), KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), "[hello world]\n");

    // 6. `dsr` (alias `r` -> `]`) -> `hello world`
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), "hello world\n");

    // 7. Visual `viws"` -> `"hello" world`
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('w'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('"'), KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), "\"hello\" world\n");

    // 8. Insert `<C-g>s)` inserts `()` with cursor inside
    let file2 = dir.path().join("ins.txt");
    std::fs::write(&file2, "").unwrap();
    ed.open_path(&file2).await.unwrap();
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL),
            KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char(')'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), "(x)");

    // 9. Verify bundled `defaults/config.toml` parses cleanly with surround keybindings & aliases
    let ref_path =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../defaults/config.toml");
    let parsed = EditorConfig::from_file(&ref_path).expect("defaults/config.toml must parse");
    assert!(parsed.surround.enabled);
    assert!(parsed.surround.char_aliases().contains_key(&'j'));
}

#[tokio::test]
async fn config_driven_keybindings_and_automatic_which_key_discovery() {
    let dir = tempdir().unwrap();
    let toml_cfg = r#"
[which_key]
enabled = true
delay_ms = 0

[which_key.groups]
"<leader>m" = "Custom Menu"

[keys.normal]
j = "no_op"
"<leader>sf" = "no_op"
"<leader>sk" = "find_files"
"<leader>ma" = "save_if_modified"
"#;
    let mut cfg = EditorConfig::from_toml_str(toml_cfg).unwrap();
    cfg.enable_lsp = false;

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    let id = ed.create_buffer(BufferKind::Scratch("wk".into()), "line1\nline2\nline3\n");
    ed.switch_buffer(id);

    // 1. Disabling `j` via `"no_op"` proves there is NO hardcoded fallback in normal.rs
    send_keys(&mut ed, &[key('j')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        0,
        "unbound/no_op 'j' must not fall back to hardcoded movement"
    );

    // 2. Which-key automatically discovers actual bound keys under `<leader>s`:
    //    `f` (set to no_op) is hidden, `k` (rebound to find_files) is shown!
    send_keys(&mut ed, &[key(' '), key('s')]).await;
    let wk_s = ed
        .active_which_key()
        .expect("which-key popup should appear for <leader>s");
    assert!(wk_s.title.contains("+Search"));
    assert!(
        !wk_s.items.iter().any(|it| it.key == "f"),
        "disabled key 'f' must not appear in which-key"
    );
    assert!(
        wk_s.items
            .iter()
            .any(|it| it.key == "k" && it.desc == "Find files"),
        "rebound key 'k' -> Find files must be automatically discovered by which-key"
    );
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;

    // 3. Custom prefix `<leader>m` automatically shows in `<leader>` with its configured group name
    send_keys(&mut ed, &[key(' ')]).await;
    let wk_leader = ed
        .active_which_key()
        .expect("which-key popup should appear for <leader>");
    assert!(
        wk_leader
            .items
            .iter()
            .any(|it| it.key == "m" && it.is_group && it.desc == "+Custom Menu"),
        "custom group '<leader>m' must appear in <leader> which-key"
    );
    send_keys(&mut ed, &[key('m')]).await;
    let wk_m = ed
        .active_which_key()
        .expect("which-key popup should appear for <leader>m");
    assert!(wk_m.title.contains("+Custom Menu"));
    assert!(
        wk_m.items
            .iter()
            .any(|it| it.key == "a" && it.desc == "Save buffer")
    );
}

#[tokio::test]
async fn e2e_surround_change_highlights_delimiters() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("cs_hl.txt");
    std::fs::write(&file, "\"hello\" world\n").unwrap();

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    ed.config.show_line_numbers = false;
    ed.config.show_signcolumn = false;
    ed.open_path(&file).await.unwrap();
    // Move cursor inside the quotes (onto 'h', col 1)
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE)],
    )
    .await;

    // Press `cs"` — should enter SurroundChangeRepl and highlight both `"` cells (col 0 and col 6)
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('"'), KeyModifiers::NONE),
        ],
    )
    .await;
    assert!(matches!(ed.pending, Pending::SurroundChangeRepl { .. }));

    let mut surface = Surface::new(80, 24);
    ed.render(&mut surface);
    assert_eq!(
        surface.cell_at(0, 0).unwrap().style,
        ed.theme.statusline_mode_visual,
        "opening quote should be highlighted during cs"
    );
    assert_eq!(
        surface.cell_at(6, 0).unwrap().style,
        ed.theme.statusline_mode_visual,
        "closing quote should be highlighted during cs"
    );
    assert_ne!(
        surface.cell_at(2, 0).unwrap().style,
        ed.theme.statusline_mode_visual,
        "inner text should not be highlighted during cs"
    );

    // Press `'` to complete the change — highlight should clear and quotes should become `'`
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Char('\''), KeyModifiers::NONE)],
    )
    .await;
    assert_eq!(ed.active().text(), "'hello' world\n");
    assert_eq!(ed.pending, Pending::None);
    ed.render(&mut surface);
    assert_ne!(
        surface.cell_at(0, 0).unwrap().style,
        ed.theme.statusline_mode_visual
    );
    assert_ne!(
        surface.cell_at(6, 0).unwrap().style,
        ed.theme.statusline_mode_visual
    );

    // Press `cs)` when there are no parentheses — should exit immediately to Pending::None
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char(')'), KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.pending, Pending::None);
}

#[tokio::test]
async fn e2e_hop_works_with_default_config_and_surround_enabled() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("hop_default.txt");
    std::fs::write(&file, "alpha beta gamma\ndelta epsilon\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    assert!(cfg.hop.enabled);
    assert!(cfg.surround.enabled);

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // `sd` in Normal mode must activate hop word hints (not be shadowed by SurroundVisual)
    send_keys(&mut ed, &[key('s'), key('d')]).await;
    assert!(
        ed.hop.is_some(),
        "sd should start hop word session with default config"
    );
    let label = ed
        .hop
        .as_ref()
        .unwrap()
        .targets
        .iter()
        .find(|t| t.line == 1 && t.col == 6)
        .expect("epsilon should have a hop target")
        .label
        .clone();
    for ch in label.chars() {
        send_keys(&mut ed, &[key(ch)]).await;
    }
    assert!(ed.hop.is_none());
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (1, 6)
    );

    // `sf` in Normal mode must enter HopChar1
    send_keys(&mut ed, &[key('s'), key('f')]).await;
    assert_eq!(ed.pending, Pending::HopChar1 { for_visual: false });
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;

    // `sl` in Normal mode must activate hop line hints
    send_keys(&mut ed, &[key('s'), key('l')]).await;
    assert!(ed.hop.is_some(), "sl should start hop line session");
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;

    // `s` in Visual mode must still trigger surround visual (`viws"`)
    send_keys(&mut ed, &[key('v'), key('i'), key('w'), key('s'), key('"')]).await;
    assert!(ed.active().text().contains("\"epsilon\""));
}

#[tokio::test]
async fn e2e_window_splits_undotree_left_and_fugitive_top() {
    let dir = tempdir().unwrap();
    let file_a = dir.path().join("a.txt");
    let file_b = dir.path().join("b.txt");
    std::fs::write(&file_a, "alpha\n").unwrap();
    std::fs::write(&file_b, "beta\n").unwrap();

    // Initialize a tiny git repo so Fugitive works
    let _ = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(dir.path())
        .status();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    let id_a = ed.open_path(&file_a).await.unwrap();
    let mut surf = Surface::new(100, 30);
    ed.render(&mut surf);

    // 1. `<C-w>v` creates a vertical split and focuses the new right pane
    send_keys(&mut ed, &[ctrl('w'), key('v')]).await;
    assert_eq!(ed.windows.window_count(), 2);
    let id_b = ed.open_path(&file_b).await.unwrap();
    assert_eq!(ed.active_buffer, id_b);
    ed.render(&mut surf);

    // `gh` focuses left pane (id_a); `gl` focuses right pane (id_b)
    send_keys(&mut ed, &[key('g'), key('h')]).await;
    assert_eq!(ed.active_buffer, id_a);
    send_keys(&mut ed, &[key('g'), key('l')]).await;
    assert_eq!(ed.active_buffer, id_b);

    // `:q` closes the active split without quitting the editor
    ed.execute_ex_command("q").await;
    assert!(!ed.should_quit);
    assert_eq!(ed.windows.window_count(), 1);
    assert_eq!(ed.active_buffer, id_a);

    // 2. `<leader>u` opens Undotree in a vertical split on the left
    send_keys(&mut ed, &[key(' '), key('u')]).await;
    assert_eq!(ed.windows.window_count(), 2);
    assert!(matches!(ed.active().kind, BufferKind::UndoTree { .. }));
    let (rects, seps) = ed.windows.layout(Rect::new(0, 0, 100, 29));
    assert_eq!(seps.len(), 1);
    assert!(seps[0].vertical, "Undotree split must be vertical");
    let undo_rect = rects
        .iter()
        .find(|&&(id, _)| id == ed.windows.active)
        .unwrap()
        .1;
    assert_eq!(undo_rect.x, 0, "Undotree must open on the left");

    // Pressing `<leader>u` again toggles Undotree split closed
    send_keys(&mut ed, &[key(' '), key('u')]).await;
    assert_eq!(ed.windows.window_count(), 1);
    assert_eq!(ed.active_buffer, id_a);

    // 3. `<leader>gg` opens Git Fugitive in a horizontal split on top (45-50% height)
    send_keys(&mut ed, &[key(' '), key('g'), key('g')]).await;
    assert_eq!(ed.windows.window_count(), 2);
    assert!(matches!(ed.active().kind, BufferKind::GitStatus(_)));
    let (rects, seps) = ed.windows.layout(Rect::new(0, 0, 100, 40));
    assert_eq!(seps.len(), 1);
    assert!(!seps[0].vertical, "Fugitive split must be horizontal");
    let git_rect = rects
        .iter()
        .find(|&&(id, _)| id == ed.windows.active)
        .unwrap()
        .1;
    assert_eq!(git_rect.y, 0, "Fugitive must open on top");
    assert!(
        (18..=20).contains(&git_rect.height),
        "Fugitive split should be ~45-50% of screen height (got {} of 40)",
        git_rect.height
    );

    // `gj` moves focus down to the file buffer; `<leader><CR>` (`:only`) closes other splits
    ed.render(&mut surf);
    send_keys(&mut ed, &[key('g'), key('j')]).await;
    assert_eq!(ed.active_buffer, id_a);
    send_keys(
        &mut ed,
        &[key(' '), KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)],
    )
    .await;
    assert_eq!(ed.windows.window_count(), 1);
    assert_eq!(ed.active_buffer, id_a);
}

#[tokio::test]
async fn e2e_which_key_updates_live_as_keys_are_typed() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("wk.txt");
    std::fs::write(&file, "hello world\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();
    let mut surf = Surface::new(100, 30);

    // No pending keys -> no which-key popup
    assert!(ed.active_which_key().is_none());
    assert_eq!(ed.config.which_key.delay_ms, 200);

    // Type `<leader>` -> hidden immediately because of default 200ms open delay
    send_keys(&mut ed, &[key(' ')]).await;
    assert!(
        ed.active_which_key().is_none(),
        "which-key should wait for delay_ms before opening"
    );
    assert!(ed.pending_since.is_some());

    // Once delay_ms has elapsed -> shows top-level leader guide with +Git, +Search, Oil, Undotree
    ed.pending_since = Some(std::time::Instant::now() - std::time::Duration::from_millis(250));
    let wk1 = ed
        .active_which_key()
        .expect("leader should show which-key after delay");
    assert!(wk1.title.contains("<leader>"));
    assert!(
        wk1.items
            .iter()
            .any(|i| i.key == "g" && i.is_group && i.desc == "+Git")
    );
    assert!(
        wk1.items
            .iter()
            .any(|i| i.key == "s" && i.is_group && i.desc == "+Search")
    );
    assert!(wk1.items.iter().any(|i| i.key == "u"));

    // Render and verify rounded border popup is drawn in bottom-right (Helix preset)
    ed.render(&mut surf);
    let has_rounded_corner =
        (50..100).any(|x| (0..29).any(|y| surf.cell_at(x, y).is_some_and(|c| c.ch == '╭')));
    assert!(
        has_rounded_corner,
        "Helix preset should draw rounded box in bottom-right"
    );

    // Type `g` next -> live updates to `<leader>g · +Git` without re-delaying
    send_keys(&mut ed, &[key('g')]).await;
    let wk2 = ed
        .active_which_key()
        .expect("leader+g should show Git guide");
    assert!(wk2.title.contains("+Git"));
    assert!(
        wk2.items
            .iter()
            .any(|i| i.key == "g" && i.desc.contains("Fugitive"))
    );

    // Pressing Esc dismisses pending sequence and hides which-key (resets delay timer)
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    assert!(ed.active_which_key().is_none());
    assert!(ed.pending_since.is_none());

    // `<C-w>` waits for delay, then shows Window guide
    send_keys(&mut ed, &[ctrl('w')]).await;
    assert!(ed.active_which_key().is_none());
    ed.pending_since = Some(std::time::Instant::now() - std::time::Duration::from_millis(250));
    let wk_win = ed
        .active_which_key()
        .expect("<C-w> should show Window guide after delay");
    assert!(wk_win.title.contains("+Window"));
    assert!(
        wk_win
            .items
            .iter()
            .any(|i| i.key == "v" && i.desc.contains("vertical"))
    );
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    assert!(ed.active_which_key().is_none());
}

#[tokio::test]
async fn e2e_grapple_quick_list_per_branch_and_menu() {
    let dir = tempdir().unwrap();
    let repo = dir.path().join("repo");
    let grapple_dir = dir.path().join("grapple-store");
    std::fs::create_dir_all(&repo).unwrap();

    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(&repo)
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {:?} failed", args);
    };

    git(&["init", "-b", "main"]);
    let f1 = repo.join("one.txt");
    let f2 = repo.join("two.txt");
    let f3 = repo.join("three.txt");
    std::fs::write(&f1, "line1\nline2\nline3\n").unwrap();
    std::fs::write(&f2, "two-a\ntwo-b\n").unwrap();
    std::fs::write(&f3, "three-a\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-m", "initial"]);

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.undofile = false;
    cfg.grapple.save_path = Some(grapple_dir.clone());

    let mut ed = Editor::new(repo.clone(), cfg.clone(), LanguagesConfig::default(), false);

    // 1. Tag one.txt on line 2 via `<leader>ha`
    ed.open_path(&f1).await.unwrap();
    send_keys(&mut ed, &[key('j'), key(' '), key('h'), key('a')]).await;
    assert!(ed.status_message.contains("tagged one.txt"));

    // 2. Tag two.txt via `<leader>ha`
    ed.open_path(&f2).await.unwrap();
    send_keys(&mut ed, &[key(' '), key('h'), key('a')]).await;
    assert!(ed.status_message.contains("tagged two.txt"));

    // 3. Cycle tags with `]h` and `[h` (restores line 2 cursor on one.txt!)
    send_keys(&mut ed, &[key(']'), key('h')]).await;
    assert_eq!(ed.active().kind.file_path(), Some(f1.as_path()));
    let (line, _) = ed
        .active()
        .cursor_line_col(ed.active().cursors.primary().head);
    assert_eq!(line, 1, "should restore saved 0-based line 1 cursor");

    send_keys(&mut ed, &[key('['), key('h')]).await;
    assert_eq!(ed.active().kind.file_path(), Some(f2.as_path()));

    // 4. Open Grapple menu with `<leader><leader>`, verify overlay renders, quick-select `1`
    send_keys(&mut ed, &[key(' '), key(' ')]).await;
    assert!(ed.grapple_menu.is_some());
    assert!(matches!(ed.overlay, Some(Overlay::Grapple { .. })));
    let mut surf = Surface::new(100, 30);
    ed.render(&mut surf);

    // Quick-select `1` jumps to one.txt and closes the menu
    send_keys(&mut ed, &[key('1')]).await;
    assert!(ed.grapple_menu.is_none());
    assert_eq!(ed.active().kind.file_path(), Some(f1.as_path()));

    // 5. Switch git branch to `feature` -> separate empty quick list!
    git(&["checkout", "-b", "feature"]);
    ed.open_path(&f3).await.unwrap();
    ed.execute_ex_command("grapple toggle").await;
    assert!(ed.status_message.contains("[feature]"));
    assert!(ed.status_message.contains("1 total"));

    // 6. Switch back to `main` in a fresh Editor -> main's 2 tags are still persisted!
    git(&["checkout", "main"]);
    let mut ed2 = Editor::new(repo.clone(), cfg, LanguagesConfig::default(), false);
    ed2.execute_ex_command("grapple select 2").await;
    assert_eq!(
        std::fs::canonicalize(ed2.active().kind.file_path().unwrap()).unwrap(),
        std::fs::canonicalize(&f2).unwrap()
    );
}

#[tokio::test]
async fn e2e_fugitive_custom_keybindings_templates_and_git_alias_passthrough() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    vee_git::run_git(root, &["init", "-b", "main"]).unwrap();
    vee_git::run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
    vee_git::run_git(root, &["config", "user.name", "Vee Test"]).unwrap();
    // Configure repo-local custom aliases (just like user's ~/.gitconfig)
    vee_git::run_git(
        root,
        &[
            "config",
            "alias.auto-commit",
            "!f() { echo \"auto-commit-ran:$1\"; }; f",
        ],
    )
    .unwrap();
    vee_git::run_git(
        root,
        &["config", "alias.stack", "!echo \"main\nfeature/demo\""],
    )
    .unwrap();
    vee_git::run_git(
        root,
        &["config", "alias.echo-info", "!f() { echo \"$1@$2\"; }; f"],
    )
    .unwrap();

    std::fs::write(root.join("a.txt"), "hello\n").unwrap();
    vee_git::run_git(root, &["add", "a.txt"]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "initial commit"]).unwrap();
    vee_git::run_git(root, &["branch", "feature/demo"]).unwrap();
    let head_short = vee_git::run_git(root, &["rev-parse", "--short", "HEAD"])
        .unwrap()
        .trim()
        .to_string();

    let toml_cfg = r#"
        [keys.fugitive]
        X = "prompt:git reset <commit>^"
        rI = ":git echo-info <commit> <branch>"
    "#;
    let cfg: EditorConfig = toml::from_str(toml_cfg).unwrap();
    let mut ed = Editor::new(root.to_path_buf(), cfg, LanguagesConfig::default(), false);

    // Open Fugitive status buffer
    ed.execute_ex_command("git").await;
    assert!(matches!(ed.active().kind, BufferKind::GitStatus(_)));

    // Move cursor onto the Recent commit line containing `head_short`
    let commit_line = ed
        .git_status_views
        .get(&ed.active_buffer)
        .unwrap()
        .1
        .iter()
        .position(|li| li.commit_hash().is_some())
        .expect("expected a commit line in Fugitive status");
    let ch = ed.active().rope.line_to_char(commit_line);
    ed.active_mut().cursors = CursorSet::single(Cursor::point(ch));

    // 1. Press `X` -> pastes `git reset <commit>^` into Ex command line
    ed.handle_key(KeyEvent::new(KeyCode::Char('X'), KeyModifiers::SHIFT))
        .await;
    assert_eq!(ed.mode, Mode::Command(CmdKind::Ex));
    assert_eq!(ed.cmd_input, format!("git reset {head_short}^"));

    // Escape back to normal mode
    ed.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
        .await;
    assert_eq!(ed.mode, Mode::Normal);

    // 2. Press `rI` -> immediately executes `:Git echo-info <commit> <branch>`
    ed.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Char('I'), KeyModifiers::SHIFT))
        .await;
    ed.wait_for_git_jobs().await;
    let echo_out = ed
        .buffers
        .values()
        .find(|b| matches!(b.kind, BufferKind::GitOutput { .. }))
        .map(|b| b.text())
        .unwrap_or_default();
    assert!(
        echo_out.contains(&format!("{head_short}@main")),
        "expected echo-info output, got {echo_out:?}"
    );

    // 3. `:git ` auto-suggestions include custom aliases (`auto-commit`, `stack`)
    ed.handle_key(KeyEvent::new(KeyCode::Char(':'), KeyModifiers::NONE))
        .await;
    for c in "git auto".chars() {
        ed.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
            .await;
    }
    assert!(
        ed.cmd_suggestions
            .iter()
            .any(|s| s.label == "auto-commit" && s.kind == "alias"),
        "expected auto-commit alias in suggestions, got {:?}",
        ed.cmd_suggestions
    );

    // Render suggestions popup after delay elapses and verify it shows `auto-commit`
    ed.cmd_suggestions_ready_at =
        Some(std::time::Instant::now() - std::time::Duration::from_millis(1));
    let mut surface = Surface::new(100, 24);
    ed.render(&mut surface);
    let rendered: String = (0..24)
        .map(|y| {
            (0..100)
                .map(|x| surface.cell_at(x, y).unwrap().ch)
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(rendered.contains("auto-commit"));

    // Press `<Tab>` to complete `auto-commit`, add quoted message, press `<Enter>`
    ed.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE))
        .await;
    assert_eq!(ed.cmd_input, "git auto-commit");
    for c in " \"ship it\"".chars() {
        ed.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
            .await;
    }
    ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        .await;
    ed.wait_for_git_jobs().await;
    let out_text = ed
        .buffers
        .values()
        .find(|b| matches!(b.kind, BufferKind::GitOutput { .. }))
        .map(|b| b.text())
        .unwrap_or_default();
    assert!(
        out_text.contains("auto-commit-ran:ship it")
            || ed.status_message.contains("auto-commit-ran:ship it"),
        "expected auto-commit output, status={}, out={out_text:?}",
        ed.status_message
    );

    // 4. `:git stack` custom alias passthrough + `:git checkout fe<Tab>` ref completion
    ed.execute_ex_command("git stack").await;
    ed.wait_for_git_jobs().await;
    let stack_out = ed
        .buffers
        .values()
        .find(|b| matches!(b.kind, BufferKind::GitOutput { .. }))
        .map(|b| b.text())
        .unwrap_or_default();
    assert!(
        stack_out.contains("main") || stack_out.contains("feature/demo"),
        "expected stack alias output, status={}, out={stack_out:?}",
        ed.status_message
    );

    ed.handle_key(KeyEvent::new(KeyCode::Char(':'), KeyModifiers::NONE))
        .await;
    for c in "git checkout fe".chars() {
        ed.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
            .await;
    }
    assert!(
        ed.cmd_suggestions
            .iter()
            .any(|s| s.label == "feature/demo" && s.kind == "ref"),
        "expected feature/demo ref suggestion, got {:?}",
        ed.cmd_suggestions
    );
    ed.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE))
        .await;
    assert_eq!(ed.cmd_input, "git checkout feature/demo");
}

#[tokio::test]
async fn e2e_fugitive_builtin_x_resets_commit_and_discards_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    vee_git::run_git(root, &["init", "-b", "main"]).unwrap();
    vee_git::run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
    vee_git::run_git(root, &["config", "user.name", "Vee Test"]).unwrap();

    std::fs::write(root.join("a.txt"), "first\n").unwrap();
    vee_git::run_git(root, &["add", "a.txt"]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "first commit"]).unwrap();
    let first_hash = vee_git::run_git(root, &["rev-parse", "HEAD"])
        .unwrap()
        .trim()
        .to_string();

    std::fs::write(root.join("a.txt"), "second\n").unwrap();
    vee_git::run_git(root, &["add", "a.txt"]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "second commit"]).unwrap();
    let second_short = vee_git::run_git(root, &["rev-parse", "--short", "HEAD"])
        .unwrap()
        .trim()
        .to_string();

    // Default config (NO custom [keys.fugitive] override)
    let mut ed = Editor::new(
        root.to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );

    ed.execute_ex_command("git").await;
    assert!(matches!(ed.active().kind, BufferKind::GitStatus(_)));

    // Move cursor onto the second commit line in Recent commits
    let commit_line = ed
        .git_status_views
        .get(&ed.active_buffer)
        .unwrap()
        .1
        .iter()
        .position(|li| li.commit_hash() == Some(second_short.as_str()))
        .expect("expected second commit in Fugitive status");
    let ch = ed.active().rope.line_to_char(commit_line);
    ed.active_mut().cursors = CursorSet::single(Cursor::point(ch));

    // 1. Pressing `X` on commit pre-fills `:Git reset <hash>^`
    ed.handle_key(KeyEvent::new(KeyCode::Char('X'), KeyModifiers::SHIFT))
        .await;
    assert_eq!(ed.mode, Mode::Command(CmdKind::Ex));
    assert_eq!(ed.cmd_input, format!("git reset {second_short}^"));

    // 2. Pressing <CR> executes the reset and moves HEAD back to first_hash
    ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        .await;
    ed.wait_for_git_jobs().await;
    assert_eq!(ed.mode, Mode::Normal);
    let new_head = vee_git::run_git(root, &["rev-parse", "HEAD"])
        .unwrap()
        .trim()
        .to_string();
    assert_eq!(new_head, first_hash);

    // 3. Pressing `X` on the now-unstaged `a.txt` still discards file changes
    let file_line = ed
        .git_status_views
        .get(&ed.active_buffer)
        .unwrap()
        .1
        .iter()
        .position(|li| li.file_entry().is_some_and(|e| e.path == "a.txt"))
        .expect("expected unstaged a.txt after soft/mixed reset");
    let fch = ed.active().rope.line_to_char(file_line);
    ed.active_mut().cursors = CursorSet::single(Cursor::point(fch));
    ed.handle_key(KeyEvent::new(KeyCode::Char('X'), KeyModifiers::SHIFT))
        .await;
    assert_eq!(ed.mode, Mode::Normal);
    assert_eq!(
        std::fs::read_to_string(root.join("a.txt")).unwrap(),
        "first\n"
    );

    // 4. Pressing `X` on a commit in `:Git log` also pre-fills `:Git reset <hash>^`
    ed.execute_ex_command("git log --oneline -n 5").await;
    assert!(matches!(ed.active().kind, BufferKind::GitLog { .. }));
    ed.handle_key(KeyEvent::new(KeyCode::Char('X'), KeyModifiers::SHIFT))
        .await;
    assert_eq!(ed.mode, Mode::Command(CmdKind::Ex));
    assert!(
        ed.cmd_input.starts_with("git reset ") && ed.cmd_input.ends_with('^'),
        "expected git reset <hash>^, got {:?}",
        ed.cmd_input
    );

    // 5. Even when [keys.fugitive] maps `X = "prompt:git reset <commit>^"`,
    // pressing `X` on a modified file in `:git` falls back to discarding the file.
    std::fs::write(root.join("a.txt"), "dirty again\n").unwrap();
    let cfg: EditorConfig = toml::from_str(
        r#"
        [keys.fugitive]
        X = "prompt:git reset <commit>^"
        "#,
    )
    .unwrap();
    let mut ed2 = Editor::new(root.to_path_buf(), cfg, LanguagesConfig::default(), false);
    ed2.execute_ex_command("git").await;
    let file_line2 = ed2
        .git_status_views
        .get(&ed2.active_buffer)
        .unwrap()
        .1
        .iter()
        .position(|li| li.file_entry().is_some_and(|e| e.path == "a.txt"))
        .expect("expected unstaged a.txt");
    let fch2 = ed2.active().rope.line_to_char(file_line2);
    ed2.active_mut().cursors = CursorSet::single(Cursor::point(fch2));
    ed2.handle_key(KeyEvent::new(KeyCode::Char('X'), KeyModifiers::SHIFT))
        .await;
    assert_eq!(ed2.mode, Mode::Normal);
    assert_eq!(
        std::fs::read_to_string(root.join("a.txt")).unwrap(),
        "first\n",
        "X on a file line must discard file even when [keys.fugitive] binds X to commit reset"
    );
}

#[tokio::test]
async fn e2e_autopairs_pairs_backspace_and_smart_enter_in_brackets_and_ts_blocks() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    // 1. Rust file (4-space indentation): auto-pair `{}`, smart `<CR>` inside `{|}`,
    //    moveright `)`, and `<BS>` deleting empty pair `(|)`.
    let rs_file = root.join("main.rs");
    std::fs::write(&rs_file, "fn existing() {\n    let a = 1;\n}\n").unwrap();
    let mut ed = Editor::new(
        root.to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&rs_file).await.unwrap();
    // Append a new function at the end
    let end = ed.active().rope.len_chars();
    ed.active_mut().cursors = CursorSet::single(Cursor::point(end));
    ed.mode = Mode::Insert;

    // Type `fn demo(` -> auto-closes `)` and cursor sits between `(` and `)`
    send_keys(
        &mut ed,
        &[
            key('f'),
            key('n'),
            key(' '),
            key('d'),
            key('e'),
            key('m'),
            key('o'),
            key('('),
        ],
    )
    .await;
    assert!(ed.active().text().ends_with("fn demo()"));

    // Backspace deletes both `(` and `)`
    ed.handle_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE))
        .await;
    assert!(ed.active().text().ends_with("fn demo"));

    // Type `()` -> moveright skips over `)`, then ` {` -> auto-closes `}`
    send_keys(&mut ed, &[key('('), key(')'), key(' '), key('{')]).await;
    assert!(ed.active().text().ends_with("fn demo() {}"));

    // Press `<CR>` inside `{|}` -> expands with 4 spaces (matching file formatting)
    ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        .await;
    assert!(
        ed.active().text().ends_with("fn demo() {\n    \n}"),
        "expected 4-space expanded block, got: {:?}",
        ed.active().text()
    );
    // Type `let x = 1;` right where cursor landed (on the indented middle line)
    send_keys(
        &mut ed,
        &[key('l'), key('e'), key('t'), key(' '), key('x'), key(';')],
    )
    .await;
    assert!(ed.active().text().ends_with("fn demo() {\n    let x;\n}"));

    // 2. Tab-indented file: smart `<CR>` inside `{|}` inserts `\t`
    let go_file = root.join("main.go");
    std::fs::write(&go_file, "func main() {\n\tif true {}\n}\n").unwrap();
    ed.open_path(&go_file).await.unwrap();
    let brace_pos = ed.active().text().find("{}").unwrap() + 1;
    ed.active_mut().cursors = CursorSet::single(Cursor::point(brace_pos));
    ed.mode = Mode::Insert;
    ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        .await;
    assert_eq!(
        ed.active().text(),
        "func main() {\n\tif true {\n\t\t\n\t}\n}\n",
        "expected tab-indented expansion in tab-formatted file"
    );

    // 3. Python Tree-sitter block context (`def foo():|`) inserts 4-space indent on `<CR>`
    let py_file = root.join("app.py");
    std::fs::write(&py_file, "def greet():\n    return 1\n\ndef other():").unwrap();
    ed.open_path(&py_file).await.unwrap();
    let py_end = ed.active().rope.len_chars();
    ed.active_mut().cursors = CursorSet::single(Cursor::point(py_end));
    ed.mode = Mode::Insert;
    ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        .await;
    assert_eq!(
        ed.active().text(),
        "def greet():\n    return 1\n\ndef other():\n    ",
        "expected smart indent after Python def block opener"
    );
}

#[tokio::test]
async fn e2e_hop_aligns_labels_on_wrapped_lines_and_following_lines() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("wrapped.md");
    // Long line 0 wraps onto multiple screen rows at width 45, shifting line 1 down!
    let content = "- [x] alpha beta gamma delta epsilon zeta eta theta iota kappa\n- [x] TARGET_WORD after wrap\n";
    std::fs::write(&file, content).unwrap();

    let mut cfg = EditorConfig::default();
    cfg.wrap = true;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // Render base surface at narrow width 45 so line 0 definitely wraps
    let mut base = vee_ui::Surface::new(45, 15);
    ed.render(&mut base);

    let find_word_pos = |surf: &vee_ui::Surface, needle: &str| -> (u16, u16) {
        for y in 0..13u16 {
            let row: String = (0..45u16).map(|x| surf.cell_at(x, y).unwrap().ch).collect();
            if let Some(b) = row.find(needle) {
                return (row[..b].chars().count() as u16, y);
            }
        }
        panic!("expected {needle:?} on rendered surface");
    };

    let (kappa_x, kappa_y) = find_word_pos(&base, "kappa");
    let (target_x, target_y) = find_word_pos(&base, "TARGET_WORD");
    assert!(
        kappa_y >= 1,
        "expected 'kappa' to wrap onto row >= 1, got y={kappa_y}"
    );
    assert!(
        target_y > kappa_y,
        "expected line 1 ('TARGET_WORD') below wrapped line 0 (y={target_y} <= {kappa_y})"
    );

    // Trigger `sd` (hop word) and verify labels sit directly on 'k' of `kappa` and 'T' of `TARGET_WORD`
    send_keys(&mut ed, &[key('s'), key('d')]).await;
    let hop = ed.hop.as_ref().expect("expected active hop session");
    let kappa_col = content.lines().next().unwrap().find("kappa").unwrap();
    let target_col = content.lines().nth(1).unwrap().find("TARGET_WORD").unwrap();
    let kappa_label = hop
        .targets
        .iter()
        .find(|t| t.line == 0 && t.col == kappa_col)
        .expect("expected hop target on wrapped 'kappa'")
        .label
        .clone();
    let target_label = hop
        .targets
        .iter()
        .find(|t| t.line == 1 && t.col == target_col)
        .expect("expected hop target on 'TARGET_WORD' below wrapped line")
        .label
        .clone();

    let mut hop_surf = vee_ui::Surface::new(45, 15);
    ed.render(&mut hop_surf);
    assert_eq!(
        hop_surf.cell_at(kappa_x, kappa_y).unwrap().ch,
        kappa_label.chars().next().unwrap(),
        "hop label for wrapped word 'kappa' must render at exact wrapped (x, y)"
    );
    assert_eq!(
        hop_surf.cell_at(target_x, target_y).unwrap().ch,
        target_label.chars().next().unwrap(),
        "hop label for 'TARGET_WORD' below wrapped line must render at exact shifted y"
    );
}

#[tokio::test]
async fn e2e_autotag_toggleable_across_tag_languages() {
    let dir = tempdir().unwrap();
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );

    let type_insert = |s: &str| -> Vec<KeyEvent> {
        let mut keys = vec![key('i')];
        keys.extend(s.chars().map(key));
        keys.push(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        keys
    };

    // 1. HTML: auto-closes `<div>`, expands `<CR>` between `<div>|</div>`, skips `<br>` void tag
    let html = dir.path().join("page.html");
    std::fs::write(&html, "").unwrap();
    ed.open_path(&html).await.unwrap();
    send_keys(
        &mut ed,
        &[
            key('i'),
            key('<'),
            key('d'),
            key('i'),
            key('v'),
            key('>'),
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            key('h'),
            key('i'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), "<div>\n    hi\n</div>");

    // 2. SVG (`xml` language + `.svg` extension): auto-closes `<svg>` and `<path>`
    let svg = dir.path().join("icon.svg");
    std::fs::write(&svg, "").unwrap();
    ed.open_path(&svg).await.unwrap();
    send_keys(&mut ed, &type_insert("<svg>")).await;
    assert_eq!(ed.active().text(), "<svg></svg>");

    // 3. XML: auto-closes `<note>`
    let xml = dir.path().join("data.xml");
    std::fs::write(&xml, "").unwrap();
    ed.open_path(&xml).await.unwrap();
    send_keys(&mut ed, &type_insert("<note>")).await;
    assert_eq!(ed.active().text(), "<note></note>");

    // 4. TSX: auto-closes `<Button>` and fragment `<>`, ignores TS generics `useState<number>` & `() =>`
    let tsx = dir.path().join("App.tsx");
    std::fs::write(&tsx, "").unwrap();
    ed.open_path(&tsx).await.unwrap();
    send_keys(&mut ed, &type_insert("const f = () => <Button>")).await;
    assert_eq!(ed.active().text(), "const f = () => <Button></Button>");

    let tsx2 = dir.path().join("Frag.tsx");
    std::fs::write(&tsx2, "").unwrap();
    ed.open_path(&tsx2).await.unwrap();
    send_keys(
        &mut ed,
        &type_insert("const x = useState<number>(0); const y = <>"),
    )
    .await;
    assert_eq!(
        ed.active().text(),
        "const x = useState<number>(0); const y = <></>"
    );

    // 5. JSX: auto-closes `<Card>`, while plain `.js` does NOT auto-close
    let jsx = dir.path().join("Card.jsx");
    std::fs::write(&jsx, "").unwrap();
    ed.open_path(&jsx).await.unwrap();
    send_keys(&mut ed, &type_insert("<Card>")).await;
    assert_eq!(ed.active().text(), "<Card></Card>");

    let js = dir.path().join("util.js");
    std::fs::write(&js, "").unwrap();
    ed.open_path(&js).await.unwrap();
    send_keys(&mut ed, &type_insert("<Card>")).await;
    assert_eq!(ed.active().text(), "<Card>");

    // 6. Rust (non-tag language): does NOT auto-close
    let rs = dir.path().join("lib.rs");
    std::fs::write(&rs, "").unwrap();
    ed.open_path(&rs).await.unwrap();
    send_keys(&mut ed, &type_insert("Vec<String>")).await;
    assert_eq!(ed.active().text(), "Vec<String>");

    // 7. Toggleable via `:set noautotag` / `:set autotag!` and `[autotag].enabled = false`
    let html2 = dir.path().join("toggle.html");
    std::fs::write(&html2, "").unwrap();
    ed.open_path(&html2).await.unwrap();
    ed.execute_ex_command("set noautotag").await;
    assert!(!ed.config.autotag.enabled);
    send_keys(&mut ed, &type_insert("<span>")).await;
    assert_eq!(ed.active().text(), "<span>");

    ed.execute_ex_command("set autotag!").await;
    assert!(ed.config.autotag.enabled);
    let html3 = dir.path().join("toggle2.html");
    std::fs::write(&html3, "").unwrap();
    ed.open_path(&html3).await.unwrap();
    send_keys(&mut ed, &type_insert("<span>")).await;
    assert_eq!(ed.active().text(), "<span></span>");
}

#[tokio::test]
async fn surround_dsf_deletes_surrounding_function_call() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("call.rs");
    std::fs::write(&path, "let y = compute(a + b);\n").unwrap();
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&path).await.unwrap();
    // Place cursor inside `a + b`
    let pos = ed.active().text().find("a + b").unwrap();
    ed.active_mut().cursors = CursorSet::single(Cursor::point(pos));
    send_keys(&mut ed, &[key('d'), key('s'), key('f')]).await;
    assert_eq!(ed.active().text(), "let y = a + b;\n");
}

#[tokio::test]
async fn e2e_fugitive_enter_on_diff_jumps_to_file_line_and_skips_deleted_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    vee_git::run_git(root, &["init", "-b", "main"]).unwrap();
    vee_git::run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
    vee_git::run_git(root, &["config", "user.name", "Vee Test"]).unwrap();

    let file_a = root.join("alpha.txt");
    let orig: String = (1..=20).map(|i| format!("row_{i}\n")).collect();
    std::fs::write(&file_a, &orig).unwrap();
    let gone_file = root.join("gone.txt");
    std::fs::write(&gone_file, "bye1\nbye2\n").unwrap();
    vee_git::run_git(root, &["add", "alpha.txt", "gone.txt"]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "init"]).unwrap();

    // Commit 2: modify alpha.txt around line 12 and delete gone.txt
    let modified = orig.replace("row_12\n", "row_12_replaced\nrow_12_extra\n");
    std::fs::write(&file_a, &modified).unwrap();
    std::fs::remove_file(&gone_file).unwrap();
    vee_git::run_git(root, &["add", "-A"]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "update alpha and delete gone"]).unwrap();
    let commit_hash = vee_git::run_git(root, &["rev-parse", "--short", "HEAD"])
        .unwrap()
        .trim()
        .to_string();

    // Now make an unstaged edit at line 16 (row_15 in original became line 16 after inserting row_12_extra)
    let working = modified.replace("row_16\n", "row_16_new_a\nrow_16_new_b\n");
    std::fs::write(&file_a, &working).unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(root.to_path_buf(), cfg, LanguagesConfig::default(), false);

    // 1. Inline diff in :Git status -> pressing <CR> on `+row_16_new_b` opens alpha.txt at exact line
    ed.execute_ex_command("git").await;
    assert!(matches!(ed.active().kind, BufferKind::GitStatus(_)));
    let file_line = ed
        .git_status_views
        .get(&ed.active_buffer)
        .unwrap()
        .1
        .iter()
        .position(|li| li.file_entry().is_some_and(|e| e.path == "alpha.txt"))
        .expect("expected unstaged alpha.txt");
    let ch = ed.active().rope.line_to_char(file_line);
    ed.active_mut().cursors = CursorSet::single(Cursor::point(ch));
    // Expand inline diff (`=`)
    ed.handle_key(key('=')).await;

    let added_b_line = ed
        .active()
        .text()
        .lines()
        .position(|l| l == "+row_16_new_b")
        .expect("expected +row_16_new_b in inline diff");
    let ch_b = ed.active().rope.line_to_char(added_b_line);
    ed.active_mut().cursors = CursorSet::single(Cursor::point(ch_b));
    ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        .await;

    assert!(
        matches!(&ed.active().kind, BufferKind::File(p) if p.ends_with("alpha.txt")),
        "expected alpha.txt to open, got {:?}",
        ed.active().kind
    );
    let expected_line = working
        .lines()
        .position(|l| l == "row_16_new_b")
        .expect("row_16_new_b line");
    let cur_line = ed
        .active()
        .cursor_line_col(ed.active().cursors.primary().head)
        .0;
    assert_eq!(cur_line, expected_line);

    // 2. Standalone GitDiff buffer (`:git diff`) -> pressing <CR> on `+row_16_new_a` jumps to exact line
    ed.execute_ex_command("git diff").await;
    assert!(matches!(ed.active().kind, BufferKind::GitDiff { .. }));
    let added_a_line = ed
        .active()
        .text()
        .lines()
        .position(|l| l == "+row_16_new_a")
        .expect("expected +row_16_new_a in git diff");
    let ch_a = ed.active().rope.line_to_char(added_a_line);
    ed.active_mut().cursors = CursorSet::single(Cursor::point(ch_a));
    ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        .await;

    assert!(matches!(&ed.active().kind, BufferKind::File(p) if p.ends_with("alpha.txt")));
    let expected_a = working
        .lines()
        .position(|l| l == "row_16_new_a")
        .expect("row_16_new_a line");
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        expected_a
    );

    // 3. Commit diff in GitObject (`:git show <hash>`) ->
    //    (a) Enter on `+row_12_extra` opens alpha.txt at its exact line
    //    (b) Enter on deleted `gone.txt` diff line does NOT open a buffer and reports missing file
    ed.execute_ex_command(&format!("git show {commit_hash}"))
        .await;
    assert!(matches!(ed.active().kind, BufferKind::GitObject { .. }));
    let show_buf = ed.active_buffer;

    let deleted_line = ed
        .active()
        .text()
        .lines()
        .position(|l| l == "-bye1")
        .expect("expected -bye1 in commit diff");
    let ch_del = ed.active().rope.line_to_char(deleted_line);
    ed.active_mut().cursors = CursorSet::single(Cursor::point(ch_del));
    ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        .await;
    assert_eq!(
        ed.active_buffer, show_buf,
        "must stay in commit diff when target file no longer exists"
    );
    assert!(
        ed.status_message.contains("File no longer exists")
            && ed.status_message.contains("gone.txt"),
        "expected missing-file status, got {:?}",
        ed.status_message
    );

    let extra_line = ed
        .active()
        .text()
        .lines()
        .position(|l| l == "+row_12_extra")
        .expect("expected +row_12_extra in commit diff");
    let ch_extra = ed.active().rope.line_to_char(extra_line);
    ed.active_mut().cursors = CursorSet::single(Cursor::point(ch_extra));
    ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        .await;
    assert!(matches!(&ed.active().kind, BufferKind::File(p) if p.ends_with("alpha.txt")));
    let expected_extra = working
        .lines()
        .position(|l| l == "row_12_extra")
        .expect("row_12_extra line");
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        expected_extra
    );
}

#[tokio::test]
async fn e2e_github_style_diff_rendering_across_git_views_and_hunk_preview() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    vee_git::run_git(root, &["init"]).unwrap();
    vee_git::run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
    vee_git::run_git(root, &["config", "user.name", "Vee Test"]).unwrap();

    let file = root.join("app.rs");
    std::fs::write(&file, "fn main() {\n    let msg = \"hello\";\n}\n").unwrap();
    vee_git::run_git(root, &["add", "app.rs"]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "init"]).unwrap();

    std::fs::write(&file, "fn main() {\n    let msg = \"world\";\n}\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(root.to_path_buf(), cfg, LanguagesConfig::default(), false);
    ed.open_path(&file).await.unwrap();
    let rust_installed = ed.syntax_registry.is_parser_installed("rust");

    // 1. `:git diff` populates diff_lines, diff_emphasis, + / - marker spans, and renders alpha bg
    ed.execute_ex_command("git diff").await;
    assert!(matches!(ed.active().kind, BufferKind::GitDiff { .. }));
    let diff_buf = ed.active();
    let diff_text = diff_buf.text();
    let hunk_line = diff_text
        .lines()
        .position(|l| l.starts_with("@@ "))
        .expect("hunk header");
    let del_line = diff_text
        .lines()
        .position(|l| l.starts_with("-    let msg"))
        .expect("deleted line");
    let add_line = diff_text
        .lines()
        .position(|l| l.starts_with("+    let msg"))
        .expect("added line");
    assert_eq!(
        diff_buf.diff_lines.get(&hunk_line),
        Some(&vee_core::DiffLineKind::HunkHeader)
    );
    assert_eq!(
        diff_buf.diff_lines.get(&del_line),
        Some(&vee_core::DiffLineKind::Deleted)
    );
    assert_eq!(
        diff_buf.diff_lines.get(&add_line),
        Some(&vee_core::DiffLineKind::Added)
    );
    assert!(
        !diff_buf.diff_emphasis.is_empty(),
        "expected intraline emphasis on hello -> world"
    );
    if rust_installed {
        assert!(
            diff_buf
                .highlights
                .iter()
                .any(|h| h.capture.starts_with("keyword") || h.capture.starts_with("string")),
            "expected Tree-sitter Rust syntax spans inside git diff"
        );
    }

    // Render to Surface and confirm full-width alpha bg on deleted/added rows
    let mut surface = Surface::new(80, 24);
    ed.render(&mut surface);
    assert_eq!(
        surface.cell_at(79, del_line as u16).unwrap().style.bg,
        ed.theme.diff_delete_bg
    );
    assert_eq!(
        surface.cell_at(79, add_line as u16).unwrap().style.bg,
        ed.theme.diff_add_bg
    );

    // 2. `:git status` inline diff (`=`) populates diff_lines & diff_emphasis
    ed.execute_ex_command("git").await;
    assert!(matches!(ed.active().kind, BufferKind::GitStatus(_)));
    send_keys(&mut ed, &[key('g'), key('U')]).await;
    send_keys(&mut ed, &[key('=')]).await;
    assert!(
        ed.active()
            .diff_lines
            .values()
            .any(|&k| k == vee_core::DiffLineKind::Added)
    );
    assert!(
        ed.active()
            .diff_lines
            .values()
            .any(|&k| k == vee_core::DiffLineKind::Deleted)
    );
    assert!(!ed.active().diff_emphasis.is_empty());

    // 3. `:git show HEAD` populates diff_lines
    ed.execute_ex_command("git show HEAD").await;
    assert!(matches!(ed.active().kind, BufferKind::GitObject { .. }));
    assert!(
        ed.active()
            .diff_lines
            .values()
            .any(|&k| k == vee_core::DiffLineKind::Added)
    );

    // 4. Floating Git Hunk Preview (`git_preview_current_hunk`) populates diff_lines & diff_emphasis
    ed.open_path(&file).await.unwrap();
    let line1_char = ed.active().rope.line_to_char(1);
    ed.active_mut().cursors = CursorSet::single(Cursor::point(line1_char));
    ed.git_preview_current_hunk();
    let popup_buf_id = ed
        .cursor_popup
        .as_ref()
        .expect("hunk preview popup should open")
        .buffer_id;
    let pbuf = &ed.buffers[&popup_buf_id];
    assert!(
        pbuf.diff_lines
            .values()
            .any(|&k| k == vee_core::DiffLineKind::Added)
    );
    assert!(
        pbuf.diff_lines
            .values()
            .any(|&k| k == vee_core::DiffLineKind::Deleted)
    );
    assert!(!pbuf.diff_emphasis.is_empty());

    // 5. Standalone `.diff` file opens with full GitHub-style diff metadata
    let patch_file = root.join("change.diff");
    std::fs::write(&patch_file, &diff_text).unwrap();
    ed.open_path(&patch_file).await.unwrap();
    assert_eq!(ed.active().language.as_deref(), Some("diff"));
    assert_eq!(
        ed.active().diff_lines.get(&del_line),
        Some(&vee_core::DiffLineKind::Deleted)
    );
    assert_eq!(
        ed.active().diff_lines.get(&add_line),
        Some(&vee_core::DiffLineKind::Added)
    );
}

#[tokio::test]
async fn e2e_fugitive_conflict_staged_unstaged_2x_3x_stage_unstage_and_dd() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    vee_git::run_git(root, &["init", "-b", "main"]).unwrap();
    vee_git::run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
    vee_git::run_git(root, &["config", "user.name", "Vee Test"]).unwrap();

    std::fs::write(root.join("uu.txt"), "base1\nbase2\n").unwrap();
    std::fs::write(root.join("du.txt"), "base_du\n").unwrap();
    std::fs::write(root.join("ud.txt"), "base_ud\n").unwrap();
    vee_git::run_git(root, &["add", "-A"]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "base"]).unwrap();

    vee_git::run_git(root, &["checkout", "-b", "other"]).unwrap();
    std::fs::write(root.join("uu.txt"), "theirs1\nbase2\n").unwrap();
    std::fs::write(root.join("du.txt"), "theirs_du\n").unwrap();
    vee_git::run_git(root, &["rm", "ud.txt"]).unwrap();
    vee_git::run_git(root, &["add", "-A"]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "other"]).unwrap();

    vee_git::run_git(root, &["checkout", "main"]).unwrap();
    std::fs::write(root.join("uu.txt"), "ours1\nbase2\n").unwrap();
    vee_git::run_git(root, &["rm", "du.txt"]).unwrap();
    std::fs::write(root.join("ud.txt"), "ours_ud\n").unwrap();
    vee_git::run_git(root, &["add", "-A"]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "ours"]).unwrap();

    assert!(vee_git::run_git(root, &["merge", "other"]).is_err());

    // Include custom `[keys.fugitive]` `X = "prompt:git reset <commit>^"` to verify
    // `2X`/`3X` count prefix still works alongside user commit-reset binding.
    let cfg: EditorConfig = toml::from_str(
        r#"
        [keys.fugitive]
        X = "prompt:git reset <commit>^"
        "#,
    )
    .unwrap();
    let mut ed = Editor::new(root.to_path_buf(), cfg, LanguagesConfig::default(), false);
    ed.execute_ex_command("git").await;
    assert!(matches!(ed.active().kind, BufferKind::GitStatus(_)));

    let status_buf = ed.active_buffer;
    let text = ed.active().text();
    assert!(text.contains("Unstaged (3)"), "status:\n{text}");
    assert!(text.contains("Staged (3)"), "status:\n{text}");
    assert!(text.contains("U uu.txt"), "status:\n{text}");
    assert!(text.contains("D du.txt"), "status:\n{text}");
    assert!(text.contains("U du.txt"), "status:\n{text}");
    assert!(text.contains("U ud.txt"), "status:\n{text}");
    assert!(text.contains("D ud.txt"), "status:\n{text}");

    let move_to = |ed: &mut Editor, section: vee_git::StatusSection, path: &str| {
        let line = ed
            .git_status_views
            .get(&status_buf)
            .unwrap()
            .1
            .iter()
            .position(|li| {
                matches!(
                    li,
                    vee_git::StatusLineInfo::File(e) if e.section == section && e.path == path
                )
            })
            .unwrap_or_else(|| panic!("missing {section:?} entry for {path}"));
        let ch = ed.buffers[&status_buf].rope.line_to_char(line);
        ed.buffers.get_mut(&status_buf).unwrap().cursors = CursorSet::single(Cursor::point(ch));
    };

    // 1. Bare `X` on `Unstaged` `U uu.txt` prints 2X/3X guidance and keeps conflict markers
    move_to(&mut ed, vee_git::StatusSection::Unstaged, "uu.txt");
    ed.handle_key(KeyEvent::new(KeyCode::Char('X'), KeyModifiers::SHIFT))
        .await;
    assert_eq!(ed.mode, Mode::Normal);
    assert!(
        ed.status_message.contains("2X") && ed.status_message.contains("3X"),
        "expected 2X/3X guidance, got: {}",
        ed.status_message
    );
    assert!(
        std::fs::read_to_string(root.join("uu.txt"))
            .unwrap()
            .contains("<<<<<<<")
    );

    // 2. `2X` via real key events checks out `--ours`, `3X` checks out `--theirs`
    move_to(&mut ed, vee_git::StatusSection::Unstaged, "uu.txt");
    send_keys(
        &mut ed,
        &[
            key('2'),
            KeyEvent::new(KeyCode::Char('X'), KeyModifiers::SHIFT),
        ],
    )
    .await;
    assert_eq!(
        std::fs::read_to_string(root.join("uu.txt")).unwrap(),
        "ours1\nbase2\n"
    );

    move_to(&mut ed, vee_git::StatusSection::Staged, "uu.txt");
    send_keys(
        &mut ed,
        &[
            key('3'),
            KeyEvent::new(KeyCode::Char('X'), KeyModifiers::SHIFT),
        ],
    )
    .await;
    assert_eq!(
        std::fs::read_to_string(root.join("uu.txt")).unwrap(),
        "theirs1\nbase2\n"
    );

    // 3. `dd` on `Staged` `U uu.txt` opens the combined diff (not `* Unmerged path`)
    move_to(&mut ed, vee_git::StatusSection::Staged, "uu.txt");
    send_keys(&mut ed, &[key('d'), key('d')]).await;
    assert!(matches!(ed.active().kind, BufferKind::GitDiff { .. }));
    let diff_buf_text = ed.active().text();
    assert!(
        diff_buf_text.contains("diff --cc uu.txt"),
        "expected combined conflict diff, got:\n{diff_buf_text}"
    );
    // Switch back to status buffer
    ed.switch_buffer(status_buf);

    // 4. `s` on `Staged` `U uu.txt` is a no-op; `u` on `Staged` `U uu.txt` resets index cleanly
    move_to(&mut ed, vee_git::StatusSection::Staged, "uu.txt");
    send_keys(&mut ed, &[key('s')]).await;
    assert!(
        ed.git_status_views[&status_buf]
            .0
            .status_code_in_section(vee_git::StatusSection::Staged, "uu.txt")
            == Some('U')
    );

    move_to(&mut ed, vee_git::StatusSection::Staged, "uu.txt");
    send_keys(&mut ed, &[key('u')]).await;
    assert_eq!(
        ed.git_status_views[&status_buf]
            .0
            .status_code_in_section(vee_git::StatusSection::Staged, "uu.txt"),
        None
    );
    assert_eq!(
        ed.git_status_views[&status_buf]
            .0
            .status_code_in_section(vee_git::StatusSection::Unstaged, "uu.txt"),
        Some('M')
    );

    // 5. `-` on `Unstaged` `M uu.txt` stages it into `Staged`
    move_to(&mut ed, vee_git::StatusSection::Unstaged, "uu.txt");
    send_keys(&mut ed, &[key('-')]).await;
    assert_eq!(
        ed.git_status_views[&status_buf]
            .0
            .status_code_in_section(vee_git::StatusSection::Staged, "uu.txt"),
        Some('M')
    );
    assert_eq!(
        ed.git_status_views[&status_buf]
            .0
            .status_code_in_section(vee_git::StatusSection::Unstaged, "uu.txt"),
        None
    );

    // 6. `2X` + `s` on `DU` deletes worktree file and resolves conflict completely
    move_to(&mut ed, vee_git::StatusSection::Unstaged, "du.txt");
    send_keys(
        &mut ed,
        &[
            key('2'),
            KeyEvent::new(KeyCode::Char('X'), KeyModifiers::SHIFT),
        ],
    )
    .await;
    assert!(!root.join("du.txt").exists());
    move_to(&mut ed, vee_git::StatusSection::Unstaged, "du.txt");
    send_keys(&mut ed, &[key('s')]).await;
    assert_eq!(
        ed.git_status_views[&status_buf]
            .0
            .status_code_in_section(vee_git::StatusSection::Unstaged, "du.txt"),
        None
    );
    assert_eq!(
        ed.git_status_views[&status_buf]
            .0
            .status_code_in_section(vee_git::StatusSection::Staged, "du.txt"),
        None
    );

    // 7. `3X` + `s` on `UD` deletes worktree file and stages deletion (`D ud.txt`)
    move_to(&mut ed, vee_git::StatusSection::Unstaged, "ud.txt");
    send_keys(
        &mut ed,
        &[
            key('3'),
            KeyEvent::new(KeyCode::Char('X'), KeyModifiers::SHIFT),
        ],
    )
    .await;
    assert!(!root.join("ud.txt").exists());
    move_to(&mut ed, vee_git::StatusSection::Unstaged, "ud.txt");
    send_keys(&mut ed, &[key('s')]).await;
    assert_eq!(
        ed.git_status_views[&status_buf]
            .0
            .status_code_in_section(vee_git::StatusSection::Unstaged, "ud.txt"),
        None
    );
    assert_eq!(
        ed.git_status_views[&status_buf]
            .0
            .status_code_in_section(vee_git::StatusSection::Staged, "ud.txt"),
        Some('D')
    );
}
