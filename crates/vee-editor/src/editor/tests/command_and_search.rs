use super::*;

#[tokio::test]
async fn e2e_set_wrap_and_nowrap_ex_commands() {
    let dir = tempdir().unwrap();
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    assert!(ed.config.wrap);
    ed.execute_ex_command("set nowrap").await;
    assert!(!ed.config.wrap);
    ed.execute_ex_command("set wrap").await;
    assert!(ed.config.wrap);
    ed.execute_ex_command("set wrap!").await;
    assert!(!ed.config.wrap);
}

#[tokio::test]
async fn e2e_substitute_live_highlights_regex_matches_and_replaces() {
    let dir = tempdir().unwrap();
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.active_mut()
        .set_virtual_content("foo1 bar foo2\nfoo3 baz\n");

    // Typing `:%s/foo\d+` live-highlights all 3 regex matches across the buffer
    send_keys(&mut ed, &[key(':')]).await;
    for ch in r"%s/foo\d+".chars() {
        send_keys(&mut ed, &[key(ch)]).await;
    }
    assert_eq!(ed.incsearch_matches.len(), 3);

    // Continuing with `/qux_\1` preserves highlights
    for ch in r"/qux_\1".chars() {
        send_keys(&mut ed, &[key(ch)]).await;
    }
    assert_eq!(ed.incsearch_matches.len(), 3);

    // Pressing Esc clears highlights without modifying the buffer
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    assert!(ed.incsearch_matches.is_empty());
    assert_eq!(ed.active().text(), "foo1 bar foo2\nfoo3 baz\n");

    // `:s/foo\d+` (current line only) highlights only the 2 matches on line 0
    send_keys(&mut ed, &[key(':')]).await;
    for ch in r"s/foo\d+/X".chars() {
        send_keys(&mut ed, &[key(ch)]).await;
    }
    assert_eq!(ed.incsearch_matches.len(), 2);
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;

    // Executing `:%s/foo(\d+)/qux_\1` replaces all 3 occurrences and clears highlights
    send_keys(&mut ed, &[key(':')]).await;
    for ch in r"%s/foo(\d+)/qux_\1".chars() {
        send_keys(&mut ed, &[key(ch)]).await;
    }
    assert_eq!(ed.incsearch_matches.len(), 3);
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)],
    )
    .await;
    assert!(ed.incsearch_matches.is_empty());
    assert!(ed.substitute_previews.is_empty());
    assert_eq!(ed.active().text(), "qux_1 bar qux_2\nqux_3 baz\n");
}

#[tokio::test]
async fn e2e_substitute_renders_inline_replacement_preview_in_buffer() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("preview.txt");
    std::fs::write(&file, "foo1 bar foo2\nfoo3 baz\n").unwrap();
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.zen.start_enabled = false;
    cfg.show_line_numbers = false;
    cfg.show_signcolumn = false;
    cfg.listchars.enabled = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    let render_row =
        |ed: &mut Editor, row: u16, len: u16| -> (String, Vec<crossterm::style::Color>) {
            let mut s = vee_ui::Surface::new(60, 8);
            ed.render(&mut s);
            let text: String = (0..len)
                .map(|x| s.cell_at(x, row).map_or(' ', |c| c.ch))
                .collect();
            let bgs: Vec<_> = (0..len)
                .map(|x| s.cell_at(x, row).unwrap().style.bg)
                .collect();
            (text, bgs)
        };
    let hl_bg = ed.theme.statusline_mode_visual.bg;

    // 1. Typing `:%s/foo(\d+)/` (empty replacement without 3rd delim) keeps original words highlighted
    send_keys(&mut ed, &[key(':')]).await;
    for ch in r"%s/foo(\d+)/".chars() {
        send_keys(&mut ed, &[key(ch)]).await;
    }
    assert!(ed.substitute_previews.is_empty());
    let (r0, bgs0) = render_row(&mut ed, 0, 13);
    assert_eq!(r0, "foo1 bar foo2");
    assert_eq!(bgs0[0], hl_bg);
    assert_eq!(bgs0[3], hl_bg);
    assert_ne!(bgs0[5], hl_bg);

    // 2. Typing replacement `qux_\1` previews expanded replacement inline directly in buffer
    for ch in r"qux_\1".chars() {
        send_keys(&mut ed, &[key(ch)]).await;
    }
    assert_eq!(ed.substitute_previews.len(), 3);
    let (r0_prev, bgs0_prev) = render_row(&mut ed, 0, 15);
    assert_eq!(r0_prev, "qux_1 bar qux_2");
    assert_eq!(bgs0_prev[0], hl_bg);
    assert_eq!(bgs0_prev[4], hl_bg);
    assert_ne!(bgs0_prev[6], hl_bg);
    assert_eq!(bgs0_prev[10], hl_bg);
    assert_eq!(bgs0_prev[14], hl_bg);

    let (r1_prev, bgs1_prev) = render_row(&mut ed, 1, 9);
    assert_eq!(r1_prev, "qux_3 baz");
    assert_eq!(bgs1_prev[0], hl_bg);
    assert_eq!(bgs1_prev[4], hl_bg);
    assert_ne!(bgs1_prev[6], hl_bg);
    // Underlying buffer is untouched until <Enter>
    assert_eq!(ed.active().text(), "foo1 bar foo2\nfoo3 baz\n");

    // 3. Pressing <Esc> clears inline preview and restores original display
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    assert!(ed.substitute_previews.is_empty());
    let (r0_after, bgs0_after) = render_row(&mut ed, 0, 13);
    assert_eq!(r0_after, "foo1 bar foo2");
    assert_ne!(bgs0_after[0], hl_bg);

    // 4. Typing `:%s/foo\d+ //` (explicit 3rd delim with empty replacement) previews deletion inline
    send_keys(&mut ed, &[key(':')]).await;
    for ch in r"%s/foo\d+ //".chars() {
        send_keys(&mut ed, &[key(ch)]).await;
    }
    assert_eq!(ed.substitute_previews.len(), 2);
    let (r0_del, _) = render_row(&mut ed, 0, 8);
    assert_eq!(r0_del, "bar foo2");
    let (r1_del, _) = render_row(&mut ed, 1, 3);
    assert_eq!(r1_del, "baz");
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
}

