use super::*;

#[tokio::test]
async fn e2e_spider_enabled_by_default_moves_by_subwords() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("camel.rs");
    std::fs::write(&file, "camelCase_snake_word\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    assert!(cfg.spider.enabled);
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // `w` moves from `camel` -> `Case` (col 5) -> `_` (col 9) -> `snake` (col 10)
    send_keys(&mut ed, &[key('w')]).await;
    assert_eq!(ed.active().cursors.primary().head, 5);
    send_keys(&mut ed, &[key('b')]).await;
    assert_eq!(ed.active().cursors.primary().head, 0);
    // `dw` deletes only `camel`, leaving `Case_snake_word`
    send_keys(&mut ed, &[key('d'), key('w')]).await;
    assert_eq!(ed.active().text(), "Case_snake_word\n");
}

#[tokio::test]
async fn e2e_vij_selects_inside_any_quotes() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("quotes.txt");
    std::fs::write(&file, "let a = \"hello 'world'\" + `tick`;\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // From start of line, `vij` selects inside the nearest quote (`hello 'world'`)
    send_keys(&mut ed, &[key('v'), key('i'), key('j')]).await;
    assert_eq!(ed.mode, Mode::Visual);
    assert_eq!(ed.visual_primary_selection_text(), "hello 'world'");

    // Exit visual, move inside `'world'` (col 17), `dij` deletes `world` (innermost quote!)
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    ed.active_mut().cursors = CursorSet::single(Cursor::point(17));
    send_keys(&mut ed, &[key('d'), key('i'), key('j')]).await;
    assert_eq!(ed.active().text(), "let a = \"hello ''\" + `tick`;\n");

    // Move inside `` `tick` `` and `vij` selects `tick`
    let tick_pos = ed.active().text().find("tick").unwrap();
    ed.active_mut().cursors = CursorSet::single(Cursor::point(tick_pos));
    send_keys(&mut ed, &[key('v'), key('i'), key('j')]).await;
    assert_eq!(ed.visual_primary_selection_text(), "tick");
}

#[tokio::test]
async fn e2e_long_line_scrolls_horizontally_to_keep_cursor_on_screen() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("long.txt");
    let long_line = "x".repeat(200) + "\n";
    std::fs::write(&file, &long_line).unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.wrap = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // Jump to end of 200-char line (`$`)
    send_keys(&mut ed, &[key('$')]).await;
    let mut surface = Surface::new(40, 12);
    let pos = ed.render(&mut surface);
    assert!(
        ed.active().scroll_col > 150,
        "expected horizontal scroll, got {}",
        ed.active().scroll_col
    );
    let (cx, cy) = pos.expect("cursor must remain on-screen");
    assert!(cx < 40, "cursor x={cx} went off-screen");
    assert_eq!(cy, 0);

    // Jump back to start of line (`0`) -> scrolls back to 0
    send_keys(&mut ed, &[key('0')]).await;
    let pos2 = ed.render(&mut surface);
    assert_eq!(ed.active().scroll_col, 0);
    assert!(pos2.is_some());
}

#[tokio::test]
async fn e2e_insert_mode_arrow_navigation() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("arrows.txt");
    std::fs::write(&file, "abcd\nefgh\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    send_keys(
        &mut ed,
        &[
            key('i'),
            KeyEvent::new(KeyCode::Right, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Right, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Down, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Left, KeyModifiers::NONE),
            key('X'),
            KeyEvent::new(KeyCode::Up, KeyModifiers::NONE),
            key('Y'),
        ],
    )
    .await;
    assert_eq!(ed.mode, Mode::Insert);
    assert_eq!(ed.active().text(), "abYcd\neXfgh\n");
}

#[tokio::test]
async fn e2e_neovim_keybindings_and_themes() {
    let dir = tempdir().unwrap();
    let sub = dir.path().join("child");
    std::fs::create_dir(&sub).unwrap();
    let file = sub.join("demo.txt");
    std::fs::write(&file, "    hello (world) foo\nfoo bar foo").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );

    // Default theme is gruvbox with pure black background (#000000)
    assert_eq!(ed.theme.name, "gruvbox");
    assert_eq!(
        ed.theme.normal.bg,
        crossterm::style::Color::Rgb { r: 0, g: 0, b: 0 }
    );

    // Live theme switching via :theme
    ed.execute_ex_command("theme gruvbox-transparent").await;
    assert_eq!(ed.theme.normal.bg, crossterm::style::Color::Reset);
    ed.execute_ex_command("theme gruvbox").await;
    assert_eq!(
        ed.theme.normal.bg,
        crossterm::style::Color::Rgb { r: 0, g: 0, b: 0 }
    );

    ed.open_path(&file).await.unwrap();

    // `H` jumps to first non-blank ('h' at col 4), `L` jumps to EOL
    send_keys(&mut ed, &[key('H')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (0, 4)
    );
    send_keys(&mut ed, &[key('L')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (0, 20)
    );

    // `gm` jumps to matching bracket
    send_keys(&mut ed, &[key('0'), key('f'), key('('), key('g'), key('m')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (0, 16)
    );

    // `<C-d>` is explicitly unmapped in Neovim config (cursor stays on line 0)
    send_keys(&mut ed, &[ctrl('d')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        0
    );

    // `<A-d>` scrolls down half-page (moves to line 1)
    send_keys(&mut ed, &[alt('d')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        1
    );

    // `gA` adds cursors on ALL occurrences of "foo" (3 total)
    send_keys(&mut ed, &[key('0'), key('g'), key('A')]).await;
    assert_eq!(ed.active().cursors.len(), 3);
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    assert_eq!(ed.active().cursors.len(), 1);

    // Visual `p` pastes without overwriting unnamed register
    send_keys(&mut ed, &[key('G'), key('0'), key('y'), key('i'), key('w')]).await; // yank "foo" on last line
    send_keys(&mut ed, &[key('w'), key('v'), key('i'), key('w'), key('p')]).await; // replace "bar" with "foo"
    assert!(ed.active().text().contains("foo foo foo"));
    // Unnamed register still holds "foo" (not "bar")!
    assert_eq!(ed.registers.get(None).unwrap().text, "foo");

    // `<leader>o` opens Oil in `child/` with cursor on `sample.rs`; pressing `k` + `l` on `../` navigates to parent
    // and places the cursor on `child/` (the directory we came from, not `../`)!
    send_keys(&mut ed, &[key(' '), key('o')]).await;
    assert!(matches!(ed.active().kind, BufferKind::Oil(_)));
    assert!(ed.active().text().starts_with("../\n"));
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        1
    );
    send_keys(&mut ed, &[key('k'), key('l')]).await;
    if let BufferKind::Oil(p) = &ed.active().kind {
        assert_eq!(*p, dir.path().canonicalize().unwrap());
        let cur_line = ed
            .active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0;
        let line_text = ed.active().rope.line(cur_line).to_string();
        assert!(
            line_text.contains("child/"),
            "expected cursor on 'child/' after going back, got line {cur_line}: {line_text:?}"
        );
    } else {
        panic!("expected Oil buffer after navigating to ../");
    }

    // Entering `child/` again and pressing `h` to go back also lands on `child/`
    send_keys(&mut ed, &[key('l')]).await;
    assert!(matches!(ed.active().kind, BufferKind::Oil(ref p) if p.ends_with("child")));
    send_keys(&mut ed, &[key('h')]).await;
    let cur_line = ed
        .active()
        .cursor_line_col(ed.active().cursors.primary().head)
        .0;
    assert!(
        ed.active()
            .rope
            .line(cur_line)
            .to_string()
            .contains("child/")
    );

    // At filesystem root (`/`), pressing `h` or `-` must stop at `/` instead of jumping to `.`
    #[cfg(unix)]
    {
        let root_id = ed.open_oil("/", true).unwrap();
        assert_eq!(ed.active().kind, BufferKind::Oil(PathBuf::from("/")));
        assert!(!ed.active().text().starts_with("../"));
        send_keys(&mut ed, &[key('j')]).await;
        let cursor_before = ed.active().cursors.primary().head;
        send_keys(&mut ed, &[key('h')]).await;
        assert_eq!(ed.active_buffer, root_id);
        assert_eq!(ed.active().kind, BufferKind::Oil(PathBuf::from("/")));
        assert_eq!(ed.active().cursors.primary().head, cursor_before);
        send_keys(&mut ed, &[key('-')]).await;
        assert_eq!(ed.active_buffer, root_id);
        assert_eq!(ed.active().kind, BufferKind::Oil(PathBuf::from("/")));
        assert_eq!(ed.active().cursors.primary().head, cursor_before);
    }

    // Zen mode starts enabled by default: `<leader>z` toggles it off (showing line numbers) and back on!
    assert!(ed.zen_mode);
    assert!(!ed.config.show_line_numbers);
    assert!(ed.config.show_signcolumn);
    send_keys(&mut ed, &[key(' '), key('z')]).await;
    assert!(!ed.zen_mode);
    assert!(ed.config.show_line_numbers);
    assert!(ed.config.show_signcolumn);
    send_keys(&mut ed, &[key(' '), key('z')]).await;
    assert!(ed.zen_mode);
    assert!(!ed.config.show_line_numbers);
    assert!(ed.config.show_signcolumn);
}

#[tokio::test]
async fn e2e_write_conflict_prompt_and_force_write() {
    let (_d, file, mut ed) = dirty_file_editor("one\n").await;
    write_externally(&file, "disk\n");
    // `:w` before the periodic check noticed the change -> (y/n) prompt, `n` aborts
    ed.execute_ex_command("w").await;
    assert!(matches!(
        ed.pending_prompt,
        Some(PromptKind::WriteConflict { .. })
    ));
    send_keys(&mut ed, &[key('n')]).await;
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "disk\n");
    assert!(ed.active().dirty);
    // `y` overwrites
    ed.execute_ex_command("w").await;
    send_keys(&mut ed, &[key('y')]).await;
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "one!\n");
    assert!(!ed.active().dirty);
    // `:w!` overwrites without asking
    send_keys(&mut ed, &[key('x')]).await;
    write_externally(&file, "disk2\n");
    ed.execute_ex_command("w!").await;
    assert!(ed.pending_prompt.is_none());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "one\n");
}

