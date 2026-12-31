use super::*;

#[tokio::test]
async fn e2e_multicursor_neovim_keybindings_ga_restore_align_and_visual_insert() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("mc.txt");
    std::fs::write(&file, "a = 1\nbb = 2\nccc = 3\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // 1. Visual-line select all 3 lines (`V2j`) and press `ga` -> 3 cursors on lines 0, 1, 2
    send_keys(&mut ed, &[key('V'), key('j'), key('j'), key('g'), key('a')]).await;
    assert_eq!(ed.mode, Mode::Normal);
    assert_eq!(ed.active().cursors.len(), 3);

    // 2. Insert `let ` simultaneously at all 3 cursors
    send_keys(
        &mut ed,
        &[
            key('i'),
            key('l'),
            key('e'),
            key('t'),
            key(' '),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), "let a = 1\nlet bb = 2\nlet ccc = 3\n");

    // 3. `<Esc>` clears cursors; `gV` restores all 3 cursors!
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    assert_eq!(ed.active().cursors.len(), 1);
    send_keys(&mut ed, &[key('g'), key('V')]).await;
    assert_eq!(ed.active().cursors.len(), 3);

    // 4. Move all 3 cursors onto `=` (`f=`) and align with `<leader>a`
    send_keys(&mut ed, &[key('f'), key('='), key(' '), key('a')]).await;
    assert_eq!(
        ed.active().text(),
        "let a   = 1\nlet bb  = 2\nlet ccc = 3\n"
    );
}

#[tokio::test]
async fn e2e_quit_blocks_when_active_or_hidden_buffer_is_modified() {
    let dir = tempfile::tempdir().unwrap();
    let file_a = dir.path().join("a.txt");
    let file_b = dir.path().join("b.txt");
    std::fs::write(&file_a, "alpha\n").unwrap();
    std::fs::write(&file_b, "beta\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    let id_a = ed.open_path(&file_a).await.unwrap();
    send_keys(&mut ed, &[key('A'), key('!'), KeyEvent::from(KeyCode::Esc)]).await;
    assert!(ed.buffers[&id_a].dirty);

    // `:q` on dirty active buffer is blocked with E37
    ed.execute_ex_command("q").await;
    assert!(!ed.should_quit);
    assert!(ed.status_message.contains("E37"));

    // Switch to clean buffer B: `:q`, `:wq`, `:q!`, and `:qa` must all refuse to quit
    // because hidden buffer A has unsaved changes, and jump back to A with E162.
    let id_b = ed.open_path(&file_b).await.unwrap();
    assert!(!ed.buffers[&id_b].dirty);

    ed.execute_ex_command("q").await;
    assert!(!ed.should_quit);
    assert_eq!(ed.active_buffer, id_a);
    assert!(ed.status_message.contains("E162"));

    ed.switch_buffer(id_b);
    ed.execute_ex_command("wq").await;
    assert!(!ed.should_quit);
    assert_eq!(ed.active_buffer, id_a);
    assert!(ed.status_message.contains("E162"));

    ed.switch_buffer(id_b);
    ed.execute_ex_command("q!").await;
    assert!(!ed.should_quit);
    assert_eq!(ed.active_buffer, id_a);
    assert!(ed.status_message.contains("E162"));

    ed.switch_buffer(id_b);
    ed.execute_ex_command("qa").await;
    assert!(!ed.should_quit);
    assert_eq!(ed.active_buffer, id_a);

    // `:q!` when only the active buffer is dirty quits immediately
    ed.execute_ex_command("q!").await;
    assert!(ed.should_quit);

    // Saving buffer A allows `:q` from buffer B to quit cleanly
    ed.should_quit = false;
    ed.execute_ex_command("w").await;
    assert!(!ed.buffers[&id_a].dirty);
    ed.switch_buffer(id_b);
    ed.execute_ex_command("q").await;
    assert!(ed.should_quit);
}

#[tokio::test]
async fn e2e_wrapped_line_hjkl_navigates_visual_lines() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("wrap_nav.txt");
    // 30-char line 0 + short line 1
    std::fs::write(&file, "0123456789abcdefghijABCDEFGHIJ\nnext\n").unwrap();

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();
    ed.config.wrap = true;
    ed.config.show_line_numbers = false;
    ed.config.show_signcolumn = true; // gutter_w = 2

    // Render into a 12-col surface -> text_w = 10
    let mut surface = Surface::new(12, 8);
    let _ = ed.render(&mut surface);
    assert_eq!(ed.last_viewport_text_width, 10);

    // Move right 2 cols ('2', col 2 on row 0)
    send_keys(&mut ed, &[key('l'), key('l')]).await;
    assert_eq!(ed.active().cursors.primary().head, 2);

    // `j` moves to next wrapped row of the SAME logical line (col 12 = 'c'), NOT line 1!
    send_keys(&mut ed, &[key('j')]).await;
    assert_eq!(ed.active().cursors.primary().head, 12);

    // `j` again moves to third wrapped row (col 22 = 'C')
    send_keys(&mut ed, &[key('j')]).await;
    assert_eq!(ed.active().cursors.primary().head, 22);

    // `j` again moves to logical line 1 ("next"), col 2 ('x')
    send_keys(&mut ed, &[key('j')]).await;
    let (line, col) = ed
        .active()
        .cursor_line_col(ed.active().cursors.primary().head);
    assert_eq!((line, col), (1, 2));

    // `k` moves back to the last wrapped row of line 0 (col 22 = 'C')
    send_keys(&mut ed, &[key('k')]).await;
    assert_eq!(ed.active().cursors.primary().head, 22);

    // `k` again moves to col 12 ('c')
    send_keys(&mut ed, &[key('k')]).await;
    assert_eq!(ed.active().cursors.primary().head, 12);
}

#[tokio::test]
async fn e2e_incremental_search_highlights_and_jumps_as_you_type() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("incsearch.txt");
    std::fs::write(&file, "alpha beta\ngamma needle delta\nneedle again\n").unwrap();

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();
    assert_eq!(ed.active().cursors.primary().head, 0);

    // Type `/nee` without pressing Enter -> live matches populated and cursor previews first match!
    send_keys(&mut ed, &[key('/'), key('n'), key('e'), key('e')]).await;
    assert_eq!(ed.incsearch_matches.len(), 2);
    let first_needle = "alpha beta\ngamma ".len();
    assert_eq!(ed.active().cursors.primary().head, first_needle);

    // Press Esc -> restores cursor back to 0 and clears live matches
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    assert_eq!(ed.active().cursors.primary().head, 0);
    assert!(ed.incsearch_matches.is_empty());

    // Type `/needle<Enter>` -> confirms jump to first match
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
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.active().cursors.primary().head, first_needle);
    assert!(ed.incsearch_matches.is_empty());
}

#[tokio::test]
async fn e2e_case_insensitive_smartcase_and_regex_search() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("search_regex.txt");
    std::fs::write(&file, "Alpha 10\nbeta 20\nALPHA 30\nalpha_beta 40\n").unwrap();

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();
    assert!(ed.config.ignorecase);
    assert!(ed.config.smartcase);

    // Lowercase `/alpha` matches all 3 case-insensitively during incsearch
    send_keys(
        &mut ed,
        &[key('/'), key('a'), key('l'), key('p'), key('h'), key('a')],
    )
    .await;
    assert_eq!(ed.incsearch_matches.len(), 3);
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;

    // Uppercase `/ALPHA` triggers smartcase -> matches only `ALPHA 30`
    send_keys(
        &mut ed,
        &[key('/'), key('A'), key('L'), key('P'), key('H'), key('A')],
    )
    .await;
    assert_eq!(ed.incsearch_matches.len(), 1);
    let alpha_upper = "Alpha 10\nbeta 20\n".len();
    assert_eq!(ed.active().cursors.primary().head, alpha_upper);
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;

    // Regex search `/\d+` matches all 4 numbers, `<CR>` jumps to `10`, `n` jumps to `20`
    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    send_keys(&mut ed, &[key('/'), key('\\'), key('d'), key('+')]).await;
    assert_eq!(ed.incsearch_matches.len(), 4);
    send_keys(&mut ed, &[enter]).await;
    assert_eq!(ed.active().cursors.primary().head, "Alpha ".len());
    send_keys(&mut ed, &[key('n')]).await;
    assert_eq!(ed.active().cursors.primary().head, "Alpha 10\nbeta ".len());

    // Incomplete/invalid regex `/[` does not panic during incsearch and reports error on Enter
    send_keys(&mut ed, &[key('/'), key('[')]).await;
    assert!(ed.incsearch_matches.is_empty());
    send_keys(&mut ed, &[enter]).await;
    assert!(ed.status_message.starts_with("Invalid regex:"));

    // `:set noic` disables case-insensitive search
    ed.execute_ex_command("set noic").await;
    assert!(!ed.config.ignorecase);
    send_keys(
        &mut ed,
        &[key('/'), key('a'), key('l'), key('p'), key('h'), key('a')],
    )
    .await;
    assert_eq!(ed.incsearch_matches.len(), 1);
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;

    // Inline `\c` overrides `:set noic`
    send_keys(
        &mut ed,
        &[
            key('/'),
            key('a'),
            key('l'),
            key('p'),
            key('h'),
            key('a'),
            key('\\'),
            key('c'),
        ],
    )
    .await;
    assert_eq!(ed.incsearch_matches.len(), 3);
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
}