#[tokio::test]
async fn e2e_restart_command_guards_dirty_buffers_and_resolves_target() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("restart_test.txt");
    std::fs::write(&file, "hello\n").unwrap();

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // Dirty buffer blocks `:restart` without `!`
    send_keys(
        &mut ed,
        &[
            key('i'),
            key('x'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert!(ed.active().dirty);
    ed.execute_ex_command("restart").await;
    assert!(!ed.should_restart);
    assert!(!ed.should_quit);
    assert!(ed.status_message.contains("No write since last change"));

    // `:restart!` overrides dirty check and captures active file path
    ed.execute_ex_command("restart!").await;
    assert!(ed.should_restart);
    assert!(ed.should_quit);
    assert_eq!(ed.restart_args, vec![vee_core::path::display_path(&file)]);

    // Explicit argument overrides active buffer path on clean buffer
    ed.should_restart = false;
    ed.should_quit = false;
    ed.active_mut().dirty = false;
    ed.execute_ex_command("restart other.rs").await;
    assert!(ed.should_restart);
    assert!(ed.should_quit);
    assert_eq!(ed.restart_args, vec!["other.rs".to_string()]);

    // Linux `/proc/self/exe` `(deleted)` suffix stripping
    let cleaned = resolve_restart_exe(PathBuf::from("/usr/local/bin/vee (deleted)"));
    assert_eq!(cleaned, PathBuf::from("/usr/local/bin/vee"));
}

#[tokio::test]
async fn e2e_hide_cmdline_replaces_lualine_on_colon() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("cmdline.txt");
    std::fs::write(&file, "line1\nline2\nline3\nline4\n").unwrap();

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();
    assert!(
        ed.config.hide_cmdline,
        "hide_cmdline should be enabled by default"
    );
    ed.config.show_line_numbers = false;
    ed.config.show_signcolumn = false;

    // 5-row surface: rows 0..4 hold 4 lines of text, row 4 (bottom) holds lualine!
    let mut surface = Surface::new(40, 5);
    let _ = ed.render(&mut surface);
    assert_eq!(surface.cell_at(0, 3).unwrap().ch, 'l'); // line4 on row 3
    let bottom_row_normal: String = (0..40).map(|x| surface.cell_at(x, 4).unwrap().ch).collect();
    assert!(bottom_row_normal.contains("cmdline.txt"));

    // Press `:w` -> row 4 now shows `:w`, replacing lualine!
    send_keys(&mut ed, &[key(':'), key('w')]).await;
    let mut surface_cmd = Surface::new(40, 5);
    let cursor = ed.render(&mut surface_cmd);
    assert_eq!(surface_cmd.cell_at(0, 4).unwrap().ch, ':');
    assert_eq!(surface_cmd.cell_at(1, 4).unwrap().ch, 'w');
    assert_eq!(cursor, Some((2, 4)));

    // Press Esc -> lualine returns on row 4!
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    let mut surface_after = Surface::new(40, 5);
    let _ = ed.render(&mut surface_after);
    let bottom_row_after: String = (0..40)
        .map(|x| surface_after.cell_at(x, 4).unwrap().ch)
        .collect();
    assert!(bottom_row_after.contains("cmdline.txt"));

    // `:set nohide_cmdline` restores dedicated cmdline on row 4 and moves lualine to row 3
    ed.execute_ex_command("set nohide_cmdline").await;
    assert!(!ed.config.hide_cmdline);
    let mut surface_shown = Surface::new(40, 5);
    let _ = ed.render(&mut surface_shown);
    let row3_lualine: String = (0..40)
        .map(|x| surface_shown.cell_at(x, 3).unwrap().ch)
        .collect();
    assert!(row3_lualine.contains("cmdline.txt"));

    // `:set hide_cmdline` hides cmdline again and moves lualine back to row 4
    ed.execute_ex_command("set hide_cmdline").await;
    assert!(ed.config.hide_cmdline);
}

#[tokio::test]
async fn e2e_ex_bang_runs_shell_commands() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(root.join("hello.txt"), "world\n").unwrap();

    let mut ed = Editor::new(
        root.to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(root.join("hello.txt")).await.unwrap();

    // 1. Single-line output goes to status_message
    ed.execute_ex_command("!echo hi_vee").await;
    assert_eq!(ed.status_message, "hi_vee");

    // 2. `%` expands to the current file path
    #[cfg(windows)]
    let read_cmd = "!type %";
    #[cfg(not(windows))]
    let read_cmd = "!cat %";
    ed.execute_ex_command(read_cmd).await;
    assert_eq!(ed.status_message, "world");

    // 3. `:!!` repeats the previous shell command
    ed.status_message.clear();
    ed.execute_ex_command("!!").await;
    assert_eq!(ed.status_message, "world");

    // 4. Multi-line output opens a scratch buffer
    #[cfg(windows)]
    let multiline_cmd = "!(echo one&echo two&echo three)";
    #[cfg(not(windows))]
    let multiline_cmd = "!printf 'one\\ntwo\\nthree\\n'";
    ed.execute_ex_command(multiline_cmd).await;
    assert!(matches!(ed.active().kind, BufferKind::Scratch(ref s) if s.starts_with('!')));
    assert_eq!(ed.active().text(), "one\ntwo\nthree\n");

    // 5. Non-zero exit status is reported
    ed.execute_ex_command("!exit 7").await;
    assert!(ed.status_message.contains("7"));

    // 6. Running `:!` in Oil executes in Oil dir and refreshes Oil buffer
    ed.open_oil(root, true).unwrap();
    #[cfg(windows)]
    let create_cmd = "!type nul > from_bang.txt";
    #[cfg(not(windows))]
    let create_cmd = "!touch from_bang.txt";
    ed.execute_ex_command(create_cmd).await;
    assert!(root.join("from_bang.txt").is_file());
    assert!(ed.active().text().contains("from_bang.txt"));
}

#[tokio::test]
async fn e2e_layout_independent_keycode_commands_and_insert() {
    use crate::config::keyboard::{KeyInput, parse_kitty_csi_u};

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.txt");
    std::fs::write(&file, "line1\nline2\nline3\n").unwrap();

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // 1. Kitty CSI-u: Greek 'ξ' on physical 'j' moves down 1 line (no Greek table needed!)
    let greek_j = parse_kitty_csi_u(b"\x1b[958::106u").unwrap();
    ed.handle_key_input(greek_j).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        1
    );

    // 2. Fallback Cyrillic without Kitty base_code: 'о' -> 'j' moves to line 2
    ed.handle_key(KeyEvent::new(KeyCode::Char('о'), KeyModifiers::NONE))
        .await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        2
    );

    // 3. Kitty CSI-u: Ukrainian 'ш' (U+0448 = 1096) on physical 'i' (105) enters Insert mode
    let ua_i = parse_kitty_csi_u(b"\x1b[1096::105u").unwrap();
    ed.handle_key_input(ua_i).await;
    assert_eq!(ed.mode, Mode::Insert);

    // 4. Inside Insert mode, typing Ukrainian 'о' inserts literal 'о' (NOT 'j'!)
    let ua_o = parse_kitty_csi_u(b"\x1b[1086::106u").unwrap();
    ed.handle_key_input(ua_o).await;
    assert!(ed.active().text().contains("оline3"));

    // 5. Ctrl+h (delete word backward) on Ukrainian layout ('р' on physical 'h') still works in Insert mode
    let ctrl_h_ua = KeyInput::new(
        KeyEvent::new(KeyCode::Char('р'), KeyModifiers::CONTROL),
        Some(KeyCode::Char('h')),
    );
    ed.handle_key_input(ctrl_h_ua).await;
    assert!(!ed.active().text().contains("оline3"));

    // Exit Insert mode with Esc
    ed.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
        .await;
    assert_eq!(ed.mode, Mode::Normal);

    // 6. Shifted Ukrainian 'Ж' on physical ';' enters Ex command mode (`:`)
    let colon_ua = parse_kitty_csi_u(b"\x1b[1078:1046:59;2u").unwrap();
    ed.handle_key_input(colon_ua).await;
    assert_eq!(ed.mode, Mode::Command(CmdKind::Ex));

    // 7. In Ex command line (`:`), non-English keys echo English keys by keycode:
    //    Kitty CSI-u Ukrainian 'ц' (U+0446 = 1094) on physical 'w' (119) -> 'w'
    //    Fallback Cyrillic 'й' (without Kitty base_code) -> 'q'
    let ua_w = parse_kitty_csi_u(b"\x1b[1094::119u").unwrap();
    ed.handle_key_input(ua_w).await;
    ed.handle_key(KeyEvent::new(KeyCode::Char('й'), KeyModifiers::NONE))
        .await;
    assert_eq!(
        ed.cmd_input, "wq",
        "Ex command line must echo English keys by keycode in non-English layouts"
    );
    ed.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
        .await;
    assert_eq!(ed.mode, Mode::Normal);

    // 8. In Search mode (`/`), literal non-English characters are still preserved
    ed.handle_key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE))
        .await;
    assert_eq!(ed.mode, Mode::Command(CmdKind::SearchForward));
    ed.handle_key_input(ua_o).await;
    assert_eq!(ed.cmd_input, "о");
}