#[tokio::test]
async fn e2e_markdown_enter_and_o_after_colon_do_not_add_indent() {
    let dir = tempfile::tempdir().unwrap();
    let md_file = dir.path().join("notes.md");
    std::fs::write(&md_file, "Summary:\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&md_file).await.unwrap();

    // Insert mode: A + Enter + "line" + Esc should NOT indent
    send_keys(
        &mut ed,
        &[
            key('A'),
            KeyEvent::from(KeyCode::Enter),
            key('a'),
            KeyEvent::from(KeyCode::Esc),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), "Summary:\na\n");

    // Normal mode `o` on line ending with `:` also should NOT indent
    send_keys(
        &mut ed,
        &[key('k'), key('o'), key('b'), KeyEvent::from(KeyCode::Esc)],
    )
    .await;
    assert_eq!(ed.active().text(), "Summary:\nb\na\n");
}

#[tokio::test]
async fn e2e_dap_last_paragraph_keeps_cursor_visible() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("paras.txt");
    std::fs::write(
        &file,
        "first line\nsecond line\n\nlast para 1\nlast para 2\n",
    )
    .unwrap();

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // Move to last paragraph and run `dap`
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('G'), KeyModifiers::SHIFT),
            KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE),
        ],
    )
    .await;

    assert_eq!(ed.active().text(), "first line\nsecond line\n");
    let mut surface = Surface::new(80, 24);
    let cursor_pos = ed.render(&mut surface);
    assert!(
        cursor_pos.is_some(),
        "cursor must remain visible after dap on last paragraph"
    );
    let (line, _) = ed
        .active()
        .cursor_line_col(ed.active().cursors.primary().head);
    assert!(line < ed.active().line_count());

    // Also delete the remaining paragraph with `dap` -> buffer empty, cursor still visible
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), "");
    let cursor_pos2 = ed.render(&mut surface);
    assert!(
        cursor_pos2.is_some(),
        "cursor must remain visible after dap empties buffer"
    );
}

#[tokio::test]
async fn e2e_jk_preserves_column_after_horizontal_motions() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("cols.txt");
    std::fs::write(
        &file,
        "alpha beta gamma\n0123456789abcdef\nshort\n0123456789abcdef\n",
    )
    .unwrap();

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // Press `j` at col 0 (sets sticky_col = Some(0)), then `w` (moves to col 6? actually on line 1 `0123456789abcdef` let's use line 0 -> j -> k -> w -> j)
    // Start line 0 col 0, press `j` then `k` (sticky_col becomes Some(0)), then `w` to col 6 (`beta`),
    // then `j` -> must stay at col 6, NOT snap back to col 0!
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('w'), KeyModifiers::NONE),
        ],
    )
    .await;
    let (l0, c0) = ed
        .active()
        .cursor_line_col(ed.active().cursors.primary().head);
    assert_eq!((l0, c0), (0, 6));

    // Move down to line 1 -> must stay at col 6
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE)],
    )
    .await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (1, 6)
    );

    // Move down across shorter line ("short", len 5 -> col 4), then down again -> restores col 6!
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (3, 6)
    );

    // Move back up to line 1 -> still col 6!
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (1, 6)
    );
}

#[tokio::test]
async fn e2e_count_prefix_for_paste_operators_and_actions() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("counts.txt");
    std::fs::write(&file, "ab\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.spider.enabled = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg.clone(),
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // 1. Charwise `10p`: yank `a` with `yl`, then `10p` -> `a` + 10*'a' + `b\n`
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('0'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), "aaaaaaaaaaab\n");

    // 2. Linewise `3p`: `yy` then `3p` -> 4 total lines
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('3'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.active().line_count(), 4);

    // 3. `2d3w` multiplies counts (2 * 3 = 6 words, NOT 23!)
    let file2 = dir.path().join("words.txt");
    std::fs::write(&file2, "w1 w2 w3 w4 w5 w6 w7 w8\n").unwrap();
    ed.open_path(&file2).await.unwrap();
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('3'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('w'), KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), "w7 w8\n");

    // 4. `5rx` replaces 5 characters
    let file3 = dir.path().join("rep.txt");
    std::fs::write(&file3, "abcdefg\n").unwrap();
    ed.open_path(&file3).await.unwrap();
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('5'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), "xxxxxfg\n");

    // 5. `3J` joins 3 lines
    let file4 = dir.path().join("join.txt");
    std::fs::write(&file4, "one\ntwo\nthree\nfour\n").unwrap();
    ed.open_path(&file4).await.unwrap();
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('3'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('J'), KeyModifiers::SHIFT),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), "one two three\nfour\n");
}