#[tokio::test]
async fn e2e_vim_join_lines_normal_visual_and_gj() {
    let dir = tempdir().unwrap();
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );

    let shift_j = KeyEvent::new(KeyCode::Char('J'), KeyModifiers::SHIFT);

    // 1. Normal `J`: strips leading whitespace on joined line, places cursor on space
    let f1 = dir.path().join("j1.txt");
    std::fs::write(&f1, "hello\n    world\n").unwrap();
    ed.open_path(&f1).await.unwrap();
    send_keys(&mut ed, &[shift_j]).await;
    assert_eq!(ed.active().text(), "hello world\n");
    assert_eq!(ed.active().cursors.primary().head, 5); // on the inserted space

    // 2. `J` on last real line is a no-op (never eats trailing newline!)
    send_keys(&mut ed, &[shift_j]).await;
    assert_eq!(ed.active().text(), "hello world\n");

    // 3. Edge cases: empty line, trailing whitespace, empty next line, `)` rule
    let f2 = dir.path().join("j2.txt");
    std::fs::write(&f2, "\nfoo\nbar \n  baz\nfn(\n  )\nqux\n\n").unwrap();
    ed.open_path(&f2).await.unwrap();
    // "" + "foo" -> "foo" (no leading space)
    send_keys(&mut ed, &[shift_j]).await;
    assert!(ed.active().text().starts_with("foo\n"));
    // "bar " + "  baz" -> "bar baz" (no double space)
    send_keys(&mut ed, &[key('j'), shift_j]).await;
    assert!(ed.active().text().contains("bar baz\n"));
    // "fn(" + "  )" -> "fn()" (no space before ')')
    send_keys(&mut ed, &[key('j'), shift_j]).await;
    assert!(ed.active().text().contains("fn()\n"));
    // "qux" + "" -> "qux" (no trailing space)
    send_keys(&mut ed, &[key('j'), shift_j]).await;
    assert!(ed.active().text().ends_with("qux\n"));

    // 4. `3J` is ONE atomic undo step and `.` repeats it
    let f3 = dir.path().join("j3.txt");
    std::fs::write(&f3, "a\nb\nc\nd\ne\nf\n").unwrap();
    ed.open_path(&f3).await.unwrap();
    send_keys(&mut ed, &[key('3'), shift_j]).await;
    assert_eq!(ed.active().text(), "a b c\nd\ne\nf\n");
    // Single `u` restores all 3 lines atomically
    send_keys(&mut ed, &[key('u')]).await;
    assert_eq!(ed.active().text(), "a\nb\nc\nd\ne\nf\n");
    // Dot-repeat `.` re-runs `3J`
    send_keys(&mut ed, &[key('.')]).await;
    assert_eq!(ed.active().text(), "a b c\nd\ne\nf\n");

    // 5. `gJ` joins without modifying whitespace or inserting spaces
    let f4 = dir.path().join("j4.txt");
    std::fs::write(&f4, "foo\n  bar\n").unwrap();
    ed.open_path(&f4).await.unwrap();
    send_keys(&mut ed, &[key('g'), shift_j]).await;
    assert_eq!(ed.active().text(), "foo  bar\n");

    // 6. Visual `J` joins all selected lines and returns to Normal mode
    let f5 = dir.path().join("j5.txt");
    std::fs::write(&f5, "one\n  two\n  three\nfour\n").unwrap();
    ed.open_path(&f5).await.unwrap();
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('V'), KeyModifiers::SHIFT),
            key('j'),
            key('j'),
            shift_j,
        ],
    )
    .await;
    assert_eq!(ed.mode, Mode::Normal);
    assert_eq!(ed.active().text(), "one two three\nfour\n");

    // 7. Visual `gJ` joins selected lines without adding/stripping spaces
    let f6 = dir.path().join("j6.txt");
    std::fs::write(&f6, "x\n  y\nz\n").unwrap();
    ed.open_path(&f6).await.unwrap();
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('V'), KeyModifiers::SHIFT),
            key('j'),
            key('g'),
            shift_j,
        ],
    )
    .await;
    assert_eq!(ed.mode, Mode::Normal);
    assert_eq!(ed.active().text(), "x  y\nz\n");
}

#[tokio::test]
async fn e2e_multicursor_and_visual_g_ctrl_a_sequence_increment() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("nums.txt");
    std::fs::write(&file, "item 1\nno number\nitem 01\nitem 1\n").unwrap();

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // Place 4 cursors at start of each line
    let c0 = ed.active().rope.line_to_char(0);
    let c1 = ed.active().rope.line_to_char(1);
    let c2 = ed.active().rope.line_to_char(2);
    let c3 = ed.active().rope.line_to_char(3);
    ed.active_mut().cursors = CursorSet::from_cursors(
        vec![
            Cursor::point(c0),
            Cursor::point(c1),
            Cursor::point(c2),
            Cursor::point(c3),
        ],
        0,
    );

    // 1. Multicursor `g<C-a>`: line 0 (+1 -> 2), line 1 (skipped), line 2 (+2 -> 03), line 3 (+3 -> 4)
    send_keys(
        &mut ed,
        &[
            key('g'),
            KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), "item 2\nno number\nitem 03\nitem 4\n");

    // 2. Single undo reverts the entire sequence increment atomically
    send_keys(&mut ed, &[key('u')]).await;
    assert_eq!(ed.active().text(), "item 1\nno number\nitem 01\nitem 1\n");

    // 3. Counted `2g<C-a>`: +2, (skip), +4, +6
    ed.active_mut().cursors = CursorSet::from_cursors(
        vec![
            Cursor::point(c0),
            Cursor::point(c1),
            Cursor::point(c2),
            Cursor::point(c3),
        ],
        0,
    );
    send_keys(
        &mut ed,
        &[
            key('2'),
            key('g'),
            KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), "item 3\nno number\nitem 05\nitem 7\n");

    // 4. Multicursor `g<C-x>`: -1, (skip), -2, -3
    send_keys(
        &mut ed,
        &[
            key('g'),
            KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), "item 2\nno number\nitem 03\nitem 4\n");

    // 5. Visual-line `Vg<C-a>` across all lines
    ed.active_mut().cursors = CursorSet::single(Cursor::point(0));
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('V'), KeyModifiers::SHIFT),
            KeyEvent::new(KeyCode::Char('G'), KeyModifiers::SHIFT),
            key('g'),
            KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL),
        ],
    )
    .await;
    assert_eq!(ed.mode, Mode::Normal);
    assert_eq!(ed.active().text(), "item 3\nno number\nitem 05\nitem 7\n");

    // 6. Plain `<C-a>` on line 0 increments uniformly by 1
    ed.active_mut().cursors = CursorSet::single(Cursor::point(0));
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL)],
    )
    .await;
    assert_eq!(ed.active().text(), "item 4\nno number\nitem 05\nitem 7\n");
}