#[tokio::test]
async fn e2e_cmdline_navigation_and_history() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("cmd.txt");
    std::fs::write(&file, "hello\n").unwrap();
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // Execute two Ex commands to populate history
    ed.execute_ex_command("set wrap").await;
    ed.execute_ex_command("set nowrap").await;
    assert_eq!(ed.cmd_history, vec!["set wrap", "set nowrap"]);

    // Enter `:` mode, type "foo bar baz", navigate with <A-b>, <A-h>, <Home>, <End>, insert mid-line
    send_keys(&mut ed, &[key(':')]).await;
    for ch in "foo bar baz".chars() {
        ed.handle_key(key(ch)).await;
    }
    assert_eq!(ed.cmd_input, "foo bar baz");
    assert_eq!(ed.cmd_cursor, 11);

    // `<A-b>` jumps to start of "baz" (8), `<A-h>` moves to 7, insert 'X'
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('b'), KeyModifiers::ALT),
            KeyEvent::new(KeyCode::Char('h'), KeyModifiers::ALT),
            key('X'),
        ],
    )
    .await;
    assert_eq!(ed.cmd_input, "foo barX baz");
    assert_eq!(ed.cmd_cursor, 8);

    // Verify rendered cursor column matches prefix(1) + cmd_cursor(8) = 9
    let mut surface = Surface::new(40, 10);
    let cur = ed.render(&mut surface).unwrap();
    assert_eq!(cur.0, 9);

    // `<C-a>` -> start, `<C-d>` deletes "foo " forward, `<C-e>` -> end, `<C-w>` deletes "baz" backward
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL),
            KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL),
            KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL),
            KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL),
        ],
    )
    .await;
    assert_eq!(ed.cmd_input, "barX ");

    // `<Esc>` clears and exits; re-enter `:` and recall history with `<Up>` / `<Down>`
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    send_keys(
        &mut ed,
        &[key(':'), KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)],
    )
    .await;
    assert_eq!(ed.cmd_input, "set nowrap");
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)]).await;
    assert_eq!(ed.cmd_input, "set wrap");
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)]).await;
    assert_eq!(ed.cmd_input, "set nowrap");
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)]).await;
    assert_eq!(ed.cmd_input, "");
}