#[tokio::test]
async fn e2e_system_clipboard_unnamedplus_and_explicit_register() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("clip.txt");
    std::fs::write(&file, "hello world\nsecond line\n").unwrap();

    let shared_clip = Arc::new(MemoryClipboard::new(Some("EXTERNAL")));
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    assert!(
        cfg.uses_system_clipboard(),
        "default config should use system clipboard"
    );

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.clipboard = shared_clip.clone();
    ed.open_path(&file).await.unwrap();

    // 1. Plain `p` pastes directly from the external OS clipboard!
    send_keys(&mut ed, &[key('p')]).await;
    assert!(ed.active().text().starts_with("hEXTERNALello world"));

    // 2. Plain `yy` writes directly to the OS clipboard!
    send_keys(&mut ed, &[key('y'), key('y')]).await;
    assert_eq!(shared_clip.get().as_deref(), Some("hEXTERNALello world\n"));

    // 3. With `clipboard = "none"`, plain `y`/`p` stay internal while `"+y`/`"+p` use OS clipboard
    ed.execute_ex_command("set clipboard=none").await;
    assert!(!ed.config.uses_system_clipboard());
    shared_clip.set("FROM_BROWSER");

    // Plain `p` pastes the internal unnamed register, NOT "FROM_BROWSER"
    send_keys(&mut ed, &[key('p')]).await;
    assert!(!ed.active().text().contains("FROM_BROWSER"));

    // Explicit `"+p` pastes "FROM_BROWSER" from the OS clipboard
    send_keys(&mut ed, &[key('"'), key('+'), key('p')]).await;
    assert!(ed.active().text().contains("FROM_BROWSER"));
}