#[tokio::test]
async fn e2e_indent_and_outdent_operators_normal_and_visual() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("indent.rs");
    std::fs::write(&file, "alpha\n\nbeta\ngamma\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.tab_size = 4;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    let shift_gt = KeyEvent::new(KeyCode::Char('>'), KeyModifiers::SHIFT);
    let shift_lt = KeyEvent::new(KeyCode::Char('<'), KeyModifiers::SHIFT);

    // 1. `>>` indents current line by 4 spaces and places cursor on first non-blank
    send_keys(&mut ed, &[shift_gt, shift_gt]).await;
    assert_eq!(ed.active().rope.to_string(), "    alpha\n\nbeta\ngamma\n");
    assert_eq!(ed.active().cursors.primary().head, 4);

    // 2. `<<` outdents current line back to col 0
    send_keys(&mut ed, &[shift_lt, shift_lt]).await;
    assert_eq!(ed.active().rope.to_string(), "alpha\n\nbeta\ngamma\n");
    assert_eq!(ed.active().cursors.primary().head, 0);

    // 3. `>G` indents all non-empty lines to EOF, leaving empty line untouched
    send_keys(
        &mut ed,
        &[
            shift_gt,
            KeyEvent::new(KeyCode::Char('G'), KeyModifiers::SHIFT),
        ],
    )
    .await;
    assert_eq!(
        ed.active().rope.to_string(),
        "    alpha\n\n    beta\n    gamma\n"
    );
    assert_eq!(ed.active().cursors.primary().head, 4);

    // 4. `2<<` outdents lines 0 and 1 (line 1 is empty, no-op)
    send_keys(&mut ed, &[key('2'), shift_lt, shift_lt]).await;
    assert_eq!(
        ed.active().rope.to_string(),
        "alpha\n\n    beta\n    gamma\n"
    );

    // 5. Visual-line `V j >` indents selected lines and returns to Normal mode;
    //    then `V j 2<` outdents twice (removing up to 8 spaces)
    send_keys(&mut ed, &[key('j'), key('j')]).await; // now on `    beta`
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('V'), KeyModifiers::SHIFT),
            key('j'),
            shift_gt,
        ],
    )
    .await;
    assert_eq!(ed.mode, Mode::Normal);
    assert_eq!(
        ed.active().rope.to_string(),
        "alpha\n\n        beta\n        gamma\n"
    );

    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('V'), KeyModifiers::SHIFT),
            key('j'),
            key('2'),
            shift_lt,
        ],
    )
    .await;
    assert_eq!(ed.mode, Mode::Normal);
    assert_eq!(ed.active().rope.to_string(), "alpha\n\nbeta\ngamma\n");

    // 6. Operator + text object `>ip` indents paragraph (`beta` + `gamma`)
    send_keys(&mut ed, &[shift_gt, key('i'), key('p')]).await;
    assert_eq!(
        ed.active().rope.to_string(),
        "alpha\n\n    beta\n    gamma\n"
    );
}

#[tokio::test]
async fn e2e_unfocused_window_clears_block_fill_for_empty_square_cursor() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("focus.rs");
    std::fs::write(&file, "hello world\n").unwrap();

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // Focused in Normal mode: relies on hardware Block cursor without painting solid
    // `theme.cursor_primary` over the cell (preventing double-inversion in terminals like foot).
    let mut surf = vee_ui::Surface::new(40, 10);
    let pos = ed.render(&mut surf).expect("cursor must be visible");
    assert_eq!(ed.desired_cursor_shape(), CursorShape::Block);
    assert_ne!(
        surf.cell_at(pos.0, pos.1).unwrap().style.bg,
        ed.theme.cursor_primary.bg,
        "normal mode must not double-invert primary cursor cell over hardware block cursor"
    );

    // Focused in Visual mode: cell keeps selection bg, not cursor_primary fill
    send_keys(&mut ed, &[key('v')]).await;
    let pos_vis = ed.render(&mut surf).expect("visual cursor must be visible");
    assert_eq!(ed.desired_cursor_shape(), CursorShape::Block);
    assert_eq!(
        surf.cell_at(pos_vis.0, pos_vis.1).unwrap().style.bg,
        ed.theme.selection.bg
    );
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;

    // Unfocused in Normal mode: no solid block fill (so terminal draws native empty square),
    // hardware cursor still positioned & Block shape
    ed.set_terminal_focused(false);
    let pos_unfocused = ed.render(&mut surf).expect("cursor must remain visible");
    assert_eq!(pos_unfocused, pos);
    assert_eq!(ed.desired_cursor_shape(), CursorShape::Block);
    assert_ne!(
        surf.cell_at(pos.0, pos.1).unwrap().style.bg,
        ed.theme.cursor_primary.bg,
        "unfocused window must not paint solid cursor_primary bg over terminal empty square"
    );

    // Unfocused in Insert mode: still requests Block hardware cursor for empty square
    send_keys(&mut ed, &[key('i')]).await;
    assert_eq!(ed.mode, Mode::Insert);
    assert_eq!(ed.desired_cursor_shape(), CursorShape::Block);

    // Regaining focus restores Insert bar cursor and Normal Block hardware cursor
    ed.set_terminal_focused(true);
    assert_eq!(ed.desired_cursor_shape(), CursorShape::Bar);
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    assert_eq!(ed.desired_cursor_shape(), CursorShape::Block);
    let pos_refocused = ed.render(&mut surf).expect("cursor must be visible");
    assert_eq!(pos_refocused, pos);
    assert_ne!(
        surf.cell_at(pos_refocused.0, pos_refocused.1)
            .unwrap()
            .style
            .bg,
        ed.theme.cursor_primary.bg
    );
}

#[tokio::test]
async fn e2e_insert_backspace_deletes_soft_tab_blocks() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("indent.rs");
    std::fs::write(&file, "").unwrap();
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.tab_size = 4;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // <Tab> inserts 4 spaces; single <BS> removes all 4
    send_keys(
        &mut ed,
        &[
            key('i'),
            KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), "        ");

    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE)],
    )
    .await;
    assert_eq!(ed.active().text(), "    ");

    // Add 2 spaces (col 6): <BS> snaps back to col 4, next <BS> removes remaining 4
    send_keys(&mut ed, &[key(' '), key(' ')]).await;
    assert_eq!(ed.active().text(), "      ");
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE)],
    )
    .await;
    assert_eq!(ed.active().text(), "    ");
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE)],
    )
    .await;
    assert_eq!(ed.active().text(), "");

    // Regular characters and single space after text delete 1 char at a time
    send_keys(&mut ed, &[key('a'), key('b'), key(' ')]).await;
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE)],
    )
    .await;
    assert_eq!(ed.active().text(), "ab");
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE)],
    )
    .await;
    assert_eq!(ed.active().text(), "a");

    // 2-space indented buffer detects width 2 and deletes 2 spaces at a time
    let file2 = dir.path().join("two.lua");
    std::fs::write(&file2, "if true then\n  x = 1\n    \nend\n").unwrap();
    ed.open_path(&file2).await.unwrap();
    let line2_end = ed.active().rope.line_to_char(2) + 4;
    ed.active_mut().cursors = CursorSet::single(Cursor::point(line2_end));
    ed.mode = Mode::Insert;
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE)],
    )
    .await;
    assert_eq!(ed.active().rope.line(2).to_string(), "  \n");
}