#[tokio::test]
async fn e2e_extended_command_mode_q_colon() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("extcmd.txt");
    std::fs::write(&file, "foo bar foo\n").unwrap();
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();
    let orig_buf = ed.active_buffer;

    // Seed history with one command
    ed.execute_ex_command("set wrap").await;
    assert_eq!(ed.windows.window_count(), 1);

    // Press `q:` -> opens split below with BufferKind::CommandWindow and history
    send_keys(&mut ed, &[key('q'), key(':')]).await;
    assert_eq!(ed.windows.window_count(), 2);
    assert!(matches!(ed.active().kind, BufferKind::CommandWindow));
    assert!(ed.active().text().contains("set wrap"));

    // Enter Insert mode, type a substitution command, press <Esc> -> stays in CommandWindow in Normal mode!
    send_keys(&mut ed, &[key('i')]).await;
    for ch in "%s/foo/baz/g".chars() {
        ed.handle_key(key(ch)).await;
    }
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    assert_eq!(ed.mode, Mode::Normal);
    assert!(matches!(ed.active().kind, BufferKind::CommandWindow));
    assert_eq!(ed.windows.window_count(), 2);

    // Save buffer (`:w`) -> executes `%s/foo/baz/g` on original buffer and closes split
    ed.execute_ex_command("w").await;
    assert_eq!(ed.windows.window_count(), 1);
    assert_eq!(ed.active_buffer, orig_buf);
    assert_eq!(ed.active().text(), "baz bar baz\n");

    // Open `q:` again and close with `:q` without executing
    send_keys(&mut ed, &[key('q'), key(':')]).await;
    assert_eq!(ed.windows.window_count(), 2);
    ed.execute_ex_command("q").await;
    assert_eq!(ed.windows.window_count(), 1);
    assert_eq!(ed.active_buffer, orig_buf);
}

#[tokio::test]
async fn e2e_unknown_ex_command_notifies_user() {
    let dir = tempdir().unwrap();
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );

    ed.execute_ex_command("doesnotexist").await;
    assert_eq!(ed.status_message, "Not an editor command: doesnotexist");

    let toasts = ed.active_notification_toasts();
    assert_eq!(toasts.len(), 1);
    assert_eq!(toasts[0].title, "Command");
    assert_eq!(toasts[0].message, "Not an editor command: doesnotexist");
    assert_eq!(toasts[0].level, NotificationLevel::Error);

    let mut surface = Surface::new(100, 30);
    ed.render(&mut surface);
    let rendered: String = (0..30)
        .map(|y| {
            (0..100)
                .map(|x| surface.cell_at(x, y).map(|c| c.ch).unwrap_or(' '))
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(rendered.contains("Not an editor command: doesnotexist"));

    // Second unknown command updates the toast in-place instead of stacking.
    ed.execute_ex_command("stillinvalid").await;
    let toasts = ed.active_notification_toasts();
    assert_eq!(toasts.len(), 1);
    assert_eq!(toasts[0].message, "Not an editor command: stillinvalid");
}

#[tokio::test]
async fn e2e_ex_goto_line_number_and_dollar_with_jumplist() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("lines.txt");
    std::fs::write(&file, "line1\n  line2\n    line3\nline4\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // `:3` jumps to line 3 (0-based 2) at first non-blank column (col 4)
    ed.execute_ex_command("3").await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (2, 4)
    );

    // `Alt+o` jumps back to origin (line 1, col 0)
    ed.handle_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::ALT))
        .await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (0, 0)
    );

    // Out-of-bounds `:9999` clamps to last line (line 4, 0-based 3)
    ed.execute_ex_command("9999").await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (3, 0)
    );

    // `:0` clamps to line 1
    ed.execute_ex_command("0").await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (0, 0)
    );

    // `:$` jumps to last line
    ed.execute_ex_command("$").await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (3, 0)
    );

    // Interactive `:2<CR>` lands on line 2 first non-blank (col 2)
    send_keys(
        &mut ed,
        &[
            key(':'),
            key('2'),
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.mode, Mode::Normal);
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (1, 2)
    );
}

#[tokio::test]
async fn e2e_ex_sort_command_flags_and_undo() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("items.txt");
    std::fs::write(&file, "banana\nApple\ncherry\napple\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // 1. Default `:sort` (case-sensitive ascending)
    ed.execute_ex_command("sort").await;
    assert_eq!(ed.active().text(), "Apple\napple\nbanana\ncherry\n");

    // Single undo restores exact original buffer
    send_keys(&mut ed, &[key('u')]).await;
    assert_eq!(ed.active().text(), "banana\nApple\ncherry\napple\n");

    // 2. `:sort! iu` (reverse, ignore case, unique)
    ed.execute_ex_command("sort! iu").await;
    assert_eq!(ed.active().text(), "cherry\nbanana\nApple\n");

    // 3. `:sort n` (numeric sort with negative numbers)
    let num_file = dir.path().join("nums.txt");
    std::fs::write(&num_file, "v10\nv-3\nv2\nheader\n").unwrap();
    ed.open_path(&num_file).await.unwrap();
    ed.execute_ex_command("sort n").await;
    assert_eq!(ed.active().text(), "header\nv-3\nv2\nv10\n");

    // 4. Invalid flag reports clear error without modifying buffer
    ed.execute_ex_command("sort z").await;
    assert!(ed.status_message.contains("Invalid sort flag"));
    assert_eq!(ed.active().text(), "header\nv-3\nv2\nv10\n");
}

#[tokio::test]
async fn ex_new_creates_fresh_empty_buffer_and_preserves_history() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("existing.txt");
    std::fs::write(&path, "hello world\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    let first_id = ed.open_path(&path).await.unwrap();
    assert_eq!(ed.active().text(), "hello world\n");

    // `:new` creates a brand-new empty `[No Name]` buffer
    ed.execute_ex_command("new").await;
    let new_id = ed.active_buffer;
    assert_ne!(new_id, first_id);
    assert_eq!(ed.active().kind.display_name(), "[No Name]");
    assert_eq!(ed.active().text(), "");
    assert!(!ed.active().dirty);

    // Switching back via buffer history returns to `existing.txt`
    ed.buffer_prev();
    assert_eq!(ed.active_buffer, first_id);
}