#[tokio::test]
async fn e2e_cursor_always_visible_with_word_boundary_wrap() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("wrap.txt");
    // 4 lines with words that wrap onto extra visual rows at word boundaries
    std::fs::write(
        &file,
        "short1\nshort2\nabcdefghij 123456789012345 1234567890\nabcdefghij 123456789012345 1234567890\n",
    )
    .unwrap();

    let mut cfg = EditorConfig::default();
    cfg.wrap = true;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // Small viewport (26 cols -> ~20 text cols, 8 rows -> 6 text rows)
    let mut surface = Surface::new(26, 8);
    assert!(ed.render(&mut surface).is_some());

    // Move to bottom line, append long words at EOL so word-boundary wrapping pushes past text_h
    let keys = [
        KeyEvent::new(KeyCode::Char('G'), KeyModifiers::SHIFT),
        KeyEvent::new(KeyCode::Char('A'), KeyModifiers::SHIFT),
        KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('w'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('o'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('3'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('4'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('5'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('6'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('7'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('8'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('9'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('0'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
    ];
    for k in keys {
        ed.handle_key(k).await;
        assert!(
            ed.render(&mut surface).is_some(),
            "cursor disappeared under word-boundary wrap after {k:?}"
        );
    }
}

#[tokio::test]
async fn e2e_jk_scrolls_to_eof_through_overflowing_and_wide_wrapped_lines() {
    let dir = tempdir().unwrap();

    // Helper: collect all rendered text rows of a surface (excluding bottom status/cmdline).
    let surface_text = |surface: &Surface, text_h: u16| -> String {
        (0..text_h)
            .map(|y| {
                (0..surface.width)
                    .map(|x| surface.cell_at(x, y).map_or(' ', |c| c.ch))
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    // Case 1: Single overflowing line taller than viewport height (> text_h visual rows),
    // followed by normal lines to EOF.
    let single_big = dir.path().join("single_overflow.txt");
    let mut long_line = String::new();
    for i in 0..20u8 {
        let ch = (b'A' + i) as char;
        for _ in 0..10 {
            long_line.push(ch);
        }
    }
    // 200 chars -> 20 visual rows on text_w = 10, inside a viewport of text_h = 8!
    std::fs::write(
        &single_big,
        format!("TOP_LINE\n{long_line}\nAFTER_BIG\nFINAL_EOF\n"),
    )
    .unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.wrap = true;
    cfg.scrolloff = 2;
    cfg.show_line_numbers = false;
    cfg.show_signcolumn = true; // gutter_w = 2
    cfg.hide_cmdline = true;
    cfg.listchars.enabled = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg.clone(),
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&single_big).await.unwrap();

    // Width 12 -> text_w = 10; height 9 with hide_cmdline -> text_h = 8.
    let mut surface = Surface::new(12, 9);
    assert!(ed.render(&mut surface).is_some());
    assert_eq!(ed.last_viewport_text_width, 10);

    let mut saw_sub_row_scroll = false;
    let last_line_idx = ed.active().line_count() - 1;
    for step in 0..40 {
        let pos = ed.render(&mut surface);
        let (cx, cy) = pos
            .unwrap_or_else(|| panic!("cursor vanished on step {step} while moving down with j"));
        let head = ed.active().cursors.primary().head;
        let expected_ch = ed.active().rope.char(head);
        let rendered_ch = surface.cell_at(cx, cy).unwrap().ch;
        assert_eq!(
            rendered_ch, expected_ch,
            "cursor at ({cx},{cy}) rendered '{rendered_ch}' instead of '{expected_ch}' on step {step}"
        );
        if ed.active().scroll_sub_row > 0 {
            saw_sub_row_scroll = true;
        }
        if ed.active().cursor_line_col(head).0 == last_line_idx {
            break;
        }
        ed.handle_key(key('j')).await;
    }
    assert!(
        saw_sub_row_scroll,
        "viewport must sub-row scroll inside an overflowing line taller than text_h"
    );
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        last_line_idx,
        "j must reach the last line of the file"
    );
    assert!(
        surface_text(&surface, 8).contains("FINAL_EOF"),
        "EOF line must be visibly rendered on screen after scrolling down with j"
    );

    // Now walk all the way back up with `k` through the overflowing line to line 0.
    for step in 0..40 {
        let pos = ed.render(&mut surface);
        let (cx, cy) =
            pos.unwrap_or_else(|| panic!("cursor vanished on step {step} while moving up with k"));
        let head = ed.active().cursors.primary().head;
        let expected_ch = ed.active().rope.char(head);
        let rendered_ch = surface.cell_at(cx, cy).unwrap().ch;
        assert_eq!(
            rendered_ch, expected_ch,
            "k step {step}: cursor at ({cx},{cy}) rendered '{rendered_ch}' instead of '{expected_ch}'"
        );
        if ed.active().cursor_line_col(head).0 == 0 {
            break;
        }
        ed.handle_key(key('k')).await;
    }
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        0
    );
    assert!(surface_text(&surface, 8).contains("TOP_LINE"));

    // Case 2: Multiple overflowing lines with high scrolloff (scrolloff = 8) AND
    // 2-cell wide Unicode characters (emojis) that overflow display width even when
    // char_count <= text_w.
    let wide_file = dir.path().join("wide_overflow.txt");
    let mut wide_content = String::new();
    for i in 0..25 {
        // 12 wide emojis = 24 display cols > text_w (18), even though 12 chars < 18!
        wide_content.push_str(&format!("{i:02}🔥🔥🔥🔥🔥🔥🔥🔥🔥🔥🔥🔥\n"));
    }
    wide_content.push_str("WIDE_EOF_MARKER\n");
    std::fs::write(&wide_file, &wide_content).unwrap();

    let mut cfg2 = cfg;
    cfg2.scrolloff = 8;
    let mut ed2 = Editor::new(
        dir.path().to_path_buf(),
        cfg2,
        LanguagesConfig::default(),
        false,
    );
    ed2.open_path(&wide_file).await.unwrap();

    // Width 20 -> text_w = 18; height 21 -> text_h = 20.
    let mut surface2 = Surface::new(20, 21);
    assert!(ed2.render(&mut surface2).is_some());
    let last_wide_line = ed2.active().line_count() - 1;
    for step in 0..120 {
        let pos = ed2.render(&mut surface2);
        let (cx, cy) =
            pos.unwrap_or_else(|| panic!("wide-char wrap cursor vanished on j step {step}"));
        let head = ed2.active().cursors.primary().head;
        let expected_ch = ed2.active().rope.char(head);
        assert_eq!(
            surface2.cell_at(cx, cy).unwrap().ch,
            expected_ch,
            "wide-char j step {step} cursor cell mismatch"
        );
        if ed2.active().cursor_line_col(head).0 == last_wide_line {
            break;
        }
        ed2.handle_key(key('j')).await;
    }
    assert_eq!(
        ed2.active()
            .cursor_line_col(ed2.active().cursors.primary().head)
            .0,
        last_wide_line
    );
    assert!(
        surface_text(&surface2, 20).contains("WIDE_EOF_MARKER"),
        "WIDE_EOF_MARKER must be visibly rendered after scrolling down with j"
    );
}

#[tokio::test]
async fn e2e_ctrl_backspace_stays_on_current_line() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("block.rs");
    std::fs::write(&file, "foo {\n    \n}\n").unwrap();

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // Move to line 1, append at end of 4-space indentation: `foo {\n    |\n}\n`
    send_keys(&mut ed, &[key('j'), key('A')]).await;
    assert_eq!(ed.mode, Mode::Insert);

    // First Ctrl+Backspace removes only the 4 spaces on line 1, leaving `foo {\n|\n}\n`
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Backspace, KeyModifiers::CONTROL)],
    )
    .await;
    assert_eq!(ed.active().rope.to_string(), "foo {\n\n}\n");
    assert_eq!(ed.active().cursors.primary().head, 6);

    // Second Ctrl+Backspace at column 0 deletes only the newline, joining with `foo {`
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Backspace, KeyModifiers::CONTROL)],
    )
    .await;
    assert_eq!(ed.active().rope.to_string(), "foo {\n}\n");
    assert_eq!(ed.active().cursors.primary().head, 5);
}

#[tokio::test]
async fn e2e_open_below_o_matches_insert_smart_enter_indentation() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    let mut ed = Editor::new(
        root.to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );

    // 1. Rust 4-space file: block opener, indented body line, closing brace, single-line `{}`
    let rs_file = root.join("main.rs");
    std::fs::write(&rs_file, "fn main() {\n    let a = 1;\n}\nfn empty() {}\n").unwrap();
    ed.open_path(&rs_file).await.unwrap();

    // `o` on `fn main() {` (cursor at col 0) -> inserts 4 spaces
    send_keys(
        &mut ed,
        &[
            key('o'),
            key('x'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(
        ed.active().text(),
        "fn main() {\n    x\n    let a = 1;\n}\nfn empty() {}\n"
    );

    // `o` on `    let a = 1;` -> preserves 4 spaces
    send_keys(
        &mut ed,
        &[
            key('j'),
            key('o'),
            key('y'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(
        ed.active().text(),
        "fn main() {\n    x\n    let a = 1;\n    y\n}\nfn empty() {}\n"
    );

    // `o` on closing `}` -> 0 spaces (must not over-indent after closed block)
    send_keys(
        &mut ed,
        &[
            key('j'),
            key('o'),
            key('z'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(
        ed.active().text(),
        "fn main() {\n    x\n    let a = 1;\n    y\n}\nz\nfn empty() {}\n"
    );

    // `o` on `fn empty() {}` -> 0 spaces
    send_keys(
        &mut ed,
        &[
            key('j'),
            key('o'),
            key('w'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(
        ed.active().text(),
        "fn main() {\n    x\n    let a = 1;\n    y\n}\nz\nfn empty() {}\nw\n"
    );

    // 2. Tab-indented Go file: `o` on `\tif true {` -> inserts `\t\t`
    let go_file = root.join("main.go");
    std::fs::write(&go_file, "func main() {\n\tif true {\n\t\treturn\n\t}\n}\n").unwrap();
    ed.open_path(&go_file).await.unwrap();
    send_keys(
        &mut ed,
        &[
            key('j'),
            key('o'),
            key('a'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(
        ed.active().text(),
        "func main() {\n\tif true {\n\t\ta\n\t\treturn\n\t}\n}\n"
    );

    // 3. 2-space JS file: `o` on `  if (ok) {` -> inserts 4 spaces
    let js_file = root.join("app.js");
    std::fs::write(
        &js_file,
        "function f() {\n  if (ok) {\n    return 1;\n  }\n}\n",
    )
    .unwrap();
    ed.open_path(&js_file).await.unwrap();
    send_keys(
        &mut ed,
        &[
            key('j'),
            key('o'),
            key('b'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(
        ed.active().text(),
        "function f() {\n  if (ok) {\n    b\n    return 1;\n  }\n}\n"
    );

    // 4. Python file: `o` on `def other():` -> inserts 4 spaces
    let py_file = root.join("app.py");
    std::fs::write(&py_file, "def greet():\n    return 1\n\ndef other():\n").unwrap();
    ed.open_path(&py_file).await.unwrap();
    let line3_start = ed.active().rope.line_to_char(3);
    ed.active_mut().cursors = CursorSet::single(Cursor::point(line3_start));
    send_keys(
        &mut ed,
        &[
            key('o'),
            key('p'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(
        ed.active().text(),
        "def greet():\n    return 1\n\ndef other():\n    p\n"
    );

    // 5. Multi-cursor `o` across two different lines
    let mc_file = root.join("multi.rs");
    std::fs::write(&mc_file, "fn a() {\n    let x = 1;\n}\n").unwrap();
    ed.open_path(&mc_file).await.unwrap();
    let l0 = ed.active().rope.line_to_char(0);
    let l1 = ed.active().rope.line_to_char(1);
    ed.active_mut().cursors =
        CursorSet::from_cursors(vec![Cursor::point(l0), Cursor::point(l1)], 0);
    send_keys(
        &mut ed,
        &[
            key('o'),
            key('m'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(
        ed.active().text(),
        "fn a() {\n    m\n    let x = 1;\n    m\n}\n"
    );
}

#[tokio::test]
async fn e2e_indent_guides_and_focused_scope_color_change() {
    let dir = tempfile::tempdir().unwrap();
    let lua_file = dir.path().join("lualine.lua");
    let src = concat!(
        "return {\n",
        "  opts = function()\n",
        "    return {\n",
        "      options = {\n",
        "        icons = true,\n",
        "        disabl = {\n",
        "          stat = 1,\n",
        "        },\n",
        "      },\n",
        "    }\n",
        "  end,\n",
        "}\n",
    );
    std::fs::write(&lua_file, src).unwrap();

    let mut cfg = EditorConfig::default();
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
    ed.open_path(&lua_file).await.unwrap();

    // Cursor on 'o' of `options = {` (line 3, col 6)
    let opt_pos = ed.active().rope.line_to_char(3) + 6;
    ed.active_mut().cursors = CursorSet::single(Cursor::point(opt_pos));

    let mut surface = Surface::new(60, 16);
    ed.render(&mut surface);

    // Line 4 (`        icons = true,`) has dim guides at cols 0, 2, 4 and focused scope guide at col 6
    for col in [0u16, 2, 4] {
        let c = surface.cell_at(col, 4).unwrap();
        assert_eq!(c.ch, '│');
        assert_eq!(c.style.fg, ed.theme.indent_guide.fg);
    }
    let scope_c = surface.cell_at(6, 4).unwrap();
    assert_eq!(scope_c.ch, '│');
    assert_eq!(scope_c.style.fg, ed.theme.indent_guide_scope.fg);

    // Move cursor to `stat = 1,` (line 6, col 10): focused scope shifts to col 8
    let stat_pos = ed.active().rope.line_to_char(6) + 10;
    ed.active_mut().cursors = CursorSet::single(Cursor::point(stat_pos));
    ed.render(&mut surface);
    assert_eq!(surface.cell_at(8, 6).unwrap().ch, '│');
    assert_eq!(
        surface.cell_at(8, 6).unwrap().style.fg,
        ed.theme.indent_guide_scope.fg
    );
    assert_eq!(
        surface.cell_at(6, 6).unwrap().style.fg,
        ed.theme.indent_guide.fg
    );

    // Disabling indent guides hides them
    ed.config.indent.enabled = false;
    ed.render(&mut surface);
    assert_ne!(surface.cell_at(0, 4).unwrap().ch, '│');
    assert_ne!(surface.cell_at(6, 4).unwrap().ch, '│');
}

#[tokio::test]
async fn e2e_insert_mode_undo_grouping_and_breaks() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("undo.txt");
    std::fs::write(&file, "hello").unwrap();
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // 1. Insert session (" world") undone in a single `u`, redone in a single `<C-r>`
    send_keys(
        &mut ed,
        &[
            key('A'),
            key(' '),
            key('w'),
            key('o'),
            key('r'),
            key('l'),
            key('d'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), "hello world");

    send_keys(&mut ed, &[key('u')]).await;
    assert_eq!(ed.active().text(), "hello");

    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL)],
    )
    .await;
    assert_eq!(ed.active().text(), "hello world");

    // 2. `o` + typed text undone in a single `u`
    send_keys(
        &mut ed,
        &[
            key('o'),
            key('l'),
            key('i'),
            key('n'),
            key('e'),
            key('2'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), "hello world\nline2");
    send_keys(&mut ed, &[key('u')]).await;
    assert_eq!(ed.active().text(), "hello world");

    // 3. `<C-g>u` splits an insert session into two undo blocks
    send_keys(
        &mut ed,
        &[
            key('A'),
            key('!'),
            KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL),
            key('u'),
            key('?'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), "hello world!?");
    send_keys(&mut ed, &[key('u')]).await;
    assert_eq!(ed.active().text(), "hello world!");
    send_keys(&mut ed, &[key('u')]).await;
    assert_eq!(ed.active().text(), "hello world");

    // 4. Arrow-key movement inside Insert mode breaks undo block
    send_keys(
        &mut ed,
        &[
            key('A'),
            key('a'),
            key('b'),
            KeyEvent::new(KeyCode::Left, KeyModifiers::NONE),
            key('X'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), "hello worldaXb");
    send_keys(&mut ed, &[key('u')]).await;
    assert_eq!(ed.active().text(), "hello worldab");
    send_keys(&mut ed, &[key('u')]).await;
    assert_eq!(ed.active().text(), "hello world");
}

#[tokio::test]
async fn e2e_bracket_space_inserts_blank_lines_below_and_above() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("lines.txt");
    std::fs::write(&file, "alpha\nbeta\ngamma\n").unwrap();
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // Move to "beta" col 2 ('t')
    send_keys(&mut ed, &[key('j'), key('l'), key('l')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (1, 2)
    );

    // `]<Space>` inserts 1 blank line below and keeps cursor at (1, 2) in Normal mode
    send_keys(&mut ed, &[key(']'), key(' ')]).await;
    assert_eq!(ed.mode, Mode::Normal);
    assert_eq!(ed.active().text(), "alpha\nbeta\n\ngamma\n");
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (1, 2)
    );

    // `[<Space>` inserts 1 blank line above and keeps cursor on "beta" col 2 (now line 2)
    send_keys(&mut ed, &[key('['), key(' ')]).await;
    assert_eq!(ed.mode, Mode::Normal);
    assert_eq!(ed.active().text(), "alpha\n\nbeta\n\ngamma\n");
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (2, 2)
    );

    // `2]<Space>` inserts 2 blank lines below in a single undoable transaction
    send_keys(&mut ed, &[key('2'), key(']'), key(' ')]).await;
    assert_eq!(ed.active().text(), "alpha\n\nbeta\n\n\n\ngamma\n");
    send_keys(&mut ed, &[key('u')]).await;
    assert_eq!(ed.active().text(), "alpha\n\nbeta\n\ngamma\n");

    // `]o` no longer inserts blank lines
    send_keys(&mut ed, &[key(']'), key('o')]).await;
    assert_eq!(ed.active().text(), "alpha\n\nbeta\n\ngamma\n");
}

#[tokio::test]
async fn e2e_zz_and_half_page_scroll_centering_option() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("scroll.txt");
    let text: String = (0..100).map(|i| format!("line {i}\n")).collect();
    std::fs::write(&file, &text).unwrap();
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.scrolloff = 2;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();
    ed.last_viewport_height = 20;

    // Move cursor to line 50 with scroll_line = 48
    let pos50 = ed.active().rope.line_to_char(50);
    ed.active_mut().cursors = CursorSet::single(Cursor::point(pos50));
    ed.active_mut().scroll_line = 48;

    // `zz` centers line 50 in viewport of height 20 -> scroll_line = 40
    send_keys(&mut ed, &[key('z'), key('z')]).await;
    assert_eq!(ed.active().scroll_line, 40);

    // `zt` puts line 50 at top + scrolloff(2) -> scroll_line = 48
    send_keys(&mut ed, &[key('z'), key('t')]).await;
    assert_eq!(ed.active().scroll_line, 48);

    // `zb` puts line 50 at bottom - scrolloff(2) -> scroll_line = 50 + 3 - 20 = 33
    send_keys(&mut ed, &[key('z'), key('b')]).await;
    assert_eq!(ed.active().scroll_line, 33);

    // With center_on_half_page_scroll = false, half_page_down shifts scroll_line by +10
    ed.config.center_on_half_page_scroll = false;
    ed.active_mut().scroll_line = 45;
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Char('d'), KeyModifiers::ALT)],
    )
    .await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        60
    );
    assert_eq!(ed.active().scroll_line, 55); // shifted by +10, NOT centered to 50

    // With center_on_half_page_scroll = true, half_page_up centers cursor
    ed.config.center_on_half_page_scroll = true;
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Char('u'), KeyModifiers::ALT)],
    )
    .await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        50
    );
    assert_eq!(ed.active().scroll_line, 40); // centered to 50 - 10
}

#[tokio::test]
async fn e2e_insert_ctrl_w_deletes_word_backward() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("ctrl_w.txt");
    std::fs::write(&file, "hello world\n    foo bar\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // Move to line 1 ("    foo bar") and append at end
    send_keys(&mut ed, &[key('j'), key('A')]).await;
    assert_eq!(ed.mode, Mode::Insert);

    // First `<C-w>` deletes "bar"
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL)],
    )
    .await;
    assert_eq!(ed.active().text(), "hello world\n    foo \n");

    // Second `<C-w>` deletes "foo "
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL)],
    )
    .await;
    assert_eq!(ed.active().text(), "hello world\n    \n");

    // Third `<C-w>` deletes leading spaces without crossing the newline
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL)],
    )
    .await;
    assert_eq!(ed.active().text(), "hello world\n\n");

    // Fourth `<C-w>` at column 0 deletes only the preceding newline
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL)],
    )
    .await;
    assert_eq!(ed.active().text(), "hello world\n");

    // `<C-w>` also works inside the floating LSP rename buffer popup
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    ed.open_lsp_rename_popup("my_var".into());
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL)],
    )
    .await;
    assert_eq!(ed.active().text(), "");
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
}