#[tokio::test]
async fn e2e_gcc_and_visual_gc_toggle_comments_across_languages() {
    let dir = tempdir().unwrap();
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );

    // 1. Rust: gcc comments and uncomments, 2gcc comments 2 lines at min indent, undo in 1 step
    let rs = dir.path().join("main.rs");
    std::fs::write(&rs, "fn main() {\n    let x = 1;\n        let y = 2;\n}\n").unwrap();
    ed.open_path(&rs).await.unwrap();

    send_keys(&mut ed, &[key('g'), key('c'), key('c')]).await;
    assert_eq!(ed.active().rope.line(0).to_string(), "// fn main() {\n");
    send_keys(&mut ed, &[key('g'), key('c'), key('c')]).await;
    assert_eq!(ed.active().rope.line(0).to_string(), "fn main() {\n");

    // Move to line 1 and run `2gcc`
    send_keys(&mut ed, &[key('j'), key('2'), key('g'), key('c'), key('c')]).await;
    assert_eq!(ed.active().rope.line(1).to_string(), "    // let x = 1;\n");
    assert_eq!(
        ed.active().rope.line(2).to_string(),
        "    //     let y = 2;\n"
    );
    send_keys(&mut ed, &[key('u')]).await;
    assert_eq!(ed.active().rope.line(1).to_string(), "    let x = 1;\n");
    assert_eq!(ed.active().rope.line(2).to_string(), "        let y = 2;\n");

    // Visual-line `Vjgc` comments and `Vjgc` uncomments
    send_keys(&mut ed, &[key('V'), key('j'), key('g'), key('c')]).await;
    assert_eq!(ed.active().rope.line(1).to_string(), "    // let x = 1;\n");
    assert_eq!(
        ed.active().rope.line(2).to_string(),
        "    //     let y = 2;\n"
    );
    send_keys(&mut ed, &[key('V'), key('j'), key('g'), key('c')]).await;
    assert_eq!(ed.active().rope.line(1).to_string(), "    let x = 1;\n");
    assert_eq!(ed.active().rope.line(2).to_string(), "        let y = 2;\n");

    // 2. Python (`#`)
    let py = dir.path().join("app.py");
    std::fs::write(&py, "x = 1\n").unwrap();
    ed.open_path(&py).await.unwrap();
    send_keys(&mut ed, &[key('g'), key('c'), key('c')]).await;
    assert_eq!(ed.active().text(), "# x = 1\n");
    send_keys(&mut ed, &[key('g'), key('c'), key('c')]).await;
    assert_eq!(ed.active().text(), "x = 1\n");

    // 3. HTML (`<!-- ... -->`)
    let html = dir.path().join("index.html");
    std::fs::write(&html, "  <div>hi</div>\n").unwrap();
    ed.open_path(&html).await.unwrap();
    send_keys(&mut ed, &[key('g'), key('c'), key('c')]).await;
    assert_eq!(ed.active().text(), "  <!-- <div>hi</div> -->\n");
    send_keys(&mut ed, &[key('g'), key('c'), key('c')]).await;
    assert_eq!(ed.active().text(), "  <div>hi</div>\n");
}

#[tokio::test]
async fn e2e_subword_visual_motions_vis_and_vas() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("subword.rs");
    std::fs::write(&file, "let camelCaseName = snake_case_end;\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // Move onto `Case` in `camelCaseName` (col 9) and run `visd` -> deletes only `Case`
    ed.active_mut().cursors = CursorSet::single(Cursor::point(9));
    send_keys(&mut ed, &[key('v'), key('i'), key('s')]).await;
    assert_eq!(ed.mode, Mode::Visual);
    let c = ed.active().cursors.primary();
    assert_eq!((c.anchor, c.head), (9, 12)); // "Case" inclusive
    send_keys(&mut ed, &[key('d')]).await;
    assert_eq!(ed.mode, Mode::Normal);
    assert_eq!(ed.active().text(), "let camelName = snake_case_end;\n");

    // Move onto `snake` and run `vasd` -> deletes `snake_`
    let snake_col = ed.active().text().find("snake").unwrap();
    ed.active_mut().cursors = CursorSet::single(Cursor::point(snake_col + 2));
    send_keys(&mut ed, &[key('v'), key('a'), key('s'), key('d')]).await;
    assert_eq!(ed.active().text(), "let camelName = case_end;\n");

    // Move onto `end` (last segment) and run `vasd` -> deletes `_end`
    let end_col = ed.active().text().find("end").unwrap();
    ed.active_mut().cursors = CursorSet::single(Cursor::point(end_col + 1));
    send_keys(&mut ed, &[key('v'), key('a'), key('s'), key('d')]).await;
    assert_eq!(ed.active().text(), "let camelName = case;\n");
}