#[tokio::test]
async fn search_unfolds_hidden_folded_lines_for_incsearch_confirm_and_next() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("search_folds.rs");
    let src = concat!(
        "fn top() {}\n",         // 0
        "fn first() {\n",        // 1 (fold 1..=3)
        "    let needle = 1;\n", // 2
        "}\n",                   // 3
        "fn second() {\n",       // 4 (fold 4..=6)
        "    let needle = 2;\n", // 5
        "}\n",                   // 6
    );
    std::fs::write(&path, src).unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&path).await.unwrap();
    ed.active_mut().add_fold(1, 3);
    ed.active_mut().add_fold(4, 6);
    assert_eq!(ed.active().folded_ranges, vec![(1, 3), (4, 6)]);

    // 1. Live incsearch `/needle` unfolds fold (1, 3) to show the match while typing
    send_keys(
        &mut ed,
        &[
            key('/'),
            key('n'),
            key('e'),
            key('e'),
            key('d'),
            key('l'),
            key('e'),
        ],
    )
    .await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        2
    );
    assert!(
        !ed.active().is_line_hidden_by_fold(2),
        "live incsearch must unfold the matched line"
    );
    assert_eq!(ed.active().folded_ranges, vec![(4, 6)]);

    // 2. Cancelling with <Esc> restores the original folds
    ed.handle_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Esc,
        crossterm::event::KeyModifiers::NONE,
    ))
    .await;
    assert_eq!(ed.active().folded_ranges, vec![(1, 3), (4, 6)]);

    // 3. Confirming `/needle<CR>` lands on line 2 and keeps fold (1, 3) unfolded
    send_keys(
        &mut ed,
        &[
            key('/'),
            key('n'),
            key('e'),
            key('e'),
            key('d'),
            key('l'),
            key('e'),
        ],
    )
    .await;
    ed.handle_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Enter,
        crossterm::event::KeyModifiers::NONE,
    ))
    .await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        2
    );
    assert!(!ed.active().is_line_hidden_by_fold(2));
    assert_eq!(ed.active().folded_ranges, vec![(4, 6)]);

    // 4. Pressing `n` jumps to line 5 inside fold (4, 6) and unfolds it too
    send_keys(&mut ed, &[key('n')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        5
    );
    assert!(!ed.active().is_line_hidden_by_fold(5));
    assert!(ed.active().folded_ranges.is_empty());
}