#[tokio::test]
async fn e2e_gm_ignores_brackets_inside_strings_and_comments() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("sample.rs");
    let src = concat!(
        "fn demo() {\n",
        "    let a = \"}\";\n",
        "    let b = r#\"{\"#;\n",
        "    let c = '}';\n",
        "    // }\n",
        "    let s = \"inner (ok) }\";\n",
        "}\n",
    );
    std::fs::write(&file, src).unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    if let Some(home) = std::env::var_os("HOME") {
        let nvim_parsers = PathBuf::from(&home).join(".local/share/nvim/site/parser");
        if nvim_parsers.is_dir() {
            cfg.treesitter.parser_dirs.push(nvim_parsers);
        }
    }

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // Only run Tree-sitter assertions if the rust parser is installed in this environment.
    let active_id = ed.active_buffer;
    if !ed
        .syntax_states
        .get(&active_id)
        .is_some_and(|st| st.has_tree())
    {
        return;
    }

    // Move to `{` on line 0 (`fn demo() {`) and press `gm` -> must jump to `}` on line 6,
    // NOT `}` inside `"}"` on line 1.
    send_keys(&mut ed, &[key('f'), key('{'), key('g'), key('m')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (6, 0)
    );

    // From `}` on line 6, press `gm` -> must jump back to `{` on line 0,
    // NOT `{` inside `r#"{"#` on line 2.
    send_keys(&mut ed, &[key('g'), key('m')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (0, 10)
    );

    // Inside string `"inner (ok) }"` on line 5, `gm` on `(` jumps to `)` within the string.
    send_keys(
        &mut ed,
        &[
            key('5'),
            key('j'),
            key('0'),
            key('f'),
            key('('),
            key('g'),
            key('m'),
        ],
    )
    .await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (5, 22)
    );

    // Stray `}` inside the same string does NOT jump out to `{` on line 0.
    send_keys(&mut ed, &[key('f'), key('}'), key('g'), key('m')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (5, 24)
    );
}

#[tokio::test]
async fn gx_resolves_urls_markdown_links_files_and_directories() {
    let dir = tempfile::tempdir().unwrap();
    let subdir = dir.path().join("docs");
    std::fs::create_dir_all(&subdir).unwrap();
    let doc_file = subdir.join("guide.md");
    std::fs::write(&doc_file, "# Guide\n").unwrap();

    let note = dir.path().join("notes.md");
    let content = concat!(
        "Visit https://example.com/wiki/Rust_(lang). for info\n",
        "See [Neovim](https://neovim.io/doc/) here\n",
        "Check www.rust-lang.org,\n",
        "Open docs/guide.md or docs\n",
    );
    std::fs::write(&note, content).unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&note).await.unwrap();

    // 1. Plain URL with balanced parens and trailing period stripped
    let p1 = content.find("example.com").unwrap();
    ed.active_mut().cursors = CursorSet::single(Cursor::point(p1));
    assert_eq!(
        ed.resolve_gx_target(None).as_deref(),
        Some("https://example.com/wiki/Rust_(lang)")
    );

    // 2. Markdown link when cursor is on the label
    let p2 = content.find("Neovim").unwrap();
    ed.active_mut().cursors = CursorSet::single(Cursor::point(p2));
    assert_eq!(
        ed.resolve_gx_target(None).as_deref(),
        Some("https://neovim.io/doc/")
    );

    // 3. www.* link normalized to https://
    let p3 = content.find("rust-lang").unwrap();
    ed.active_mut().cursors = CursorSet::single(Cursor::point(p3));
    assert_eq!(
        ed.resolve_gx_target(None).as_deref(),
        Some("https://www.rust-lang.org")
    );

    // 4. Relative file path resolves to existing file
    let p4 = content.find("docs/guide.md").unwrap();
    ed.active_mut().cursors = CursorSet::single(Cursor::point(p4));
    assert_eq!(
        ed.resolve_gx_target(None).as_deref(),
        Some(doc_file.to_string_lossy().as_ref())
    );

    // 5. Relative directory path resolves to existing directory
    let p5 = content.rfind("docs").unwrap();
    ed.active_mut().cursors = CursorSet::single(Cursor::point(p5));
    assert_eq!(
        ed.resolve_gx_target(None).as_deref(),
        Some(subdir.to_string_lossy().as_ref())
    );

    // 6. OS opener command produces a valid program and includes the target
    let (prog, args) = os_open_command("https://example.com");
    assert!(!prog.is_empty());
    assert!(args.iter().any(|a| a == "https://example.com"));
}