#[tokio::test]
async fn e2e_visual_m_multicursor_regex_match() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("mc_match.txt");
    std::fs::write(&file, "foo1 bar2\nbaz3 foo4\nfoo5 keep6\n").unwrap();
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg.clone(),
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // 1. Visual-Line select lines 0..=1, press `M`, type `\d+`
    send_keys(&mut ed, &[key('V'), key('j'), key('M')]).await;
    assert_eq!(
        ed.mode,
        Mode::Command(CmdKind::MulticursorMatch {
            visual_kind: VisualKind::Line
        })
    );
    send_keys(&mut ed, &[key('\\'), key('d'), key('+')]).await;
    // Live preview highlights all 4 digits in lines 0..=1, NOT line 2
    assert_eq!(ed.incsearch_matches.len(), 4);

    // Confirm with <Enter> -> 4 visual cursors on 1, 2, 3, 4
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)],
    )
    .await;
    assert_eq!(ed.mode, Mode::Visual);
    assert_eq!(ed.active().cursors.len(), 4);
    assert!(ed.incsearch_matches.is_empty());

    // Simultaneously replace all 4 matches with `X`
    send_keys(
        &mut ed,
        &[
            key('c'),
            key('X'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), "fooX barX\nbazX fooX\nfoo5 keep6\n");

    // Collapse multicursors
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    assert_eq!(ed.active().cursors.len(), 1);

    // 2. Visual char + `M` + `<Esc>` cancels cleanly and preserves Visual mode
    send_keys(
        &mut ed,
        &[
            key('g'),
            key('g'),
            key('v'),
            key('$'),
            key('M'),
            key('f'),
            key('o'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.mode, Mode::Visual);
    assert!(ed.incsearch_matches.is_empty());

    // 3. Invalid regex reports error and restores Visual mode
    send_keys(
        &mut ed,
        &[
            key('M'),
            key('['),
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.mode, Mode::Visual);
    assert!(ed.status_message.starts_with("Invalid regex:"));

    // 4. Zero matches reports message and restores Visual mode
    send_keys(
        &mut ed,
        &[
            key('M'),
            key('z'),
            key('z'),
            key('z'),
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.mode, Mode::Visual);
    assert!(ed.status_message.starts_with("No matches for:"));

    // 5. Visual-Block `<C-v>` only matches within block columns
    let file2 = dir.path().join("mc_block.txt");
    std::fs::write(&file2, "a_a a\na_a a\na_a a\n").unwrap();
    let mut ed2 = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed2.open_path(&file2).await.unwrap();
    send_keys(
        &mut ed2,
        &[
            KeyEvent::new(KeyCode::Char('v'), KeyModifiers::CONTROL),
            key('j'),
            key('j'),
            key('2'),
            key('l'),
            key('M'),
            key('a'),
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed2.mode, Mode::Visual);
    assert_eq!(ed2.active().cursors.len(), 6);
    send_keys(
        &mut ed2,
        &[
            key('c'),
            key('Z'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed2.active().text(), "Z_Z a\nZ_Z a\nZ_Z a\n");
}

#[tokio::test]
async fn e2e_case_manipulation_visual_and_normal_operators() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("case_ops.txt");
    std::fs::write(&file, "Hello World\nfoo BAR baz\nMiXeD 123\n").unwrap();
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // 1. Visual char `U` (uppercase), `u` (lowercase), `~` (switch case)
    send_keys(&mut ed, &[key('v'), key('e'), key('U')]).await;
    assert_eq!(ed.mode, Mode::Normal);
    assert_eq!(ed.active().text(), "HELLO World\nfoo BAR baz\nMiXeD 123\n");

    send_keys(&mut ed, &[key('v'), key('e'), key('u')]).await;
    assert_eq!(ed.mode, Mode::Normal);
    assert_eq!(ed.active().text(), "hello World\nfoo BAR baz\nMiXeD 123\n");

    send_keys(&mut ed, &[key('w'), key('v'), key('e'), key('~')]).await;
    assert_eq!(ed.mode, Mode::Normal);
    assert_eq!(ed.active().text(), "hello wORLD\nfoo BAR baz\nMiXeD 123\n");

    // 2. VisualLine `U` and `u`
    send_keys(&mut ed, &[key('j'), key('V'), key('U')]).await;
    assert_eq!(ed.mode, Mode::Normal);
    assert_eq!(ed.active().text(), "hello wORLD\nFOO BAR BAZ\nMiXeD 123\n");

    send_keys(&mut ed, &[key('V'), key('u')]).await;
    assert_eq!(ed.active().text(), "hello wORLD\nfoo bar baz\nMiXeD 123\n");

    // 3. Normal `gUw`, `guw`, `g~iw`, `gUU`, `guu`, `g~~`
    send_keys(&mut ed, &[key('0'), key('g'), key('U'), key('w')]).await;
    assert_eq!(ed.active().text(), "hello wORLD\nFOO bar baz\nMiXeD 123\n");

    send_keys(&mut ed, &[key('g'), key('u'), key('w')]).await;
    assert_eq!(ed.active().text(), "hello wORLD\nfoo bar baz\nMiXeD 123\n");

    send_keys(&mut ed, &[key('j'), key('g'), key('~'), key('i'), key('w')]).await;
    assert_eq!(ed.active().text(), "hello wORLD\nfoo bar baz\nmIxEd 123\n");

    send_keys(&mut ed, &[key('g'), key('U'), key('U')]).await;
    assert_eq!(ed.active().text(), "hello wORLD\nfoo bar baz\nMIXED 123\n");

    send_keys(&mut ed, &[key('g'), key('u'), key('u')]).await;
    assert_eq!(ed.active().text(), "hello wORLD\nfoo bar baz\nmixed 123\n");

    send_keys(&mut ed, &[key('g'), key('~'), key('~')]).await;
    assert_eq!(ed.active().text(), "hello wORLD\nfoo bar baz\nMIXED 123\n");

    // Undo reverses last case transform cleanly
    send_keys(&mut ed, &[key('u')]).await;
    assert_eq!(ed.active().text(), "hello wORLD\nfoo bar baz\nmixed 123\n");

    // 4. Visual-Block `<C-v>` + `U` transforms only block columns and exits with 1 cursor
    send_keys(
        &mut ed,
        &[
            key('g'),
            key('g'),
            key('0'),
            KeyEvent::new(KeyCode::Char('v'), KeyModifiers::CONTROL),
            key('j'),
            key('j'),
            key('l'),
            key('U'),
        ],
    )
    .await;
    assert_eq!(ed.mode, Mode::Normal);
    assert_eq!(ed.active().cursors.len(), 1);
    assert_eq!(ed.active().text(), "HEllo wORLD\nFOo bar baz\nMIxed 123\n");

    // 5. Visual multicursor (via `M`) + `U` transforms all matched cursors simultaneously
    send_keys(
        &mut ed,
        &[
            key('g'),
            key('g'),
            key('V'),
            key('G'),
            key('M'),
            key('b'),
            key('a'),
            key('.'),
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            key('U'),
        ],
    )
    .await;
    assert_eq!(ed.mode, Mode::Normal);
    assert_eq!(ed.active().cursors.len(), 2);
    assert_eq!(ed.active().text(), "HEllo wORLD\nFOo BAR BAZ\nMIxed 123\n");

    // 6. No-op visual `u` on already-lowercase text does not mark clean buffer dirty
    ed.active_mut().dirty = false;
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            key('g'),
            key('g'),
            key('0'),
            key('2'),
            key('l'),
            key('v'),
            key('2'),
            key('l'),
            key('u'),
        ],
    )
    .await;
    assert!(!ed.active().dirty);
}

#[tokio::test]
async fn e2e_gf_path_expansion_visual_location_and_open_path() {
    let dir = tempdir().unwrap();
    let target = dir.path().join("target.txt");
    std::fs::write(&target, "line1\nline2\n0123456789\nline4\n").unwrap();

    let sub_dir = dir.path().join("sub");
    std::fs::create_dir_all(&sub_dir).unwrap();
    let win_file = sub_dir.join("win.txt");
    std::fs::write(&win_file, "win content\n").unwrap();

    let spaced_dir = dir.path().join("dir with spaces");
    std::fs::create_dir_all(&spaced_dir).unwrap();
    let spaced_file = spaced_dir.join("spaced file.txt");
    std::fs::write(&spaced_file, "spaced content\n").unwrap();

    let var = "VEE_TEST_GF_ROOT_92831";
    unsafe {
        std::env::set_var(var, dir.path());
    }

    let index = dir.path().join("index.txt");
    let index_content = format!(
        "%{var}%/target.txt:3:5\n\
         %vee_test_gf_root_92831%\\sub\\win.txt\n\
         ${var}/target.txt\n\
         ${{{var}}}/target.txt\n\
         open \"%{var}%/dir with spaces/spaced file.txt\" here\n\
         msg = \"See ${var}/target.txt for info\"\n\
         ${var}/dir with spaces/spaced file.txt\n\
         ~\n\
         ~/nonexistent_vee_gf_test_92831.txt\n\
         %VEE_UNSET_GF_VAR_92831%/missing.txt\n"
    );
    std::fs::write(&index, &index_content).unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    let index_id = ed.open_path(&index).await.unwrap();

    // 1. `%VAR%/target.txt:3:5` opens target.txt and jumps to line 3 col 5 (0-based 2, 4)
    send_keys(&mut ed, &[key('g'), key('f')]).await;
    assert_eq!(ed.active().kind.file_path(), Some(target.as_path()));
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (2, 4)
    );

    // 2. Lowercase `%var%\sub\win.txt` (case-insensitive + backslash normalization)
    ed.switch_buffer(index_id);
    send_keys(&mut ed, &[key('2'), key('G'), key('0'), key('g'), key('f')]).await;
    assert_eq!(ed.active().kind.file_path(), Some(win_file.as_path()));

    // 3. `$VAR/target.txt`
    ed.switch_buffer(index_id);
    send_keys(&mut ed, &[key('3'), key('G'), key('0'), key('g'), key('f')]).await;
    assert_eq!(ed.active().kind.file_path(), Some(target.as_path()));

    // 4. `${VAR}/target.txt`
    ed.switch_buffer(index_id);
    send_keys(&mut ed, &[key('4'), key('G'), key('0'), key('g'), key('f')]).await;
    assert_eq!(ed.active().kind.file_path(), Some(target.as_path()));

    // 5. Quoted path with spaces (cursor on `spaces`)
    ed.switch_buffer(index_id);
    let line5_start = ed.active().rope.line_to_char(4);
    let line5 = ed.active().rope.line(4).to_string();
    let spaces_col = line5.find("spaces").unwrap();
    ed.active_mut().cursors = CursorSet::single(Cursor::point(line5_start + spaces_col));
    send_keys(&mut ed, &[key('g'), key('f')]).await;
    assert_eq!(ed.active().kind.file_path(), Some(spaced_file.as_path()));

    // 6. Prose inside quotes containing a path resolves the unquoted path under cursor
    ed.switch_buffer(index_id);
    let line6_start = ed.active().rope.line_to_char(5);
    let line6 = ed.active().rope.line(5).to_string();
    let target_col = line6.find("target").unwrap();
    ed.active_mut().cursors = CursorSet::single(Cursor::point(line6_start + target_col));
    send_keys(&mut ed, &[key('g'), key('f')]).await;
    assert_eq!(ed.active().kind.file_path(), Some(target.as_path()));

    // 7. Visual-mode `gf` opens unquoted path with spaces from selection
    ed.switch_buffer(index_id);
    send_keys(&mut ed, &[key('7'), key('G'), key('V'), key('g'), key('f')]).await;
    assert_eq!(ed.mode, Mode::Normal);
    assert_eq!(ed.active().kind.file_path(), Some(spaced_file.as_path()));

    // 8. `~` expands to home directory and opens oil directory buffer
    if let Some(home) = crate::config::home_dir() {
        ed.switch_buffer(index_id);
        send_keys(&mut ed, &[key('8'), key('G'), key('0'), key('g'), key('f')]).await;
        assert!(
            matches!(&ed.active().kind, BufferKind::Oil(p) if paths_match(p, &home)),
            "expected oil buffer at {}, got {:?}",
            home.display(),
            ed.active().kind
        );

        // 9. Missing `~/...` shows expanded path and raw path in status message
        ed.switch_buffer(index_id);
        send_keys(&mut ed, &[key('9'), key('G'), key('0'), key('g'), key('f')]).await;
        assert_eq!(ed.active_buffer, index_id);
        let expected_missing =
            vee_core::path::join_path(&home, "nonexistent_vee_gf_test_92831.txt");
        assert!(
            ed.status_message
                .contains(&expected_missing.display().to_string()),
            "expected expanded missing path in status_message, got: {}",
            ed.status_message
        );
        assert!(
            ed.status_message
                .contains("(from ~/nonexistent_vee_gf_test_92831.txt)"),
            "expected raw path note in status_message, got: {}",
            ed.status_message
        );
    }

    // 10. Unset env var is preserved verbatim in status message
    ed.switch_buffer(index_id);
    send_keys(
        &mut ed,
        &[key('1'), key('0'), key('G'), key('0'), key('g'), key('f')],
    )
    .await;
    assert_eq!(ed.active_buffer, index_id);
    assert_eq!(
        ed.status_message,
        "File not found: %VEE_UNSET_GF_VAR_92831%/missing.txt"
    );

    // 11. `:e` expands env vars via `open_path`
    ed.execute_ex_command(&format!("e %{var}%/sub/win.txt"))
        .await;
    assert_eq!(ed.active().kind.file_path(), Some(win_file.as_path()));

    unsafe {
        std::env::remove_var(var);
    }
}

#[tokio::test]
async fn e2e_ex_commands_are_lowercase_and_categorized() {
    // Every registered Ex command in completion table must be lowercase and free of hyphens/camelCase.
    for &(cmd, _) in crate::features::git::fugitive::EX_COMMANDS {
        assert!(
            !cmd.chars().any(char::is_uppercase),
            "EX_COMMANDS contains capitalized command: {cmd}"
        );
        assert!(
            !cmd.contains('-') && !cmd.contains('_'),
            "EX_COMMANDS contains multiword delimiter in command: {cmd}"
        );
    }

    let dir = tempdir().unwrap();
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );

    // Legacy capitalized & compound/multiword commands must all be rejected.
    for legacy in [
        "LspInfo",
        "LspRestart",
        "TSInstall",
        "TSUninstall",
        "TSUpdate",
        "TreeSitter",
        "Oil",
        "OilUnpack",
        "OilArchive",
        "oilunpack",
        "oilarchive",
        "Git",
        "Undotree",
        "Format",
        "Grapple",
        "FindFiles",
        "LiveGrep",
        "Buffers",
        "TrimWhitespace",
        "config-reload",
        "qnext",
        "qprev",
        "qopen",
        "qclose",
        "qtoggle",
        "qclear",
        "qexport",
        "qimport",
    ] {
        ed.execute_ex_command(legacy).await;
        assert_eq!(
            ed.status_message,
            format!("Not an editor command: {legacy}"),
            "legacy command `{legacy}` should have been removed"
        );
    }

    // Categorized lowercase commands work cleanly.
    ed.execute_ex_command("finder files").await;
    assert_eq!(
        ed.finder.as_ref().map(|f| f.kind),
        Some(PickerKind::FindFiles)
    );
    ed.finder = None;

    ed.execute_ex_command("finder grep").await;
    assert_eq!(
        ed.finder.as_ref().map(|f| f.kind),
        Some(PickerKind::LiveGrep)
    );
    ed.finder = None;

    ed.execute_ex_command("finder buffers").await;
    assert_eq!(
        ed.finder.as_ref().map(|f| f.kind),
        Some(PickerKind::Buffers)
    );
    ed.finder = None;

    ed.execute_ex_command("config reload").await;
    assert!(
        ed.status_message.contains("Reloaded config")
            || ed.status_message.contains("Config reload error")
    );

    // Subcommand completion works for category commands.
    send_keys(&mut ed, &[key(':')]).await;
    for c in "finder ".chars() {
        ed.handle_key(key(c)).await;
    }
    assert!(ed.cmd_suggestions.iter().any(|s| s.label == "files"));
    assert!(ed.cmd_suggestions.iter().any(|s| s.label == "grep"));
    assert!(ed.cmd_suggestions.iter().any(|s| s.label == "buffers"));
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
}

#[tokio::test]
async fn e2e_visual_mode_and_explicit_ranges_for_sort_and_substitute() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("range.txt");
    std::fs::write(
        &file,
        "header foo\ndelta foo\nalpha foo\ncharlie foo\nbeta foo\nfooter foo\n",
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
    ed.open_path(&file).await.unwrap();

    // 0. Before any visual selection, `:'<,'>sort` reports `E20: Mark not set`
    ed.execute_ex_command("'<,'>sort").await;
    assert!(ed.status_message.contains("E20"));

    // 1. Visual-line select lines 2..=5 (`j`, `V`, `3j`) and press `:` -> pre-fills `'<,'>`
    send_keys(&mut ed, &[key('j'), key('V'), key('3'), key('j'), key(':')]).await;
    assert_eq!(ed.mode, Mode::Command(CmdKind::Ex));
    assert_eq!(ed.cmd_input, "'<,'>");

    // Tab-complete `'<,'>so<Tab>` -> `'<,'>sort` and press Enter
    send_keys(
        &mut ed,
        &[
            key('s'),
            key('o'),
            KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.cmd_input, "'<,'>sort");
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)],
    )
    .await;
    assert_eq!(ed.mode, Mode::Normal);
    assert_eq!(
        ed.active().text(),
        "header foo\nalpha foo\nbeta foo\ncharlie foo\ndelta foo\nfooter foo\n"
    );

    // 2. Charwise visual (`v`) across lines 2..=3, press `:`, type `s/foo/BAR/g`
    //    Live preview highlights ONLY the 2 matches on lines 2..=3 (not header/charlie/delta/footer)!
    ed.execute_ex_command("2").await;
    send_keys(&mut ed, &[key('v'), key('j'), key(':')]).await;
    assert_eq!(ed.cmd_input, "'<,'>");
    for ch in "s/foo/BAR/g".chars() {
        ed.handle_key(key(ch)).await;
    }
    assert_eq!(
        ed.incsearch_matches.len(),
        2,
        "live preview must only highlight matches within visual range, got {:?}",
        ed.incsearch_matches
    );
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)],
    )
    .await;
    assert_eq!(
        ed.active().text(),
        "header foo\nalpha BAR\nbeta BAR\ncharlie foo\ndelta foo\nfooter foo\n"
    );

    // 3. Visual-block (`<C-v>`) across lines 4..=5 -> `:'<,'>s/foo/BAZ/g` replaces whole touched lines
    ed.execute_ex_command("4").await;
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('v'), KeyModifiers::CONTROL),
            key('j'),
            key(':'),
        ],
    )
    .await;
    assert_eq!(ed.cmd_input, "'<,'>");
    for ch in "s/foo/BAZ/g".chars() {
        ed.handle_key(key(ch)).await;
    }
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)],
    )
    .await;
    assert_eq!(
        ed.active().text(),
        "header foo\nalpha BAR\nbeta BAR\ncharlie BAZ\ndelta BAZ\nfooter foo\n"
    );

    // 4. Reusing `:'<,'>sort!` from Normal mode reverses lines 4..=5 using saved visual marks
    ed.execute_ex_command("'<,'>sort!").await;
    assert_eq!(
        ed.active().text(),
        "header foo\nalpha BAR\nbeta BAR\ndelta BAZ\ncharlie BAZ\nfooter foo\n"
    );

    // 5. Explicit ranges: `:2,5sort`, `:1,2s/foo/TOP/g`, `:%sort!`
    ed.execute_ex_command("2,5sort").await;
    assert_eq!(
        ed.active().text(),
        "header foo\nalpha BAR\nbeta BAR\ncharlie BAZ\ndelta BAZ\nfooter foo\n"
    );
    ed.execute_ex_command("1,2s/foo/TOP/g").await;
    assert_eq!(
        ed.active().text(),
        "header TOP\nalpha BAR\nbeta BAR\ncharlie BAZ\ndelta BAZ\nfooter foo\n"
    );
    ed.execute_ex_command("%sort!").await;
    assert_eq!(
        ed.active().text(),
        "header TOP\nfooter foo\ndelta BAZ\ncharlie BAZ\nbeta BAR\nalpha BAR\n"
    );
}