#[tokio::test]
async fn e2e_cd_command_changes_cwd_handles_special_targets_and_errors() {
    let dir = tempdir().unwrap();
    let root = vee_core::path::canonicalize_path(dir.path());
    let sub = vee_core::path::join_path(&root, "sub");
    let deep = vee_core::path::join_path(&sub, "deep");
    let spaced = vee_core::path::join_path(&root, "other dir");
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::create_dir_all(&spaced).unwrap();
    let file_in_deep = vee_core::path::join_path(&deep, "file.txt");
    std::fs::write(&file_in_deep, "hello\n").unwrap();

    let mut ed = Editor::new(
        root.clone(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    ed.set_zoxide_binary(None);
    ed.open_path(&file_in_deep).await.unwrap();

    // 1. `:cd -` with no previous directory reports error and leaves cwd unchanged
    ed.execute_ex_command("cd -").await;
    assert_eq!(ed.workspace_root, root);
    assert!(ed.status_message.contains("No previous directory"));

    // 2. Relative `:cd sub` then `:cd deep`
    ed.execute_ex_command("cd sub").await;
    assert_eq!(ed.workspace_root, vee_core::path::canonicalize_path(&sub));
    assert!(ed.status_message.contains("Directory changed to"));

    ed.execute_ex_command("cd deep").await;
    assert_eq!(ed.workspace_root, vee_core::path::canonicalize_path(&deep));

    // 3. `:cd -` toggles between previous and current directory
    ed.execute_ex_command("cd -").await;
    assert_eq!(ed.workspace_root, vee_core::path::canonicalize_path(&sub));
    ed.execute_ex_command("cd -").await;
    assert_eq!(ed.workspace_root, vee_core::path::canonicalize_path(&deep));

    // 4. `:cd ..` traverses parent directories
    ed.execute_ex_command("cd ..").await;
    assert_eq!(ed.workspace_root, vee_core::path::canonicalize_path(&sub));
    ed.execute_ex_command("cd ..").await;
    assert_eq!(ed.workspace_root, root);

    // 5. Quoted and unquoted paths containing spaces
    ed.execute_ex_command("cd \"other dir\"").await;
    assert_eq!(
        ed.workspace_root,
        vee_core::path::canonicalize_path(&spaced)
    );
    ed.execute_ex_command("cd ..").await;
    assert_eq!(ed.workspace_root, root);
    ed.execute_ex_command("cd other dir").await;
    assert_eq!(
        ed.workspace_root,
        vee_core::path::canonicalize_path(&spaced)
    );

    // 6. `:cd %:h` jumps to the active buffer's parent directory
    ed.execute_ex_command("cd %:h").await;
    assert_eq!(ed.workspace_root, vee_core::path::canonicalize_path(&deep));

    // 7. Absolute path & `:chdir` alias
    ed.execute_ex_command(&format!("chdir {}", root.display()))
        .await;
    assert_eq!(ed.workspace_root, root);

    // 8. Missing directory & regular file targets fail without changing cwd
    ed.execute_ex_command("cd does_not_exist_xyz").await;
    assert_eq!(ed.workspace_root, root);
    assert!(ed.status_message.contains("Directory not found"));

    ed.execute_ex_command(&format!("cd {}", file_in_deep.display()))
        .await;
    assert_eq!(ed.workspace_root, root);
    assert!(ed.status_message.contains("Not a directory"));

    // 9. Bare `:cd` changes to `$HOME` when home dir exists
    if let Some(home) = crate::config::home_dir()
        && home.is_dir()
    {
        ed.execute_ex_command("cd").await;
        assert_eq!(ed.workspace_root, vee_core::path::canonicalize_path(&home));
    }
}

#[tokio::test]
async fn e2e_cd_cmdline_autocomplete_uses_cmp_path_source() {
    let dir = tempdir().unwrap();
    let root = vee_core::path::canonicalize_path(dir.path());
    std::fs::create_dir_all(root.join("crates/vee-core")).unwrap();
    std::fs::create_dir_all(root.join("crates/vee-editor")).unwrap();
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::fs::create_dir_all(root.join("My Folder")).unwrap();
    std::fs::create_dir_all(root.join(".secret_dir")).unwrap();
    std::fs::write(root.join("README.md"), "# hi\n").unwrap();

    let mut ed = Editor::new(
        root.clone(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    ed.set_zoxide_binary(None);

    let tab = KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE);
    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    let esc = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);

    // 1. `:cd` is suggested as an Ex command
    send_keys(&mut ed, &[key(':'), key('c'), key('d')]).await;
    assert!(ed.cmd_suggestions.iter().any(|s| s.label == "cd"));

    // 2. `:cd ` suggests only non-hidden directories (no files) via `cmp` path source
    send_keys(&mut ed, &[key(' ')]).await;
    let labels: Vec<&str> = ed
        .cmd_suggestions
        .iter()
        .map(|s| s.label.as_str())
        .collect();
    assert!(labels.contains(&"crates/"));
    assert!(labels.contains(&"docs/"));
    assert!(labels.contains(&"My Folder/"));
    assert!(!labels.contains(&"README.md"));
    assert!(!labels.contains(&".secret_dir/"));
    assert!(ed.cmd_suggestions.iter().all(|s| s.kind == "dir"));

    // 3. Typing `.` reveals hidden directories
    send_keys(&mut ed, &[key('.')]).await;
    assert!(ed.cmd_suggestions.iter().any(|s| s.label == ".secret_dir/"));
    send_keys(&mut ed, &[esc]).await;

    // 4. Unique directory match `<Tab>` completes then second `<Tab>` descends into subdirectories
    send_keys(
        &mut ed,
        &[key(':'), key('c'), key('d'), key(' '), key('c'), key('r')],
    )
    .await;
    assert_eq!(ed.cmd_suggestions.len(), 1);
    assert_eq!(ed.cmd_suggestions[0].label, "crates/");
    send_keys(&mut ed, &[tab]).await;
    assert_eq!(ed.cmd_input, "cd crates/");
    send_keys(&mut ed, &[tab]).await;
    assert_eq!(ed.cmd_input, "cd crates/vee-core/");
    send_keys(&mut ed, &[tab]).await;
    assert_eq!(ed.cmd_input, "cd crates/vee-editor/");
    send_keys(&mut ed, &[esc]).await;

    // 5. Completing a directory with spaces and pressing `<Enter>` changes cwd cleanly
    send_keys(
        &mut ed,
        &[
            key(':'),
            key('c'),
            key('d'),
            key(' '),
            key('M'),
            key('y'),
            key(' '),
            key('F'),
        ],
    )
    .await;
    assert!(ed.cmd_suggestions.iter().any(|s| s.label == "My Folder/"));
    send_keys(&mut ed, &[tab]).await;
    assert_eq!(ed.cmd_input, "cd My Folder/");
    send_keys(&mut ed, &[enter]).await;
    assert_eq!(
        ed.workspace_root,
        vee_core::path::join_path(&root, "My Folder")
    );

    // 6. `:cd ..<Tab>` completes `../` and `<Enter>` returns to root
    send_keys(
        &mut ed,
        &[key(':'), key('c'), key('d'), key(' '), key('.'), key('.')],
    )
    .await;
    assert_eq!(ed.cmd_suggestions[0].label, "../");
    send_keys(&mut ed, &[tab]).await;
    assert_eq!(ed.cmd_input, "cd ../");
    send_keys(&mut ed, &[enter]).await;
    assert_eq!(ed.workspace_root, root);

    // 7. Respects `cmp` `"path"` source configuration (`max_item_count` and `enabled`)
    if let Some(s) = ed.config.cmp.sources.iter_mut().find(|s| s.name == "path") {
        s.max_item_count = Some(1);
    }
    send_keys(&mut ed, &[key(':'), key('c'), key('d'), key(' ')]).await;
    assert_eq!(ed.cmd_suggestions.len(), 1);
    send_keys(&mut ed, &[esc]).await;

    if let Some(s) = ed.config.cmp.sources.iter_mut().find(|s| s.name == "path") {
        s.enabled = false;
    }
    send_keys(&mut ed, &[key(':'), key('c'), key('d'), key(' ')]).await;
    assert!(
        ed.cmd_suggestions.is_empty(),
        "disabling cmp path source must disable :cd path autocomplete"
    );
    send_keys(&mut ed, &[esc]).await;
}

#[cfg(unix)]
#[tokio::test]
async fn e2e_cd_bumps_zoxide_score_when_installed() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let sub = root.join("sub");
    let deep = sub.join("deep");
    std::fs::create_dir_all(&deep).unwrap();
    let file = root.join("note.txt");
    std::fs::write(&file, "hi\n").unwrap();

    let log_file = root.join("zoxide_calls.log");
    let mock_zoxide = root.join("mock-zoxide");
    let script = format!(
        "#!/bin/sh\nprintf '%s|%s|%s\\n' \"$1\" \"$2\" \"$3\" >> '{}'\n",
        log_file.display()
    );
    std::fs::write(&mock_zoxide, script).unwrap();
    std::fs::set_permissions(&mock_zoxide, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut ed = Editor::new(
        root.clone(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    ed.set_zoxide_binary(Some(mock_zoxide));

    let wait_for_lines = |expected: usize| -> Vec<String> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            let lines: Vec<String> = std::fs::read_to_string(&log_file)
                .unwrap_or_default()
                .lines()
                .map(str::to_string)
                .collect();
            if lines.len() >= expected || std::time::Instant::now() >= deadline {
                return lines;
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
    };

    // 1. Successful `:cd` commands invoke `zoxide add -- <canonical_dir>`
    ed.execute_ex_command("cd sub").await;
    let lines = wait_for_lines(1);
    assert_eq!(lines, vec![format!("add|--|{}", sub.display())]);

    ed.execute_ex_command("cd deep").await;
    let lines = wait_for_lines(2);
    assert_eq!(
        lines,
        vec![
            format!("add|--|{}", sub.display()),
            format!("add|--|{}", deep.display()),
        ]
    );

    ed.execute_ex_command("cd -").await;
    let lines = wait_for_lines(3);
    assert_eq!(lines[2], format!("add|--|{}", sub.display()));

    // 2. Failed `:cd` (missing dir or regular file) must NOT bump zoxide
    ed.execute_ex_command("cd nonexistent_dir").await;
    ed.execute_ex_command(&format!("cd {}", file.display()))
        .await;
    std::thread::sleep(std::time::Duration::from_millis(80));
    let lines_after_fail = wait_for_lines(3);
    assert_eq!(
        lines_after_fail.len(),
        3,
        "failed :cd must not call zoxide add: {lines_after_fail:?}"
    );

    // 3. When zoxide is not installed, `:cd` still changes cwd without calling zoxide
    ed.set_zoxide_binary(None);
    ed.execute_ex_command("cd ..").await;
    assert_eq!(ed.workspace_root, root);
    std::thread::sleep(std::time::Duration::from_millis(80));
    assert_eq!(wait_for_lines(3).len(), 3);
}

#[tokio::test]
async fn e2e_lualine_search_count_highlights_and_nohl_pop_jumplist() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("search_count.txt");
    std::fs::write(
        &file,
        "header line\nalpha needle one\nbeta needle two\ngamma needle three\ndelta needle four\nfooter line\n",
    )
    .unwrap();

    // Default config disables persistent search highlighting (`hlsearch = false`),
    // and `[editor] hlsearch = true` parses cleanly.
    let mut cfg = EditorConfig::default();
    assert!(!cfg.hlsearch, "hlsearch must default to false");
    let cfg_enabled = EditorConfig::from_toml_str("[editor]\nhlsearch = true\n").unwrap();
    assert!(cfg_enabled.hlsearch);

    cfg.enable_lsp = false;
    cfg.zen.start_enabled = false;
    cfg.hide_cmdline = false;
    cfg.show_line_numbers = false;
    cfg.show_signcolumn = false;
    cfg.listchars.enabled = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    let alt_o = KeyEvent::new(KeyCode::Char('o'), KeyModifiers::ALT);
    let hl_bg = ed.theme.search_match_bg;
    assert_ne!(hl_bg, ed.theme.statusline_mode_visual.bg);

    let render_all = |ed: &mut Editor| -> (Surface, String) {
        let mut s = Surface::new(80, 10);
        ed.render(&mut s);
        // hide_cmdline = false => lualine sits on row h - 2
        let y = s.height - 2;
        let lualine: String = (0..s.width)
            .map(|x| s.cell_at(x, y).map_or(' ', |c| c.ch))
            .collect();
        (s, lualine)
    };

    // 1. Before searching: no `<curr>/<total>` in lualine and no buffer match highlights
    let (s0, ll0) = render_all(&mut ed);
    assert!(!ll0.contains('/'), "unexpected searchcount in {ll0:?}");
    assert_ne!(s0.cell_at(6, 1).unwrap().style.bg, hl_bg);

    // 2. Establish a real pre-search jump: start on line 0, jump to line 6 (`:6`),
    //    then back to line 1 (`:1`). `jumplist` holds [(scratch, 0), (file, 0), (file, line5)].
    ed.execute_ex_command("6").await;
    let line5_pos = ed.active().cursors.primary().head;
    ed.execute_ex_command("1").await;
    assert_eq!(ed.active().cursors.primary().head, 0);
    let pre_search_jumplist = ed.jumplist.clone();
    assert_eq!(
        pre_search_jumplist.last(),
        Some(&(ed.active_buffer, line5_pos))
    );

    // 3. While typing `/needle` (before Enter): lualine does NOT show `<curr>/<total>` yet,
    //    while live incsearch highlights matches with subtle `search_match_bg` (preserving fg)
    send_keys(
        &mut ed,
        &[
            key('/'),
            key('n'),
            key('e'),
            key('e'),
            key('d'),
            key('l'),
            key('e'),
        ],
    )
    .await;
    let (s_typing, ll_typing) = render_all(&mut ed);
    assert!(
        !ll_typing.contains("1/4"),
        "lualine should wait until Enter before showing search count: {ll_typing:?}"
    );
    assert_eq!(s_typing.cell_at(6, 1).unwrap().style.bg, hl_bg);
    assert_eq!(s_typing.cell_at(6, 1).unwrap().style.fg, ed.theme.normal.fg);

    // 4. Pressing `<Enter>` confirms search: lualine shows `1/4`, AND with default `hlsearch = false`
    //    persistent buffer highlights are OFF (like Neovim `vim.o.hlsearch = false`)
    send_keys(&mut ed, &[enter]).await;
    assert!(ed.search_active);
    let (s1_nohl, ll1) = render_all(&mut ed);
    assert!(ll1.contains(" 1/4 "), "expected ' 1/4 ' in {ll1:?}");
    assert_ne!(
        s1_nohl.cell_at(6, 1).unwrap().style.bg,
        hl_bg,
        "persistent search highlight must be off by default (hlsearch = false)"
    );
    assert_ne!(s1_nohl.cell_at(5, 2).unwrap().style.bg, hl_bg);

    // 4b. `:set hlsearch` enables persistent buffer highlights (preserving syntax fg),
    //     `:set nohls` turns them off again, and `:set hls!` toggles them back on
    ed.execute_ex_command("set hlsearch").await;
    assert!(ed.config.hlsearch);
    let (s1, _) = render_all(&mut ed);
    assert_eq!(s1.cell_at(6, 1).unwrap().style.bg, hl_bg); // "alpha needle"
    assert_eq!(s1.cell_at(6, 1).unwrap().style.fg, ed.theme.normal.fg);
    assert_eq!(s1.cell_at(5, 2).unwrap().style.bg, hl_bg); // "beta needle"
    assert_eq!(s1.cell_at(6, 3).unwrap().style.bg, hl_bg); // "gamma needle"
    assert_eq!(s1.cell_at(6, 4).unwrap().style.bg, hl_bg); // "delta needle"
    assert_ne!(s1.cell_at(0, 1).unwrap().style.bg, hl_bg);

    ed.execute_ex_command("set nohls").await;
    assert!(!ed.config.hlsearch);
    assert_ne!(render_all(&mut ed).0.cell_at(6, 1).unwrap().style.bg, hl_bg);
    ed.execute_ex_command("set hls!").await;
    assert!(ed.config.hlsearch);
    assert_eq!(render_all(&mut ed).0.cell_at(6, 1).unwrap().style.bg, hl_bg);

    // 5. `n` advances 2/4 -> 3/4 -> 4/4 -> wraps to 1/4, and `N` goes back to 4/4 -> 3/4
    send_keys(&mut ed, &[key('n')]).await;
    assert!(render_all(&mut ed).1.contains(" 2/4 "));
    send_keys(&mut ed, &[key('n')]).await;
    assert!(render_all(&mut ed).1.contains(" 3/4 "));
    let match3_pos = ed.active().cursors.primary().head;
    send_keys(&mut ed, &[key('n')]).await;
    assert!(render_all(&mut ed).1.contains(" 4/4 "));
    send_keys(&mut ed, &[key('n')]).await;
    assert!(render_all(&mut ed).1.contains(" 1/4 "));
    send_keys(&mut ed, &[key('N')]).await;
    assert!(render_all(&mut ed).1.contains(" 4/4 "));
    send_keys(&mut ed, &[key('N')]).await;
    assert!(render_all(&mut ed).1.contains(" 3/4 "));
    assert_eq!(ed.active().cursors.primary().head, match3_pos);
    // Search jumps were recorded on the jumplist
    assert!(ed.jumplist.len() > pre_search_jumplist.len());

    // 6. `:nohl` clears highlights & lualine count, keeps cursor at match 3, and pops search jumps
    ed.execute_ex_command("nohl").await;
    assert!(!ed.search_active);
    assert!(ed.last_search.is_empty());
    assert_eq!(
        ed.active().cursors.primary().head,
        match3_pos,
        ":nohl must keep cursor in place"
    );
    assert_eq!(
        ed.jumplist, pre_search_jumplist,
        ":nohl must remove all search-pushed entries from jumplist"
    );
    let (s_cleared, ll_cleared) = render_all(&mut ed);
    assert!(
        !ll_cleared.contains("3/4"),
        "lualine searchcount must be cleared after :nohl: {ll_cleared:?}"
    );
    assert_ne!(
        s_cleared.cell_at(6, 1).unwrap().style.bg,
        hl_bg,
        "buffer highlights must be cleared after :nohl"
    );

    // Pressing `n` after `:nohl` is a no-op because search results were cleared
    send_keys(&mut ed, &[key('n')]).await;
    assert_eq!(ed.active().cursors.primary().head, match3_pos);

    // Pressing `Alt+o` jumps straight back to pre-search jump (line 5), skipping all popped search jumps
    send_keys(&mut ed, &[alt_o]).await;
    assert_eq!(ed.active().cursors.primary().head, line5_pos);

    // 7. `*` word search activates count & highlights; editing updates count; `:nohighlight` clears all
    ed.execute_ex_command("2").await; // line 1: "alpha needle one"
    send_keys(&mut ed, &[key('w'), key('*')]).await; // on "needle", jumps to match 2/4
    assert!(ed.search_active);
    assert!(render_all(&mut ed).1.contains(" 2/4 "));
    // Delete line 2 (`dd`) -> removes one `needle`, count immediately updates to 3 total
    send_keys(&mut ed, &[key('d'), key('d')]).await;
    let (_, ll_after_edit) = render_all(&mut ed);
    assert!(
        ll_after_edit.contains("/3 "),
        "expected updated total '/3 ' after deleting a match: {ll_after_edit:?}"
    );
    let cursor_before_nohighlight = ed.active().cursors.primary().head;
    ed.execute_ex_command("nohighlight").await;
    assert!(!ed.search_active);
    assert_eq!(
        ed.active().cursors.primary().head,
        cursor_before_nohighlight
    );
    assert!(!render_all(&mut ed).1.contains("/3 "));

    // 7b. Standard Neovim aliases `:noh` and `:nohlsearch` also clear active search
    send_keys(
        &mut ed,
        &[
            key('/'),
            key('n'),
            key('e'),
            key('e'),
            key('d'),
            key('l'),
            key('e'),
            enter,
        ],
    )
    .await;
    assert!(ed.search_active);
    ed.execute_ex_command("noh").await;
    assert!(!ed.search_active);
    send_keys(
        &mut ed,
        &[
            key('/'),
            key('n'),
            key('e'),
            key('e'),
            key('d'),
            key('l'),
            key('e'),
            enter,
        ],
    )
    .await;
    assert!(ed.search_active);
    ed.execute_ex_command("nohlsearch").await;
    assert!(!ed.search_active);

    // 8. Pattern not found does not activate search count or pollute jumplist
    let jl_before_miss = ed.jumplist.clone();
    send_keys(&mut ed, &[key('/'), key('z'), key('z'), key('z'), enter]).await;
    assert!(!ed.search_active);
    assert!(ed.status_message.contains("Pattern not found"));
    assert_eq!(ed.jumplist, jl_before_miss);
    assert!(!render_all(&mut ed).1.contains('/'));

    // 9. Ex command completion suggests `nohl` / `nohighlight` / `nohlsearch` (not `nosh` / `nosearch`)
    //    and `:set` suggests `hlsearch` / `hls` / `nohlsearch`
    send_keys(&mut ed, &[key(':'), key('n'), key('o'), key('h')]).await;
    assert!(ed.cmd_suggestions.iter().any(|s| s.label == "nohl"));
    assert!(ed.cmd_suggestions.iter().any(|s| s.label == "nohighlight"));
    assert!(ed.cmd_suggestions.iter().any(|s| s.label == "nohlsearch"));
    assert!(!ed.cmd_suggestions.iter().any(|s| s.label == "nosh"));
    assert!(!ed.cmd_suggestions.iter().any(|s| s.label == "nosearch"));

    let esc = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
    send_keys(
        &mut ed,
        &[
            esc,
            key(':'),
            key('s'),
            key('e'),
            key('t'),
            key(' '),
            key('h'),
            key('l'),
        ],
    )
    .await;
    assert!(ed.cmd_suggestions.iter().any(|s| s.label == "hls"));
    assert!(ed.cmd_suggestions.iter().any(|s| s.label == "hlsearch"));
}