#[tokio::test]
async fn folds_za_toggle_and_navigation_skip_hidden_lines() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fold.rs");
    let src = "fn one() {\n    let a = 1;\n    let b = 2;\n}\n\nfn two() {\n    let c = 3;\n}\n";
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

    // `za` on line 0 folds lines 0..=3
    send_keys(&mut ed, &[key('z'), key('a')]).await;
    assert_eq!(ed.active().folded_ranges, vec![(0, 3)]);

    // `j` from line 0 skips hidden lines 1..=3 and lands on line 4 (blank line)
    send_keys(&mut ed, &[key('j')]).await;
    let line_after_j = ed
        .active()
        .cursor_line_col(ed.active().cursors.primary().head)
        .0;
    assert_eq!(line_after_j, 4);

    // `k` from line 4 skips hidden lines 1..=3 and lands back on line 0
    send_keys(&mut ed, &[key('k')]).await;
    let line_after_k = ed
        .active()
        .cursor_line_col(ed.active().cursors.primary().head)
        .0;
    assert_eq!(line_after_k, 0);

    // `za` again opens the fold
    send_keys(&mut ed, &[key('z'), key('a')]).await;
    assert!(ed.active().folded_ranges.is_empty());

    // `zM` folds all top-level blocks, `zR` opens all
    send_keys(&mut ed, &[key('z'), key('M')]).await;
    assert_eq!(ed.active().folded_ranges, vec![(0, 3), (5, 7)]);
    send_keys(&mut ed, &[key('z'), key('R')]).await;
    assert!(ed.active().folded_ranges.is_empty());

    // Markdown heading folding
    let md_path = dir.path().join("doc.md");
    std::fs::write(
        &md_path,
        "# Section 1\nLine A\nLine B\n\n# Section 2\nLine C\n",
    )
    .unwrap();
    ed.open_path(&md_path).await.unwrap();
    send_keys(&mut ed, &[key('z'), key('a')]).await;
    assert_eq!(ed.active().folded_ranges, vec![(0, 2)]);
}