#[tokio::test]
async fn equal_motion_auto_indents_line_file_and_visual_selection() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("messy.rs");
    let messy = "fn main() {\nlet x = 1;\nif x > 0 {\n  println!(\"ok\");\n   }\n  }\n";
    std::fs::write(&path, messy).unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.tab_size = 4;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&path).await.unwrap();

    // 1. `gg=G` auto-indents the entire file cleanly
    send_keys(&mut ed, &[key('g'), key('g'), key('='), key('G')]).await;
    assert_eq!(
        ed.active().text(),
        "fn main() {\n    let x = 1;\n    if x > 0 {\n        println!(\"ok\");\n    }\n}\n"
    );

    // 2. Undo restores original, then `j==` indents only line 1
    send_keys(&mut ed, &[key('u')]).await;
    assert_eq!(ed.active().text(), messy);
    send_keys(&mut ed, &[key('j'), key('='), key('=')]).await;
    assert_eq!(ed.active().rope.line(1).to_string(), "    let x = 1;\n");

    // 3. Visual line `ggjVj=` indents lines 1..=2
    send_keys(&mut ed, &[key('u')]).await;
    send_keys(
        &mut ed,
        &[key('g'), key('g'), key('j'), key('V'), key('j'), key('=')],
    )
    .await;
    assert_eq!(ed.mode, Mode::Normal);
    assert_eq!(ed.active().rope.line(1).to_string(), "    let x = 1;\n");
    assert_eq!(ed.active().rope.line(2).to_string(), "    if x > 0 {\n");
}