#[test]
fn popup_notifications_and_overlays_are_logged_with_verbosity_filtering() {
    let dir = tempfile::tempdir().unwrap();
    let log_file = dir.path().join("vee.log");
    let (sub, level_atomic) = vee_core::logging::FileLogSubscriber::new(
        log_file.clone(),
        vee_core::LogLevel::Warn,
        1024 * 1024,
    );

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    tracing::subscriber::with_default(sub, || {
        // At WARNING: info popups are suppressed, error/warn popups are logged.
        ed.upsert_notification(
            Some("info-key".into()),
            "InfoToast",
            "info toast message",
            NotificationLevel::Info,
            None,
        );
        ed.upsert_notification(
            Some("err-key".into()),
            "ErrToast",
            "fatal popup error",
            NotificationLevel::Error,
            None,
        );
        ed.set_confirm_overlay(
            "W12",
            vec!["file changed externally".into()],
            vee_core::LogLevel::Warn,
        );
        ed.set_popup_overlay("HelpPopup", vec!["info help line".into()]);

        // Raise to INFO and confirm info popups + cursor popups are captured too.
        level_atomic.store(
            vee_core::LogLevel::Info as u8,
            std::sync::atomic::Ordering::Relaxed,
        );
        tracing::callsite::rebuild_interest_cache();
        ed.open_cursor_popup(
            CursorPopupKind::LspHover,
            "Hover".into(),
            "fn demo() -> usize".into(),
            Vec::new(),
        );
        ed.set_popup_overlay("LSP Info", vec!["rust-analyzer: active".into()]);
    });

    let contents = std::fs::read_to_string(&log_file).unwrap();
    assert!(!contents.contains("info toast message"));
    assert!(!contents.contains("info help line"));
    assert!(contents.contains("[ERROR]"));
    assert!(contents.contains("fatal popup error"));
    assert!(contents.contains("[WARN]"));
    assert!(contents.contains("file changed externally"));
    assert!(contents.contains("fn demo() -> usize"));
    assert!(contents.contains("rust-analyzer: active"));
}

#[tokio::test]
async fn e2e_universal_count_motion_compound_window_jump_buffer_and_no_leak() {
    let dir = tempdir().unwrap();
    let f1 = dir.path().join("f1.txt");
    let f2 = dir.path().join("f2.txt");
    let f3 = dir.path().join("f3.txt");
    let f4 = dir.path().join("f4.txt");
    let body: String = (0..60).map(|i| format!("word_{i} alpha beta\n")).collect();
    std::fs::write(&f1, &body).unwrap();
    std::fs::write(&f2, "file two\n").unwrap();
    std::fs::write(&f3, "file three\n").unwrap();
    std::fs::write(&f4, "file four\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.zen.start_enabled = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&f1).await.unwrap();
    ed.last_viewport_height = 20;

    let ctrl = |c: char| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
    let alt = |c: char| KeyEvent::new(KeyCode::Char(c), KeyModifiers::ALT);
    let esc = || KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);

    // 1. Compound window resize motions: `3<C-w>+`, `<C-w>3-`, `2<C-w>2+`, `3<C-w>>`, `<C-w>2<`
    send_keys(&mut ed, &[ctrl('w'), key('s')]).await; // horizontal split (2 panes, 50/50)
    let rect = Rect::new(0, 0, 100, 40);
    let active_height = |ed: &Editor| -> u16 {
        let (rects, _) = ed.windows.layout(rect);
        rects
            .iter()
            .find(|&&(id, _)| id == ed.windows.active)
            .unwrap()
            .1
            .height
    };
    let h_base = active_height(&ed);
    send_keys(&mut ed, &[key('3'), ctrl('w'), key('+')]).await;
    let h_after_pre = active_height(&ed);
    assert!(
        h_after_pre >= h_base + 4,
        "3<C-w>+ must increase height by 3 steps (base={h_base}, after={h_after_pre})"
    );
    assert_eq!(ed.count, None);

    // Post-prefix count `<C-w>3-` restores height back to base
    send_keys(&mut ed, &[ctrl('w'), key('3'), key('-')]).await;
    let h_after_post = active_height(&ed);
    assert_eq!(
        h_after_post, h_base,
        "<C-w>3- must decrease height by 3 steps back to {h_base}"
    );
    assert_eq!(ed.count, None);
    assert_eq!(ed.pending_prefix_count, None);

    // Multiplicative `2<C-w>2+` (= 4 steps) increases height more than 3 steps
    send_keys(&mut ed, &[key('2'), ctrl('w'), key('2'), key('+')]).await;
    let h_after_mul = active_height(&ed);
    assert!(
        h_after_mul > h_after_pre,
        "2<C-w>2+ (4 steps) must grow taller than 3<C-w>+ (3={h_after_pre}, 4={h_after_mul})"
    );
    send_keys(&mut ed, &[ctrl('w'), key('o')]).await; // back to single window

    // Vertical split width resize: `3<C-w>>` and `<C-w>3<`
    send_keys(&mut ed, &[ctrl('w'), key('v')]).await;
    let active_width = |ed: &Editor| -> u16 {
        let (rects, _) = ed.windows.layout(rect);
        rects
            .iter()
            .find(|&&(id, _)| id == ed.windows.active)
            .unwrap()
            .1
            .width
    };
    let w_base = active_width(&ed);
    send_keys(&mut ed, &[key('3'), ctrl('w'), key('>')]).await;
    let w_grown = active_width(&ed);
    assert!(w_grown >= w_base + 10, "3<C-w>> must widen pane by 3 steps");
    send_keys(&mut ed, &[ctrl('w'), key('3'), key('<')]).await;
    assert_eq!(active_width(&ed), w_base);
    send_keys(&mut ed, &[ctrl('w'), key('o')]).await;

    // 2. Cross-buffer jump history (`3<A-o>` and `2<A-i>`)
    // Record 4 distinct line jumps in f1 via `10G`, `20G`, `30G`, `40G`
    send_keys(&mut ed, &[key('1'), key('0'), key('G')]).await;
    send_keys(&mut ed, &[key('2'), key('0'), key('G')]).await;
    send_keys(&mut ed, &[key('3'), key('0'), key('G')]).await;
    send_keys(&mut ed, &[key('4'), key('0'), key('G')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        39
    );
    // `3<A-o>` jumps back 3 jump entries (line 39 -> 29 -> 19 -> 9)
    send_keys(&mut ed, &[key('3'), alt('o')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        9,
        "3<A-o> must step back 3 entries in jumplist"
    );
    // `2<A-i>` jumps forward 2 entries (line 9 -> 19 -> 29)
    send_keys(&mut ed, &[key('2'), alt('i')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        29,
        "2<A-i> must step forward 2 entries in jumplist"
    );

    // 3. Buffer stack navigation (`3<C-o>` and `2<C-i>`)
    let b1 = ed.active_buffer;
    ed.open_path(&f2).await.unwrap();
    let _b2 = ed.active_buffer;
    ed.open_path(&f3).await.unwrap();
    let b3 = ed.active_buffer;
    ed.open_path(&f4).await.unwrap();
    let _b4 = ed.active_buffer;
    send_keys(&mut ed, &[key('3'), ctrl('o')]).await;
    assert_eq!(ed.active_buffer, b1, "3<C-o> must go back 3 buffers to f1");
    send_keys(&mut ed, &[key('2'), ctrl('i')]).await;
    assert_eq!(
        ed.active_buffer, b3,
        "2<C-i> must go forward 2 buffers to f3"
    );

    // 4. Undo/Redo with count (`3u`, `2<C-r>`), half-page scroll (`2<A-d>`), `$` with count (`3$`),
    //    diagnostics with count (`3]d`, `2[d`), word search (`3*`), register+count (`3"ap`), and
    //    no-leak invariants!
    send_keys(&mut ed, &[key('2'), ctrl('o')]).await; // back to f1
    assert_eq!(ed.active_buffer, b1);
    send_keys(&mut ed, &[key('g'), key('g')]).await;

    // `2<A-d>` scrolls 2 half-pages (20 lines)
    send_keys(&mut ed, &[key('2'), alt('d')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        20,
        "2<A-d> must scroll 2 half-pages down"
    );

    // `3$` moves to EOL 2 lines below (line 22)
    send_keys(&mut ed, &[key('3'), key('$')]).await;
    let (l, c) = ed
        .active()
        .cursor_line_col(ed.active().cursors.primary().head);
    assert_eq!(l, 22, "3$ must move 2 lines down to EOL");
    assert!(c > 10);

    // `3*` jumps 3 occurrences of `alpha` forward
    send_keys(&mut ed, &[key('g'), key('g'), key('0'), key('W')]).await; // land on `alpha` on line 0
    send_keys(&mut ed, &[key('3'), key('*')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        3,
        "3* must jump 3 occurrences forward"
    );

    // `3]d` / `2[d` jump across diagnostics
    for line in [5usize, 10, 15, 25] {
        ed.active_mut().diagnostics.push(vee_core::Diagnostic {
            line,
            col: 0,
            end_line: line,
            end_col: 4,
            severity: vee_core::DiagnosticSeverity::Error,
            message: format!("err {line}"),
            source: None,
            code: None,
        });
    }
    send_keys(&mut ed, &[key('g'), key('g')]).await;
    send_keys(&mut ed, &[key('3'), key(']'), key('d')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        15,
        "3]d must jump to the 3rd diagnostic"
    );
    send_keys(&mut ed, &[key('2'), key('['), key('d')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        5,
        "2[d must jump back 2 diagnostics"
    );

    // `3u` undoes 3 edits and `2<C-r>` redoes 2 edits
    send_keys(&mut ed, &[key('g'), key('g')]).await;
    let orig_line0 = ed.active().rope.line(0).to_string();
    send_keys(&mut ed, &[key('x')]).await;
    send_keys(&mut ed, &[key('x')]).await;
    send_keys(&mut ed, &[key('x')]).await;
    assert_eq!(ed.active().rope.line(0).to_string(), orig_line0[3..]);
    send_keys(&mut ed, &[key('3'), key('u')]).await;
    assert_eq!(
        ed.active().rope.line(0).to_string(),
        orig_line0,
        "3u must undo 3 edits"
    );
    send_keys(&mut ed, &[key('2'), ctrl('r')]).await;
    assert_eq!(
        ed.active().rope.line(0).to_string(),
        orig_line0[2..],
        "2<C-r> must redo 2 edits"
    );

    // `3"ap` preserves count across `Pending::Register`
    ed.registers
        .set_yank(Some('a'), vee_core::RegisterContent::charwise("Z"));
    send_keys(&mut ed, &[key('g'), key('g')]).await;
    let before_paste = ed.active().rope.line(0).to_string();
    send_keys(&mut ed, &[key('3'), key('"'), key('a'), key('p')]).await;
    assert!(
        ed.active().rope.line(0).to_string().contains("ZZZ"),
        "3\"ap must paste register 'a' 3 times (got {:?}, before={before_paste:?})",
        ed.active().rope.line(0).to_string()
    );

    // 5. No-leak invariants: `<Esc>`, `<C-w>3<Esc>`, `3f<Esc>`, and unbound key all clear count!
    send_keys(&mut ed, &[key('g'), key('g')]).await;
    send_keys(&mut ed, &[key('5'), esc(), key('j')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        1,
        "5<Esc> must clear count so subsequent j moves only 1 line"
    );
    send_keys(&mut ed, &[ctrl('w'), key('5'), esc(), key('j')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        2,
        "<C-w>5<Esc> must clear pending prefix count"
    );
    send_keys(&mut ed, &[key('5'), key('f'), esc(), key('j')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        3,
        "5f<Esc> must clear count"
    );
    send_keys(&mut ed, &[key('5'), key('Q'), key('j')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        4,
        "5 + unbound key must clear count"
    );
}

#[tokio::test]
async fn e2e_lualine_displays_pressed_count_indicator_live() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("count_ui.txt");
    std::fs::write(&file, "one two three four five six seven\nline 2\nline 3\n").unwrap();
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.hide_cmdline = true;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    let status_row = |ed: &mut Editor| -> String {
        let mut s = Surface::new(80, 8);
        ed.render(&mut s);
        let y = s.height - 1;
        (0..s.width)
            .map(|x| s.cell_at(x, y).map_or(' ', |c| c.ch))
            .collect()
    };

    // Initially no count badge
    assert!(!status_row(&mut ed).contains('×'));

    // Typing `1`, `2` displays `12×` in lualine
    send_keys(&mut ed, &[key('1'), key('2')]).await;
    assert!(
        status_row(&mut ed).contains(" 12× "),
        "expected ' 12× ' in lualine, got {:?}",
        status_row(&mut ed)
    );

    // Completing motion `j` clears indicator
    send_keys(&mut ed, &[key('j')]).await;
    assert!(!status_row(&mut ed).contains('×'));

    // Operator + post-count: `2d` shows `2×`, then `3` shows `6×`, then `w` clears it
    send_keys(&mut ed, &[key('g'), key('g'), key('2'), key('d')]).await;
    assert!(status_row(&mut ed).contains(" 2× "));
    send_keys(&mut ed, &[key('3')]).await;
    assert!(status_row(&mut ed).contains(" 6× "));
    send_keys(&mut ed, &[key('w')]).await;
    assert!(!status_row(&mut ed).contains('×'));

    // Mid-prefix `<C-w>5` displays `5×` and `<Esc>` clears it
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL),
            key('5'),
        ],
    )
    .await;
    assert!(status_row(&mut ed).contains(" 5× "));
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    assert!(!status_row(&mut ed).contains('×'));
}

#[tokio::test]
async fn e2e_giant_oneliner_virtual_wrap_navigation_and_windowed_highlighting() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("minified.json");
    let mut json = String::with_capacity(200_000);
    json.push('[');
    for i in 0..4_000 {
        if i > 0 {
            json.push(',');
        }
        json.push_str(&format!("{{\"id\":{i},\"name\":\"item_{i}\",\"ok\":true}}"));
    }
    json.push(']');
    std::fs::write(&file, &json).unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.zen.start_enabled = false;
    cfg.show_line_numbers = false;
    cfg.show_signcolumn = false;
    cfg.wrap = true;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    let mut surface = Surface::new(80, 22); // text_w = 80, text_h = 20
    let _ = ed.render(&mut surface);

    // Windowed byte range must cover only the visible ~20*80=1600 bytes + context pad, NOT the whole ~150KB file!
    let (sb, eb) =
        crate::editor::render::visible_viewport_byte_range(ed.active(), 0, 1, 80, 20, true);
    assert_eq!(sb, 0);
    assert!(
        eb < 4_096,
        "wrapped giant one-liner highlight window must stay small (got {sb}..{eb} out of {})",
        json.len()
    );

    // `100j` jumps 100 virtual wrapped rows (8,000 chars) in O(1) and shifts the highlight window
    send_keys(&mut ed, &[key('1'), key('0'), key('0'), key('j')]).await;
    assert_eq!(ed.active().cursors.primary().head, 8_000);
    let _ = ed.render(&mut surface);
    assert!(ed.active().scroll_sub_row > 50);

    let (sb2, eb2) =
        crate::editor::render::visible_viewport_byte_range(ed.active(), 0, 1, 80, 20, true);
    assert!(sb2 > 4_000);
    assert!(
        eb2 - sb2 < 4_096,
        "scrolled giant one-liner highlight window must stay bounded (got {} bytes)",
        eb2 - sb2
    );

    // `25k` moves back up 25 virtual rows (2,000 chars)
    send_keys(&mut ed, &[key('2'), key('5'), key('k')]).await;
    assert_eq!(ed.active().cursors.primary().head, 6_000);
}