#[tokio::test]
async fn e2e_visual_selection_highlight_preserved_in_ex_cmdline() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("vis_cmd.txt");
    std::fs::write(
        &file,
        "alpha foo\nbeta foo\ngamma foo\ndelta foo\nepsilon foo\n",
    )
    .unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.zen.start_enabled = false;
    cfg.show_signcolumn = false;
    cfg.show_line_numbers = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    let sel_bg = ed.theme.selection.bg;
    let match_bg = ed.theme.statusline_mode_visual.bg;
    let selected_cells = |ed: &mut Editor| -> Vec<(u16, u16)> {
        let mut surface = Surface::new(40, 10);
        ed.render(&mut surface);
        let mut cells = Vec::new();
        for y in 0..5 {
            for x in 0..20 {
                if surface.cell_at(x, y).is_some_and(|c| c.style.bg == sel_bg) {
                    cells.push((x, y));
                }
            }
        }
        cells
    };

    // 1. Charwise visual (`v`): select from col 2 on line 0 through col 4 on line 1
    send_keys(
        &mut ed,
        &[key('l'), key('l'), key('v'), key('j'), key('l'), key('l')],
    )
    .await;
    assert_eq!(ed.mode, Mode::Visual);
    let before_charwise = selected_cells(&mut ed);
    assert!(!before_charwise.is_empty());

    // Pressing `:` must keep the exact same visual selection cells highlighted
    send_keys(&mut ed, &[key(':')]).await;
    assert_eq!(ed.mode, Mode::Command(CmdKind::Ex));
    assert_eq!(ed.cmd_input, "'<,'>");
    let during_charwise = selected_cells(&mut ed);
    assert_eq!(
        during_charwise, before_charwise,
        "charwise visual highlight must remain identical after pressing ':'"
    );
    // Cursors stay cleanly collapsed while in Ex mode
    assert_eq!(
        ed.active().cursors.primary().anchor,
        ed.active().cursors.primary().head
    );

    // 2. Backspacing `>` to `'<,'` clears the highlight; typing `>` restores it
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE)],
    )
    .await;
    assert_eq!(ed.cmd_input, "'<,'");
    assert!(
        selected_cells(&mut ed).is_empty(),
        "incomplete range `'<,'` must not highlight"
    );
    send_keys(&mut ed, &[key('>')]).await;
    assert_eq!(ed.cmd_input, "'<,'>");
    assert_eq!(selected_cells(&mut ed), before_charwise);

    // 3. Clearing cmdline with `<C-u>` clears the highlight
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL)],
    )
    .await;
    assert_eq!(ed.cmd_input, "");
    assert!(selected_cells(&mut ed).is_empty());

    // 4. Escaping Ex mode leaves Normal mode with no highlight
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    assert_eq!(ed.mode, Mode::Normal);
    assert!(selected_cells(&mut ed).is_empty());

    // 5. Visual-line (`V`) on lines 1..=3 -> `:` preserves full-line highlight
    ed.execute_ex_command("2").await;
    send_keys(&mut ed, &[key('V'), key('2'), key('j')]).await;
    assert_eq!(ed.mode, Mode::VisualLine);
    let before_vline = selected_cells(&mut ed);
    assert!(before_vline.iter().all(|&(_, y)| (1..=3).contains(&y)));
    assert!(before_vline.iter().any(|&(_, y)| y == 1));
    assert!(before_vline.iter().any(|&(_, y)| y == 3));

    send_keys(&mut ed, &[key(':')]).await;
    assert_eq!(ed.mode, Mode::Command(CmdKind::Ex));
    assert_eq!(ed.cmd_input, "'<,'>");
    assert_eq!(
        selected_cells(&mut ed),
        before_vline,
        "visual-line highlight must remain identical after pressing ':'"
    );

    // 6. Typing `s/foo/BAR/g` keeps selection bg on non-match text AND highlights live matches
    for ch in "s/foo/BAR/g".chars() {
        ed.handle_key(key(ch)).await;
    }
    {
        let mut surface = Surface::new(40, 10);
        ed.render(&mut surface);
        // Line 1 ("beta foo"): 'b' (col 0) still has selection bg, 'f' (col 5) has match bg
        assert_eq!(surface.cell_at(0, 1).unwrap().style.bg, sel_bg);
        assert_eq!(surface.cell_at(5, 1).unwrap().style.bg, match_bg);
        // Line 0 ("alpha foo") is outside selection: neither selection nor match bg
        assert_ne!(surface.cell_at(0, 0).unwrap().style.bg, sel_bg);
        assert_ne!(surface.cell_at(6, 0).unwrap().style.bg, match_bg);
    }

    // Pressing Enter executes the substitution and clears visual highlighting
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)],
    )
    .await;
    assert_eq!(ed.mode, Mode::Normal);
    assert!(selected_cells(&mut ed).is_empty());
    assert_eq!(
        ed.active().text(),
        "alpha foo\nbeta BAR\ngamma BAR\ndelta BAR\nepsilon foo\n"
    );

    // 7. Recalling `'<,'>s/foo/BAR/g` from history after buffer edit highlights resolved lines 1..=3
    send_keys(
        &mut ed,
        &[key(':'), KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)],
    )
    .await;
    assert_eq!(ed.cmd_input, "'<,'>s/foo/BAR/g");
    let recalled = selected_cells(&mut ed);
    assert!(!recalled.is_empty());
    assert!(recalled.iter().all(|&(_, y)| (1..=3).contains(&y)));

    // 8. Shifted visual range `'<+1,'>-1` highlights only line 2
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL)],
    )
    .await;
    for ch in "'<+1,'>-1".chars() {
        ed.handle_key(key(ch)).await;
    }
    let shifted = selected_cells(&mut ed);
    assert!(!shifted.is_empty());
    assert!(
        shifted.iter().all(|&(_, y)| y == 2),
        "expected only line 2 highlighted for '<+1,'>-1, got {shifted:?}"
    );
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;

    // 9. Visual-block (`<C-v>`) -> `:` preserves highlight and does not bleed into unfocused split
    ed.execute_ex_command("vsplit").await;
    ed.execute_ex_command("1").await;
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('v'), KeyModifiers::CONTROL),
            key('j'),
            key('l'),
        ],
    )
    .await;
    assert_eq!(ed.mode, Mode::VisualBlock);
    let mut s_before = Surface::new(60, 10);
    ed.render(&mut s_before);
    send_keys(&mut ed, &[key(':')]).await;
    assert_eq!(ed.cmd_input, "'<,'>");
    let mut s_during = Surface::new(60, 10);
    ed.render(&mut s_during);
    let collect_bg = |s: &Surface| -> Vec<(u16, u16)> {
        let mut out = Vec::new();
        for y in 0..5 {
            for x in 0..60 {
                if s.cell_at(x, y).is_some_and(|c| c.style.bg == sel_bg) {
                    out.push((x, y));
                }
            }
        }
        out
    };
    let block_before = collect_bg(&s_before);
    let block_during = collect_bg(&s_during);
    assert!(!block_before.is_empty());
    assert_eq!(
        block_during, block_before,
        "visual-block highlight must stay identical in Ex mode and never bleed to unfocused split"
    );
}

#[tokio::test]
async fn e2e_visual_search_motion_forward_backward_next_prev_and_folds() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("vis_search.txt");
    let content = concat!(
        "alpha one beta\n",  // line 0 (len 15)
        "gamma one delta\n", // line 1 (starts at 15)
        "hidden one line\n", // line 2 (starts at 31)
        "folded tail\n",     // line 3 (starts at 47)
        "omega one end\n",   // line 4 (starts at 59)
    );
    std::fs::write(&file, content).unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.zen.start_enabled = false;
    cfg.show_signcolumn = false;
    cfg.show_line_numbers = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    let sel_bg = ed.theme.selection.bg;
    let match_bg = ed.theme.statusline_mode_visual.bg;
    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    let esc = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
    let bs = KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE);

    // 1. Charwise `v` + `/one`: live incsearch extends selection preview AND highlights matches
    send_keys(&mut ed, &[key('v'), key('/'), key('o'), key('n'), key('e')]).await;
    assert_eq!(ed.mode, Mode::Command(CmdKind::SearchForward));
    let first_one = "alpha ".len(); // 6
    let second_one = "alpha one beta\ngamma ".len(); // 21
    let third_one = "alpha one beta\ngamma one delta\nhidden ".len(); // 38
    let fourth_one = "alpha one beta\ngamma one delta\nhidden one line\nfolded tail\nomega ".len(); // 65
    assert_eq!(ed.active().cursors.primary().anchor, 0);
    assert_eq!(ed.active().cursors.primary().head, first_one);
    {
        let mut s = Surface::new(40, 10);
        ed.render(&mut s);
        // Col 0 ('a') has selection bg, col 6 ('o') has live match bg
        assert_eq!(s.cell_at(0, 0).unwrap().style.bg, sel_bg);
        assert_eq!(s.cell_at(6, 0).unwrap().style.bg, match_bg);
    }

    // Canceling with <Esc> restores Visual mode & original cursor (0..=0)
    send_keys(&mut ed, &[esc]).await;
    assert_eq!(ed.mode, Mode::Visual);
    assert_eq!(ed.active().cursors.primary().anchor, 0);
    assert_eq!(ed.active().cursors.primary().head, 0);

    // Empty backspace on `/` also cancels cleanly back to Visual mode
    send_keys(&mut ed, &[key('/'), bs]).await;
    assert_eq!(ed.mode, Mode::Visual);
    assert_eq!(ed.active().cursors.primary().anchor, 0);
    assert_eq!(ed.active().cursors.primary().head, 0);

    // 2. Confirming `/one<CR>` stays in Visual mode and extends head to first match
    send_keys(&mut ed, &[key('/'), key('o'), key('n'), key('e'), enter]).await;
    assert_eq!(ed.mode, Mode::Visual);
    assert_eq!(ed.active().cursors.primary().anchor, 0);
    assert_eq!(ed.active().cursors.primary().head, first_one);

    // 3. `n` and `N` in Visual mode advance/retreat head while preserving anchor and Visual mode
    send_keys(&mut ed, &[key('n')]).await;
    assert_eq!(ed.mode, Mode::Visual);
    assert_eq!(ed.active().cursors.primary().anchor, 0);
    assert_eq!(ed.active().cursors.primary().head, second_one);

    send_keys(&mut ed, &[key('N')]).await;
    assert_eq!(ed.mode, Mode::Visual);
    assert_eq!(ed.active().cursors.primary().anchor, 0);
    assert_eq!(ed.active().cursors.primary().head, first_one);

    // Visual `d` operates on the search-extended selection ("alpha o" = chars 0..=6)
    send_keys(&mut ed, &[key('d')]).await;
    assert_eq!(ed.mode, Mode::Normal);
    assert!(ed.active().text().starts_with("ne beta\n"));

    // Undo to restore original buffer
    send_keys(&mut ed, &[key('u')]).await;
    assert_eq!(ed.active().text(), content);

    // 4. Visual-Line (`V`) + backward `?` search from line 4 stays in VisualLine & highlights lines
    ed.execute_ex_command("5").await; // line 4 ("omega one end")
    let line4_start = ed.active().rope.line_to_char(4);
    send_keys(
        &mut ed,
        &[
            key('V'),
            key('?'),
            key('g'),
            key('a'),
            key('m'),
            key('m'),
            key('a'),
        ],
    )
    .await;
    assert_eq!(ed.mode, Mode::Command(CmdKind::SearchBackward));
    {
        let mut s = Surface::new(40, 10);
        ed.render(&mut s);
        // Line 0 unselected; lines 1..=4 highlighted as visual-line preview
        assert_ne!(s.cell_at(0, 0).unwrap().style.bg, sel_bg);
        assert_eq!(s.cell_at(0, 4).unwrap().style.bg, sel_bg);
        assert_eq!(s.cell_at(6, 1).unwrap().style.bg, sel_bg);
    }
    send_keys(&mut ed, &[enter]).await;
    assert_eq!(ed.mode, Mode::VisualLine);
    assert_eq!(ed.active().cursors.primary().anchor, line4_start);
    assert_eq!(ed.active().cursors.primary().head, 15); // start of "gamma" on line 1

    // Pattern not found keeps VisualLine mode & selection intact
    send_keys(&mut ed, &[key('/'), key('z'), key('z'), key('z'), enter]).await;
    assert_eq!(ed.mode, Mode::VisualLine);
    assert!(ed.status_message.contains("Pattern not found"));
    assert_eq!(ed.active().cursors.primary().anchor, line4_start);
    assert_eq!(ed.active().cursors.primary().head, 15);
    send_keys(&mut ed, &[esc]).await;

    // 5. Visual-Block (`<C-v>`) + count `2/one<CR>` jumps to second match and stays in VisualBlock
    ed.execute_ex_command("1").await;
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('v'), KeyModifiers::CONTROL),
            key('2'),
            key('/'),
            key('o'),
            key('n'),
            key('e'),
            enter,
        ],
    )
    .await;
    assert_eq!(ed.mode, Mode::VisualBlock);
    assert_eq!(ed.active().cursors.primary().anchor, 0);
    assert_eq!(ed.active().cursors.primary().head, second_one);

    // 6. Folded match auto-unfolds during visual incsearch and restores on <Esc>, unfolds on <CR>
    send_keys(&mut ed, &[esc]).await;
    ed.execute_ex_command("1").await;
    ed.active_mut().add_fold(1, 3);
    assert!(ed.active().is_line_hidden_by_fold(2));

    send_keys(
        &mut ed,
        &[
            key('v'),
            key('/'),
            key('h'),
            key('i'),
            key('d'),
            key('d'),
            key('e'),
            key('n'),
        ],
    )
    .await;
    assert!(!ed.active().is_line_hidden_by_fold(2));
    send_keys(&mut ed, &[esc]).await;
    assert_eq!(ed.mode, Mode::Visual);
    assert!(ed.active().is_line_hidden_by_fold(2));

    send_keys(
        &mut ed,
        &[
            key('/'),
            key('h'),
            key('i'),
            key('d'),
            key('d'),
            key('e'),
            key('n'),
            enter,
        ],
    )
    .await;
    assert_eq!(ed.mode, Mode::Visual);
    assert!(!ed.active().is_line_hidden_by_fold(2));
    assert_eq!(ed.active().cursors.primary().anchor, 0);
    assert_eq!(ed.active().cursors.primary().head, 31);

    // `n` with `one` wraps cleanly too
    send_keys(&mut ed, &[key('/'), key('o'), key('n'), key('e'), enter]).await;
    assert_eq!(ed.active().cursors.primary().head, third_one);
    send_keys(&mut ed, &[key('n')]).await;
    assert_eq!(ed.active().cursors.primary().head, fourth_one);
}
