use super::*;

#[tokio::test]
async fn e2e_treesitter_tag_textobjects_and_jumps() {
    let dir = tempdir().unwrap();
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );

    // 1. Plain buffer with no Tree-sitter parser -> `vat`/`vit` is a no-op (Tree-sitter only)
    let plain_file = dir.path().join("plain.txt");
    std::fs::write(&plain_file, "<div>hello</div>\n").unwrap();
    ed.open_path(&plain_file).await.unwrap();
    let h_pos = ed.active().text().find("hello").unwrap();
    ed.active_mut().cursors = CursorSet::single(Cursor::point(h_pos));
    send_keys(&mut ed, &[key('d'), key('i'), key('t')]).await;
    assert_eq!(ed.active().text(), "<div>hello</div>\n");

    // 2. HTML buffer (skip if html parser isn't installed in test environment)
    let html_file = dir.path().join("index.html");
    let html_src = "<section><div><span>x</span><br><p></p></div></section>\n";
    std::fs::write(&html_file, html_src).unwrap();
    let html_id = ed.open_path(&html_file).await.unwrap();
    if !ed.syntax_states.contains_key(&html_id) {
        return;
    }

    // 2a. Repeated `vit` expansion from a 1-char tag body `<span>x</span>`
    let x_pos = html_src.find('x').unwrap();
    ed.active_mut().cursors = CursorSet::single(Cursor::point(x_pos));
    send_keys(&mut ed, &[key('v'), key('i'), key('t')]).await;
    assert_eq!(ed.mode, Mode::Visual);
    assert_eq!(ed.visual_primary_selection_text(), "x");
    send_keys(&mut ed, &[key('i'), key('t')]).await;
    assert_eq!(
        ed.visual_primary_selection_text(),
        "<span>x</span><br><p></p>"
    );
    send_keys(&mut ed, &[key('i'), key('t')]).await;
    assert_eq!(
        ed.visual_primary_selection_text(),
        "<div><span>x</span><br><p></p></div>"
    );
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;

    // 2b. Repeated `vat` expansion: `<span>x</span>` -> `<div>...</div>` -> `<section>...</section>`
    ed.active_mut().cursors = CursorSet::single(Cursor::point(x_pos));
    send_keys(&mut ed, &[key('v'), key('a'), key('t')]).await;
    assert_eq!(ed.visual_primary_selection_text(), "<span>x</span>");
    send_keys(&mut ed, &[key('a'), key('t')]).await;
    assert_eq!(
        ed.visual_primary_selection_text(),
        "<div><span>x</span><br><p></p></div>"
    );
    send_keys(&mut ed, &[key('a'), key('t')]).await;
    assert_eq!(
        ed.visual_primary_selection_text(),
        "<section><div><span>x</span><br><p></p></div></section>"
    );
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;

    // 2c. HTML void element `<br>`: `vat` selects `<br>`, `vit` expands to enclosing `<div>`
    let br_pos = html_src.find("<br>").unwrap() + 1;
    ed.active_mut().cursors = CursorSet::single(Cursor::point(br_pos));
    send_keys(&mut ed, &[key('v'), key('a'), key('t')]).await;
    assert_eq!(ed.visual_primary_selection_text(), "<br>");
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    ed.active_mut().cursors = CursorSet::single(Cursor::point(br_pos));
    send_keys(&mut ed, &[key('v'), key('i'), key('t')]).await;
    assert_eq!(
        ed.visual_primary_selection_text(),
        "<span>x</span><br><p></p>"
    );
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;

    // 2d. `]t` / `[t` tag navigation
    ed.active_mut().cursors = CursorSet::single(Cursor::point(x_pos));
    send_keys(&mut ed, &[key(']'), key('t')]).await;
    assert_eq!(
        ed.active().cursors.primary().head,
        html_src.find("</span>").unwrap() + "</span>".len() - 1
    );
    send_keys(&mut ed, &[key('['), key('t')]).await;
    assert_eq!(
        ed.active().cursors.primary().head,
        html_src.find("<span>").unwrap()
    );
    send_keys(&mut ed, &[key('['), key('t')]).await;
    assert_eq!(
        ed.active().cursors.primary().head,
        html_src.find("<div>").unwrap()
    );

    // 2e. Empty tag `<p></p>`: `vit` collapses inside and exits Visual; `cit` enters Insert mode inside
    let p_pos = html_src.find("<p></p>").unwrap() + 1;
    ed.active_mut().cursors = CursorSet::single(Cursor::point(p_pos));
    send_keys(&mut ed, &[key('v'), key('i'), key('t')]).await;
    assert_eq!(ed.mode, Mode::Normal);
    assert_eq!(
        ed.active().cursors.primary().head,
        html_src.find("</p>").unwrap()
    );

    ed.active_mut().cursors = CursorSet::single(Cursor::point(p_pos));
    send_keys(
        &mut ed,
        &[
            key('c'),
            key('i'),
            key('t'),
            key('o'),
            key('k'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(
        ed.active().text(),
        "<section><div><span>x</span><br><p>ok</p></div></section>\n"
    );

    // 2f. `yit`, `dit`, `dat`, `cat`
    let ok_pos = ed.active().text().find("ok").unwrap();
    ed.active_mut().cursors = CursorSet::single(Cursor::point(ok_pos));
    send_keys(&mut ed, &[key('y'), key('i'), key('t')]).await;
    assert_eq!(ed.registers.get(None).unwrap().text, "ok");

    send_keys(&mut ed, &[key('d'), key('i'), key('t')]).await;
    assert_eq!(
        ed.active().text(),
        "<section><div><span>x</span><br><p></p></div></section>\n"
    );

    let p2_pos = ed.active().text().find("<p></p>").unwrap() + 1;
    ed.active_mut().cursors = CursorSet::single(Cursor::point(p2_pos));
    send_keys(&mut ed, &[key('d'), key('a'), key('t')]).await;
    assert_eq!(
        ed.active().text(),
        "<section><div><span>x</span><br></div></section>\n"
    );

    // 3. TSX JSX fragment `<>...</>` and self-closing `<Icon />`
    let tsx_file = dir.path().join("App.tsx");
    let tsx_src = "const App = () => <><span><Icon />hi</span></>;\n";
    std::fs::write(&tsx_file, tsx_src).unwrap();
    let tsx_id = ed.open_path(&tsx_file).await.unwrap();
    if ed.syntax_states.contains_key(&tsx_id) {
        let hi_pos = tsx_src.find("hi").unwrap();
        ed.active_mut().cursors = CursorSet::single(Cursor::point(hi_pos));
        send_keys(&mut ed, &[key('v'), key('a'), key('t')]).await;
        assert_eq!(
            ed.visual_primary_selection_text(),
            "<span><Icon />hi</span>"
        );
        send_keys(&mut ed, &[key('a'), key('t')]).await;
        assert_eq!(
            ed.visual_primary_selection_text(),
            "<><span><Icon />hi</span></>"
        );
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    }
}

#[tokio::test]
async fn e2e_treesitter_textobject_delete_function() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("sample.rs");
    std::fs::write(&file, "fn one() {\n    let x = 1;\n}\nfn two() {}\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();
    if !ed.syntax_registry.is_parser_installed("rust") {
        return;
    }
    assert!(!ed.active().highlights.is_empty());

    if ed
        .syntax_registry
        .get("rust")
        .and_then(|g| g.textobjects_query().map(|_| ()))
        .is_some()
    {
        // Move inside `fn one()` and delete `daf` (delete around function via Tree-sitter!)
        send_keys(&mut ed, &[key('j'), key('d'), key('a'), key('f')]).await;
        assert_eq!(ed.active().text().trim(), "fn two() {}");
    }
}

#[tokio::test]
async fn e2e_set_filetype_updates_language_syntax_and_queries() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("Makefile_custom");
    std::fs::write(&file, "fn main() {\n    let x = 42;\n}\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();
    assert_eq!(ed.active().language, None);

    // `:set ft=rs` normalizes to `rust` and initializes syntax highlighting when installed
    ed.execute_ex_command("set ft=rs").await;
    assert_eq!(ed.active().language.as_deref(), Some("rust"));
    assert_eq!(ed.status_message, "filetype=rust");
    if ed.syntax_registry.is_parser_installed("rust") {
        assert!(
            !ed.active().highlights.is_empty(),
            "expected Tree-sitter highlights after :set ft=rs"
        );
    }

    // `:set ft?` queries current filetype
    ed.execute_ex_command("set ft?").await;
    assert_eq!(ed.status_message, "  filetype=rust");

    // `:setf python` switches filetype
    ed.execute_ex_command("setf python").await;
    assert_eq!(ed.active().language.as_deref(), Some("python"));

    // `:set ft=` clears filetype and syntax highlights
    ed.execute_ex_command("set ft=").await;
    assert_eq!(ed.active().language, None);
    assert!(ed.active().highlights.is_empty());
    assert_eq!(ed.status_message, "filetype=");

    // `:setlocal filetype=toml` works too
    ed.execute_ex_command("setlocal filetype=toml").await;
    assert_eq!(ed.active().language.as_deref(), Some("toml"));
}

#[tokio::test]
async fn e2e_ex_command_autocompletion_commands_options_themes_and_paths() {
    let dir = tempdir().unwrap();
    let sub = dir.path().join("src");
    std::fs::create_dir_all(&sub).unwrap();
    let main_rs = sub.join("main.rs");
    std::fs::write(&main_rs, "fn main() {}\n").unwrap();
    std::fs::write(dir.path().join("README.md"), "# hi\n").unwrap();

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&main_rs).await.unwrap();

    let tab = KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE);
    let esc = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);

    // 1. Command name completion: `:res` -> `restart`
    send_keys(&mut ed, &[key(':'), key('r'), key('e'), key('s')]).await;
    assert!(ed.cmd_suggestions.iter().any(|s| s.label == "restart"));
    assert!(ed.cmd_suggestions.iter().any(|s| s.label == "restart!"));
    send_keys(&mut ed, &[tab]).await;
    assert_eq!(ed.cmd_input, "restart");
    send_keys(&mut ed, &[esc]).await;

    // 2. Empty `:` stays uncluttered until `<Tab>` is pressed
    send_keys(&mut ed, &[key(':')]).await;
    assert!(ed.cmd_suggestions.is_empty());
    send_keys(&mut ed, &[tab]).await;
    assert!(!ed.cmd_suggestions.is_empty());
    assert!(!ed.cmd_input.is_empty());
    send_keys(&mut ed, &[esc]).await;

    // 3. `:set` option completion
    send_keys(
        &mut ed,
        &[
            key(':'),
            key('s'),
            key('e'),
            key('t'),
            key(' '),
            key('i'),
            key('g'),
            key('n'),
        ],
    )
    .await;
    assert!(ed.cmd_suggestions.iter().any(|s| s.label == "ignorecase"));
    send_keys(&mut ed, &[tab]).await;
    assert_eq!(ed.cmd_input, "set ignorecase");
    send_keys(&mut ed, &[esc]).await;

    // 4. `:theme` completion
    send_keys(
        &mut ed,
        &[
            key(':'),
            key('t'),
            key('h'),
            key('e'),
            key('m'),
            key('e'),
            key(' '),
            key('g'),
            key('r'),
        ],
    )
    .await;
    assert!(ed.cmd_suggestions.iter().any(|s| s.label == "gruvbox"));
    send_keys(&mut ed, &[tab]).await;
    assert_eq!(ed.cmd_input, "theme gruvbox");
    send_keys(&mut ed, &[esc]).await;

    // 5. Filesystem path completion for `:e src/`
    send_keys(
        &mut ed,
        &[
            key(':'),
            key('e'),
            key(' '),
            key('s'),
            key('r'),
            key('c'),
            key('/'),
        ],
    )
    .await;
    assert!(ed.cmd_suggestions.iter().any(|s| s.label == "src/main.rs"));
    send_keys(&mut ed, &[tab]).await;
    assert_eq!(ed.cmd_input, "e src/main.rs");
    send_keys(&mut ed, &[esc]).await;
}

#[tokio::test]
async fn e2e_cmdline_completion_delay_and_immediate_tab_reveal() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("demo.rs");
    std::fs::write(&file, "fn main() {}\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    assert_eq!(cfg.cmdline_completion_delay_ms, 500);

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    let esc = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
    let tab = KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE);
    let render_screen = |ed: &mut Editor| -> String {
        let mut surface = Surface::new(100, 24);
        ed.render(&mut surface);
        (0..24)
            .map(|y| {
                (0..100)
                    .map(|x| surface.cell_at(x, y).unwrap().ch)
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    // 0. Single-char commands like `:w` never schedule an auto-popup (no flicker on save)
    send_keys(&mut ed, &[key(':'), key('w')]).await;
    assert!(!ed.cmd_suggestions.is_empty());
    assert!(ed.cmd_suggestions_ready_at.is_none());
    assert!(!ed.cmdline_suggestions_visible());
    let screen_w = render_screen(&mut ed);
    assert!(
        !screen_w.contains("Write and quit"),
        "`:w` must not render completion popup:\n{screen_w}"
    );
    // Pressing `<Tab>` on `:w` still reveals completions immediately
    send_keys(&mut ed, &[tab]).await;
    assert!(ed.cmdline_suggestions_visible());
    assert!(render_screen(&mut ed).contains("Write and quit"));
    send_keys(&mut ed, &[esc]).await;

    // 1. Typing `:res` computes suggestions, but popup stays hidden until delay elapses
    send_keys(&mut ed, &[key(':'), key('r'), key('e'), key('s')]).await;
    assert!(!ed.cmd_suggestions.is_empty());
    assert!(
        !ed.cmdline_suggestions_visible(),
        "cmdline suggestions must wait for cmdline_completion_delay_ms before showing"
    );
    assert!(!render_screen(&mut ed).contains("restart!"));

    // 2. Once delay elapses, suggestions become visible and render on screen
    ed.cmd_suggestions_ready_at =
        Some(std::time::Instant::now() - std::time::Duration::from_millis(1));
    assert!(ed.cmdline_suggestions_visible());
    assert!(render_screen(&mut ed).contains("restart!"));

    // 3. Continuing to type while visible updates live without hiding/re-delaying
    send_keys(&mut ed, &[key('t')]).await;
    assert!(ed.cmdline_suggestions_visible());
    assert!(ed.cmd_suggestions.iter().any(|s| s.label == "restart"));

    // 4. Esc clears suggestions and timer
    send_keys(&mut ed, &[esc]).await;
    assert!(!ed.cmdline_suggestions_visible());
    assert!(ed.cmd_suggestions_ready_at.is_none());

    // 5. Pressing <Tab> before delay elapses immediately reveals suggestions
    send_keys(&mut ed, &[key(':'), key('t'), key('h')]).await;
    assert!(!ed.cmdline_suggestions_visible());
    send_keys(&mut ed, &[tab]).await;
    assert!(ed.cmdline_suggestions_visible());
    assert_eq!(ed.cmd_input, "theme");
    send_keys(&mut ed, &[esc]).await;
}

#[tokio::test]
async fn e2e_lsp_hover_cursor_popup_syntax_highlighting_and_double_k_focus() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("lib.rs");
    std::fs::write(
        &file,
        "pub fn greet(name: &str) -> String {\n    name.to_string()\n}\n",
    )
    .unwrap();

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();
    let parent_id = ed.active_buffer;

    // Open LSP hover popup with fenced Rust code + Markdown prose
    let hover_md = "```rust\npub fn greet(name: &str) -> String\n```\n---\n# Greeting\nReturns a `String` for **name**.\n";
    ed.open_lsp_hover_popup(hover_md.to_string(), Some("rust"));

    let popup = ed
        .cursor_popup
        .as_ref()
        .expect("expected LspHover cursor popup");
    assert_eq!(popup.kind, CursorPopupKind::LspHover);
    assert!(!popup.focused);
    let hover_buf_id = popup.buffer_id;

    // Verify syntax highlighting on both Rust fenced code and Markdown prose
    let highlights = &ed.buffers[&hover_buf_id].highlights;
    assert!(
        highlights.iter().any(|h| h.capture.starts_with("keyword")),
        "expected Tree-sitter keyword highlight in Rust hover block, got: {highlights:?}"
    );
    if ed.syntax_registry.is_parser_installed("rust") {
        assert!(
            highlights.iter().any(|h| h.capture.starts_with("function")),
            "expected Tree-sitter function highlight in Rust hover block, got: {highlights:?}"
        );
    }
    assert!(
        highlights.iter().any(|h| h.capture == "string"),
        "expected inline code highlight in Markdown prose, got: {highlights:?}"
    );

    // Render unfocused hover popup
    let mut surface = Surface::new(80, 20);
    ed.render(&mut surface);
    let row1: String = (0..80).map(|x| surface.cell_at(x, 1).unwrap().ch).collect();
    assert!(
        row1.contains("LSP Hover"),
        "expected LSP Hover popup anchored at row 1 below cursor, got: {row1}"
    );

    // Press `K` a second time -> enters (focuses) the hover buffer!
    ed.handle_key(KeyEvent::new(KeyCode::Char('K'), KeyModifiers::SHIFT))
        .await;
    assert!(ed.cursor_popup.as_ref().unwrap().focused);
    assert_eq!(ed.active_buffer, hover_buf_id);

    // Navigate inside the focused hover buffer using regular Vim motions (`j`, `w`, `G`)
    ed.handle_key(key('j')).await;
    ed.handle_key(key('w')).await;
    assert_eq!(ed.active_buffer, hover_buf_id);
    assert!(ed.cursor_popup.is_some());
    let (line, col) = ed
        .active()
        .cursor_line_col(ed.active().cursors.primary().head);
    assert_eq!(line, 1);
    assert!(
        col > 0,
        "expected `w` motion to advance cursor in hover buffer"
    );

    // Render while focused: underlying window still displays parent buffer, popup shows [focused]
    ed.render(&mut surface);
    assert_eq!(ed.windows.active_window().buffer, parent_id);
    let row1_focused: String = (0..80).map(|x| surface.cell_at(x, 1).unwrap().ch).collect();
    assert!(row1_focused.contains("[focused]"));

    // Press `q` to close focused hover buffer and return to parent buffer
    ed.handle_key(key('q')).await;
    assert!(ed.cursor_popup.is_none());
    assert_eq!(ed.active_buffer, parent_id);
    assert!(!ed.buffers.contains_key(&hover_buf_id));

    // Open hover again and move cursor with `l` -> unfocused hover disappears immediately
    ed.open_lsp_hover_popup(hover_md.to_string(), Some("rust"));
    assert!(ed.cursor_popup.is_some());
    ed.handle_key(key('l')).await;
    assert!(
        ed.cursor_popup.is_none(),
        "unfocused LSP hover should dismiss immediately on cursor move"
    );
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .1,
        1
    );
}

#[tokio::test]
async fn e2e_cmp_inline_completions_buffer_path_and_tab_confirm() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("assets")).unwrap();
    std::fs::write(root.join("assets/logo.svg"), "<svg/>").unwrap();
    let file = root.join("notes.txt");
    std::fs::write(&file, "let super_variable_name = 42;\n").unwrap();

    let mut ed = Editor::new(
        root.to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // 1. Open a new line and type `sup` -> auto-triggers `buffer` source completion
    send_keys(&mut ed, &[key('o'), key('s'), key('u'), key('p')]).await;
    assert_eq!(ed.mode, Mode::Insert);
    let cmp = ed
        .cmp
        .as_ref()
        .expect("expected inline cmp popup for `sup`");
    assert_eq!(cmp.items[0].label, "super_variable_name");
    assert_eq!(cmp.items[0].source, "buffer");

    // 2. Press `<Tab>` to confirm -> replaces `sup` with `super_variable_name`
    ed.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE))
        .await;
    assert!(ed.cmp.is_none());
    assert!(ed.active().text().contains("\nsuper_variable_name"));

    // 3. Type ` ./ass` -> auto-triggers `path` source with `assets/`
    send_keys(
        &mut ed,
        &[key(' '), key('.'), key('/'), key('a'), key('s'), key('s')],
    )
    .await;
    let cmp_dir = ed.cmp.as_ref().expect("expected path completion for ./ass");
    assert_eq!(cmp_dir.items[0].source, "path");
    assert_eq!(cmp_dir.items[0].label, "assets/");

    // Confirm `assets/` with `<Tab>` -> immediately re-triggers for contents inside `assets/`!
    ed.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE))
        .await;
    let cmp_inner = ed
        .cmp
        .as_ref()
        .expect("expected path completion inside assets/");
    assert_eq!(cmp_inner.items[0].label, "logo.svg");
    ed.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE))
        .await;
    assert!(
        ed.active()
            .text()
            .contains("super_variable_name ./assets/logo.svg")
    );
}

#[tokio::test]
async fn e2e_cmp_down_inserts_immediately_and_tab_inserts_first_completion() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("cmp_sel.txt");
    // Proximity puts `alpha_one` closest, then `alpha_two`
    std::fs::write(&file, "let alpha_two = 2;\nlet alpha_one = 1;\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    let find_cmp_corner = |ed: &mut Editor| -> (u16, u16, u16) {
        let mut surf = Surface::new(80, 20);
        let (_, cy) = ed.render(&mut surf).expect("cursor should be visible");
        for y in 0..20u16 {
            for x in 0..80u16 {
                if surf.cell_at(x, y).unwrap().ch == '╭' {
                    return (x, y, cy);
                }
            }
        }
        panic!("cmp rounded border top-left corner not found");
    };

    // Open line at end and type `al` -> popup opens below cursor with first item preselected
    send_keys(&mut ed, &[key('G'), key('o'), key('a'), key('l')]).await;
    assert_eq!(ed.mode, Mode::Insert);
    let (x_al, y_al, cy_al) = find_cmp_corner(&mut ed);
    assert_eq!(y_al, cy_al + 1, "cmp must open below cursor");

    // Type `p` -> `alp`: popup left anchor & row MUST NOT move as query grows
    send_keys(&mut ed, &[key('p')]).await;
    let (x_alp, y_alp, _) = find_cmp_corner(&mut ed);
    assert_eq!(
        (x_alp, y_alp),
        (x_al, y_al),
        "cmp left edge must stick where opened"
    );

    let cmp = ed.cmp.as_ref().expect("cmp popup should be visible");
    assert_eq!(cmp.selected, 0);
    assert!(!cmp.inserted);
    assert!(cmp.items.len() >= 2);
    let first = cmp.items[0].label.clone();
    let second = cmp.items[1].label.clone();
    assert_eq!(first, "alpha_one");
    assert_eq!(second, "alpha_two");
    assert!(ed.active().text().ends_with("\nalp\n") || ed.active().text().ends_with("\nalp"));

    // Press `<Down>` #1: moves from preselected item 0 to item 1 and inserts `alpha_two` right away,
    // while popup left anchor STILL sticks to the opening column
    ed.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE))
        .await;
    let (x_down, y_down, _) = find_cmp_corner(&mut ed);
    assert_eq!(
        (x_down, y_down),
        (x_al, y_al),
        "cmp left edge must not move on <Down>"
    );
    assert_eq!(ed.cmp.as_ref().map(|c| c.selected), Some(1));
    assert!(ed.cmp.as_ref().unwrap().inserted);
    assert!(
        ed.active().text().contains(&format!("\n{second}")),
        "first <Down> from preselected 0 must immediately insert item 1, got: {:?}",
        ed.active().text()
    );

    // Press `<Up>`: moves back to item 0 and replaces `alpha_two` with `alpha_one` right away
    ed.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE))
        .await;
    assert_eq!(ed.cmp.as_ref().map(|c| c.selected), Some(0));
    assert!(ed.active().text().contains(&format!("\n{first}")));

    // Press `<C-e>`: aborts and restores original `alp`
    ed.handle_key(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL))
        .await;
    assert!(ed.cmp.is_none());
    assert!(
        ed.active().text().ends_with("\nalp\n") || ed.active().text().ends_with("\nalp"),
        "<C-e> must restore original prefix, got: {:?}",
        ed.active().text()
    );

    // Re-trigger and press `<Tab>` with item 0 preselected -> inserts FIRST completion and closes popup
    ed.trigger_cmp(true).await;
    assert_eq!(ed.cmp.as_ref().map(|c| c.selected), Some(0));
    assert!(!ed.cmp.as_ref().unwrap().inserted);
    ed.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE))
        .await;
    assert!(ed.cmp.is_none());
    assert!(
        ed.active().text().contains(&format!("\n{first}")),
        "<Tab> must insert first completion, got: {:?}",
        ed.active().text()
    );

    // Type ` alp`, press `<Down>` once (moves 0 -> 1 and inserts `alpha_two`), then `<Tab>` -> confirms without duplicating
    send_keys(&mut ed, &[key(' '), key('a'), key('l'), key('p')]).await;
    ed.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE))
        .await;
    assert!(ed.cmp.is_none());
    assert!(
        ed.active().text().contains(&format!("\n{first} {second}")),
        "<Tab> after <Down> must confirm without duplicating, got: {:?}",
        ed.active().text()
    );
}

#[tokio::test]
async fn treesitter_picker_filters_catalog_and_renders_notifications() {
    let dir = tempfile::tempdir().unwrap();
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    ed.ts_catalog = Some(vec![
        ParserSpec {
            name: "json".into(),
            url: "https://github.com/tree-sitter/tree-sitter-json".into(),
            revision: Some("abc".into()),
            branch: None,
            location: None,
            generate: false,
        },
        ParserSpec {
            name: "rust".into(),
            url: "https://github.com/tree-sitter/tree-sitter-rust".into(),
            revision: Some("def".into()),
            branch: None,
            location: None,
            generate: false,
        },
        ParserSpec {
            name: "zig".into(),
            url: "https://github.com/tree-sitter-grammars/tree-sitter-zig".into(),
            revision: Some("ghi".into()),
            branch: None,
            location: None,
            generate: false,
        },
    ]);

    ed.execute_ex_command("treesitter").await;
    assert_eq!(
        ed.finder.as_ref().map(|f| f.kind),
        Some(PickerKind::TreeSitter)
    );
    assert_eq!(ed.finder.as_ref().unwrap().filtered.len(), 3);

    // Fuzzy filter down to "rust"
    send_keys(&mut ed, &[key('r'), key('u'), key('s'), key('t')]).await;
    let filtered = &ed.finder.as_ref().unwrap().filtered;
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].relative_path.as_deref(), Some("rust"));

    // Close picker and verify toast notification lifecycle & rendering
    ed.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
        .await;
    assert!(ed.finder.is_none());

    ed.upsert_notification(
        Some("ts:rust".into()),
        "Tree-sitter",
        "rust installed & parsed",
        NotificationLevel::Success,
        Some(std::time::Duration::from_secs(4)),
    );
    assert_eq!(ed.active_notification_toasts().len(), 1);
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
    assert!(rendered.contains("rust installed & parsed"));
}

#[tokio::test]
async fn spell_picker_config_dir_override_and_uninstall() {
    let dir = tempdir().unwrap();
    let dict_dir = tempdir().unwrap();

    // Install a mock dictionary into the overridden `dict_dir`.
    let en_dir = dict_dir.path().join("en_US");
    std::fs::create_dir_all(&en_dir).unwrap();
    std::fs::write(
        en_dir.join("cspell-ext.json"),
        r#"{
            "id": "en-us",
            "description": "American English",
            "dictionaryDefinitions": [{ "name": "en_us", "path": "./en.txt" }],
            "languageSettings": [{ "languageId": "*", "dictionaries": ["en_us"] }]
        }"#,
    )
    .unwrap();
    std::fs::write(en_dir.join("en.txt"), "hello\nworld\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.spell.dict_dir = Some(dict_dir.path().to_path_buf());

    // Verify config directory override & LSP server resolution.
    assert_eq!(
        cfg.spell.effective_install_dir().as_deref(),
        Some(dict_dir.path())
    );
    let resolved = cfg
        .spell
        .resolved_lsp_server(PathBuf::from("/usr/bin/vee"))
        .expect("vee-spell LSP should resolve when a dictionary is installed");
    assert_eq!(resolved.id, "vee-spell");
    assert!(resolved.args.contains(&"--spell-lsp".to_string()));
    assert!(
        resolved
            .args
            .contains(&dict_dir.path().to_string_lossy().into_owned())
    );

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.spell_catalog = Some(vec![
        DictSpec {
            name: "en_US".into(),
            description: Some("American English".into()),
        },
        DictSpec {
            name: "rust".into(),
            description: Some("Rust terms".into()),
        },
    ]);

    // `:spell` opens the Spell picker showing installed badge for `en_US`.
    ed.execute_ex_command("spell").await;
    assert_eq!(ed.finder.as_ref().map(|f| f.kind), Some(PickerKind::Spell));
    assert_eq!(ed.finder.as_ref().unwrap().filtered.len(), 2);
    let en_item = ed
        .finder
        .as_ref()
        .unwrap()
        .filtered
        .iter()
        .find(|i| i.relative_path.as_deref() == Some("en_US"))
        .unwrap();
    assert!(en_item.display.contains("[installed]"));

    // Close picker and test `:spell uninstall` (filtered to installed only).
    ed.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
        .await;
    ed.execute_ex_command("spell uninstall").await;
    assert_eq!(ed.finder.as_ref().map(|f| f.kind), Some(PickerKind::Spell));
    assert_eq!(ed.finder.as_ref().unwrap().filtered.len(), 1);
    assert_eq!(
        ed.finder.as_ref().unwrap().filtered[0]
            .relative_path
            .as_deref(),
        Some("en_US")
    );

    // Press Enter in uninstall mode -> uninstalls `en_US` from overridden `dict_dir`.
    ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        .await;
    assert!(ed.finder.is_none());
    assert!(!en_dir.exists(), "en_US directory should be removed");
    assert!(
        ed.config
            .spell
            .resolved_lsp_server(PathBuf::from("/usr/bin/vee"))
            .is_none(),
        "vee-spell LSP should not attach when no dictionaries are installed"
    );
}

#[tokio::test]
async fn e2e_multiple_concurrent_lsp_servers_merge_diagnostics_hover_cmp_and_goto_def() {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    async fn read_msg(
        reader: &mut BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>,
    ) -> Option<serde_json::Value> {
        let mut content_len = 0usize;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).await.ok()? == 0 {
                return None;
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                break;
            }
            if let Some(rest) = trimmed.strip_prefix("Content-Length:") {
                content_len = rest.trim().parse().ok()?;
            }
        }
        let mut body = vec![0u8; content_len];
        reader.read_exact(&mut body).await.ok()?;
        serde_json::from_slice(&body).ok()
    }

    async fn write_msg(
        writer: &mut tokio::io::WriteHalf<tokio::io::DuplexStream>,
        val: &serde_json::Value,
    ) {
        let s = val.to_string();
        let framed = format!("Content-Length: {}\r\n\r\n{}", s.len(), s);
        let _ = writer.write_all(framed.as_bytes()).await;
        let _ = writer.flush().await;
    }

    let dir = tempdir().unwrap();
    let file = dir.path().join("index.html");
    std::fs::write(&file, "<div>hello</div>\n<p>target</p>\n").unwrap();
    let file_uri = url::Url::from_file_path(&file).unwrap().to_string();

    let cfg = EditorConfig::from_toml_str(
        r#"
[editor]
enable_lsp = false

[lsp]
enabled = true

[[lsp.servers.html]]
name = "html-ls"
command = "vscode-html-language-server"
args = ["--stdio"]

[[lsp.servers.html]]
name = "emmet-ls"
command = "emmet-language-server"
args = ["--stdio"]
"#,
    )
    .unwrap();

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    let _buf_id = ed.open_path(&file).await.unwrap();
    assert_eq!(ed.active().language.as_deref(), Some("html"));

    let saved_a = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let saved_b = Arc::new(std::sync::atomic::AtomicBool::new(false));

    // Mock server A (`html-ls`): emits line-0 diagnostic, hover "HTML element", completion "div_a", def -> null
    let (a_client_io, a_server_io) = tokio::io::duplex(32768);
    let (ac_r, ac_w) = tokio::io::split(a_client_io);
    let (as_r, mut as_w) = tokio::io::split(a_server_io);
    let saved_a_bg = saved_a.clone();
    let uri_a = file_uri.clone();
    tokio::spawn(async move {
        let mut reader = BufReader::new(as_r);
        while let Some(msg) = read_msg(&mut reader).await {
            let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
            let id = msg.get("id").cloned();
            match method {
                "initialize" => {
                    write_msg(
                        &mut as_w,
                        &serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": { "capabilities": { "hoverProvider": true, "definitionProvider": true, "completionProvider": {} } }
                        }),
                    )
                    .await;
                }
                "textDocument/didOpen" => {
                    write_msg(
                        &mut as_w,
                        &serde_json::json!({
                            "jsonrpc": "2.0",
                            "method": "textDocument/publishDiagnostics",
                            "params": {
                                "uri": uri_a,
                                "diagnostics": [{
                                    "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 5 } },
                                    "severity": 1,
                                    "message": "html-ls error"
                                }]
                            }
                        }),
                    )
                    .await;
                }
                "textDocument/didSave" => {
                    saved_a_bg.store(true, std::sync::atomic::Ordering::SeqCst);
                    // Clear server A diagnostics on save; server B's diagnostic must survive!
                    write_msg(
                        &mut as_w,
                        &serde_json::json!({
                            "jsonrpc": "2.0",
                            "method": "textDocument/publishDiagnostics",
                            "params": { "uri": uri_a, "diagnostics": [] }
                        }),
                    )
                    .await;
                }
                "textDocument/hover" => {
                    write_msg(
                        &mut as_w,
                        &serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": { "contents": "HTML element" }
                        }),
                    )
                    .await;
                }
                "textDocument/definition" => {
                    write_msg(
                        &mut as_w,
                        &serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": null }),
                    )
                    .await;
                }
                "textDocument/completion" => {
                    write_msg(
                        &mut as_w,
                        &serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": [{ "label": "div_from_html_ls", "kind": 14 }]
                        }),
                    )
                    .await;
                }
                _ => {}
            }
        }
    });

    // Mock server B (`emmet-ls`): emits line-1 warning, hover "Emmet abbreviation", completion "div_b", def -> line 1 col 3
    let (b_client_io, b_server_io) = tokio::io::duplex(32768);
    let (bc_r, bc_w) = tokio::io::split(b_client_io);
    let (bs_r, mut bs_w) = tokio::io::split(b_server_io);
    let saved_b_bg = saved_b.clone();
    let uri_b = file_uri.clone();
    tokio::spawn(async move {
        let mut reader = BufReader::new(bs_r);
        while let Some(msg) = read_msg(&mut reader).await {
            let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
            let id = msg.get("id").cloned();
            match method {
                "initialize" => {
                    write_msg(
                        &mut bs_w,
                        &serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": { "capabilities": { "hoverProvider": true, "definitionProvider": true, "completionProvider": {} } }
                        }),
                    )
                    .await;
                }
                "textDocument/didOpen" => {
                    write_msg(
                        &mut bs_w,
                        &serde_json::json!({
                            "jsonrpc": "2.0",
                            "method": "textDocument/publishDiagnostics",
                            "params": {
                                "uri": uri_b,
                                "diagnostics": [{
                                    "range": { "start": { "line": 1, "character": 0 }, "end": { "line": 1, "character": 3 } },
                                    "severity": 2,
                                    "message": "emmet-ls warning"
                                }]
                            }
                        }),
                    )
                    .await;
                }
                "textDocument/didSave" => {
                    saved_b_bg.store(true, std::sync::atomic::Ordering::SeqCst);
                }
                "textDocument/hover" => {
                    write_msg(
                        &mut bs_w,
                        &serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": { "contents": "Emmet abbreviation" }
                        }),
                    )
                    .await;
                }
                "textDocument/definition" => {
                    write_msg(
                        &mut bs_w,
                        &serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "uri": uri_b,
                                "range": { "start": { "line": 1, "character": 3 }, "end": { "line": 1, "character": 9 } }
                            }
                        }),
                    )
                    .await;
                }
                "textDocument/completion" => {
                    write_msg(
                        &mut bs_w,
                        &serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": [{ "label": "div_from_emmet_ls", "kind": 15 }]
                        }),
                    )
                    .await;
                }
                _ => {}
            }
        }
    });

    let client_a = Arc::new(LspClient::from_streams_named(
        "html-ls",
        "html",
        ac_w,
        ac_r,
        ed.lsp_events_tx.clone(),
    ));
    let client_b = Arc::new(LspClient::from_streams_named(
        "emmet-ls",
        "html",
        bc_w,
        bc_r,
        ed.lsp_events_tx.clone(),
    ));
    client_a.initialize(dir.path()).await.unwrap();
    client_b.initialize(dir.path()).await.unwrap();

    let _ = ed.lsp_events_tx.send(LspEvent::ClientReady {
        server: "html-ls".into(),
        root_dir: dir.path().to_path_buf(),
        language: "html".into(),
        client: client_a,
    });
    let _ = ed.lsp_events_tx.send(LspEvent::ClientReady {
        server: "emmet-ls".into(),
        root_dir: dir.path().to_path_buf(),
        language: "html".into(),
        client: client_b,
    });

    // 1. Both servers receive didOpen and publish diagnostics that merge cleanly
    for _ in 0..40 {
        ed.poll_lsp_events();
        if ed.active().diagnostics.len() == 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    assert_eq!(ed.active().diagnostics.len(), 2);
    assert_eq!(ed.active().diagnostics[0].message, "html-ls error");
    assert_eq!(ed.active().diagnostics[1].message, "emmet-ls warning");

    // 2. `:lsp info` lists both active servers
    ed.execute_ex_command("lsp info").await;
    assert!(ed.status_message.contains("html-ls"));
    assert!(ed.status_message.contains("emmet-ls"));

    // 3. Hover combines responses from BOTH servers
    ed.lsp_hover().await;
    for _ in 0..40 {
        ed.poll_lsp_events();
        if ed.cursor_popup.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    let popup_buf_id = ed.cursor_popup.as_ref().expect("hover popup").buffer_id;
    let hover_text = ed.buffers[&popup_buf_id].text();
    assert!(hover_text.contains("HTML element"), "got: {hover_text}");
    assert!(
        hover_text.contains("Emmet abbreviation"),
        "got: {hover_text}"
    );
    ed.dismiss_cursor_popup();

    // 4. Completions merge items from BOTH servers
    ed.mode = Mode::Insert;
    ed.trigger_cmp(true).await;
    for _ in 0..40 {
        ed.poll_lsp_events();
        if ed.cmp_lsp_pending.is_none() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    let labels: Vec<String> = ed
        .cmp
        .as_ref()
        .map(|c| c.items.iter().map(|i| i.label.clone()).collect())
        .unwrap_or_default();
    assert!(labels.iter().any(|l| l == "div_from_html_ls"), "{labels:?}");
    assert!(
        labels.iter().any(|l| l == "div_from_emmet_ls"),
        "{labels:?}"
    );
    ed.mode = Mode::Normal;
    ed.cmp = None;

    // 5. Goto-definition falls through server A (null) and jumps using server B -> line 1 col 3
    ed.lsp_goto_definition().await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (1, 3)
    );

    // 6. Save broadcasts didSave to BOTH servers; server A clears its diagnostics while
    //    server B's diagnostic remains intact!
    ed.execute_ex_command("w").await;
    for _ in 0..40 {
        ed.poll_lsp_events();
        if saved_a.load(std::sync::atomic::Ordering::SeqCst)
            && saved_b.load(std::sync::atomic::Ordering::SeqCst)
            && ed.active().diagnostics.len() == 1
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    assert!(saved_a.load(std::sync::atomic::Ordering::SeqCst));
    assert!(saved_b.load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!(ed.active().diagnostics.len(), 1);
    assert_eq!(ed.active().diagnostics[0].message, "emmet-ls warning");
}

#[tokio::test]
async fn treesitter_textobjects_select_move_and_swap() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.rs");
    let src = "fn alpha(first: i32, second: i32) -> i32 {\n    let x = first + second;\n    x\n}\n\nfn beta() {\n    println!(\"hi\");\n}\n";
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

    // Only assert Tree-sitter AST operations when the Rust parser is installed locally
    if !ed.syntax_states.contains_key(&ed.active_buffer) {
        return;
    }

    // 1. ]f jumps to next function start (`fn beta`), [f jumps back to `fn alpha`
    ed.active_mut().cursors = CursorSet::single(Cursor::point(0));
    send_keys(&mut ed, &[key(']'), key('f')]).await;
    let beta_pos = src.find("fn beta").unwrap();
    assert_eq!(ed.active().cursors.primary().head, beta_pos);
    send_keys(&mut ed, &[key('['), key('f')]).await;
    assert_eq!(ed.active().cursors.primary().head, 0);

    // 2. ]F jumps to end of `fn alpha`
    send_keys(&mut ed, &[key(']'), key('F')]).await;
    let alpha_end = src.find("}\n\nfn beta").unwrap();
    assert_eq!(ed.active().cursors.primary().head, alpha_end);

    // 3. <leader>Sa swaps `first: i32` and `second: i32`
    let first_pos = src.find("first: i32").unwrap();
    ed.active_mut().cursors = CursorSet::single(Cursor::point(first_pos));
    send_keys(&mut ed, &[key(' '), key('S'), key('a')]).await;
    assert!(
        ed.active()
            .text()
            .starts_with("fn alpha(second: i32, first: i32)"),
        "expected swapped parameters, got: {}",
        ed.active().text()
    );
    // Undo swap
    send_keys(&mut ed, &[key('u')]).await;

    // 4. `dif` deletes inside function body of `alpha`
    let body_pos = ed.active().text().find("let x").unwrap();
    ed.active_mut().cursors = CursorSet::single(Cursor::point(body_pos));
    send_keys(&mut ed, &[key('d'), key('i'), key('f')]).await;
    assert!(
        ed.active()
            .text()
            .starts_with("fn alpha(first: i32, second: i32) -> i32 {}"),
        "expected empty function body after dif, got: {}",
        ed.active().text()
    );

    // 5. `daf` deletes around function `beta`
    let beta_now = ed.active().text().find("fn beta").unwrap();
    ed.active_mut().cursors = CursorSet::single(Cursor::point(beta_now));
    send_keys(&mut ed, &[key('d'), key('a'), key('f')]).await;
    assert!(
        !ed.active().text().contains("fn beta"),
        "expected fn beta deleted after daf, got: {}",
        ed.active().text()
    );
}

#[tokio::test]
async fn spell_z_equal_triggers_suggestions_for_correct_and_misspelled_words() {
    let dir = tempfile::tempdir().unwrap();
    let dict_dir = dir.path().join("dicts");
    let en_dir = dict_dir.join("en_US");
    std::fs::create_dir_all(&en_dir).unwrap();
    std::fs::write(en_dir.join("en.txt"), "hello\ncello\nhells\nworld\n").unwrap();

    let path = dir.path().join("notes.txt");
    std::fs::write(&path, "hello wrold\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.spell.dict_dir = Some(dict_dir);
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&path).await.unwrap();

    // 1. Cursor is on correctly spelled word "hello" -> `z=` must open suggestions menu
    //    (and must NOT toggle folds!).
    send_keys(&mut ed, &[key('z'), key('=')]).await;
    assert!(ed.active().folded_ranges.is_empty());
    let menu = ed
        .code_action_menu
        .as_ref()
        .expect("z= should open spell suggestion menu even for a correctly spelled word");
    assert!(
        menu.items.iter().any(|(_, it)| it.title.contains("cello")),
        "expected 'cello' suggestion for 'hello', got: {:?}",
        menu.items
            .iter()
            .map(|(_, it)| &it.title)
            .collect::<Vec<_>>()
    );
    assert!(
        !menu
            .items
            .iter()
            .any(|(_, it)| it.title.contains("Add \"hello\"")),
        "correctly spelled word should not offer Add-to-dictionary"
    );
    // Apply suggestion '1' ("cello") via digit shortcut.
    send_keys(&mut ed, &[key('1')]).await;
    assert!(ed.code_action_menu.is_none());
    assert_eq!(ed.active().text(), "cello wrold\n");

    // 2. Move cursor onto misspelled word "wrold" -> `z=` opens menu with "world" + Add actions.
    send_keys(&mut ed, &[key('w'), key('z'), key('=')]).await;
    let menu2 = ed
        .code_action_menu
        .as_ref()
        .expect("z= should open spell suggestion menu for misspelled word");
    assert!(
        menu2.items.iter().any(|(_, it)| it.title.contains("world")),
        "expected 'world' suggestion for 'wrold'"
    );
    assert!(
        menu2
            .items
            .iter()
            .any(|(_, it)| it.title.contains("Add \"wrold\" to user dictionary"))
    );
    // Pick the first suggestion ("world").
    send_keys(&mut ed, &[key('1')]).await;
    assert_eq!(ed.active().text(), "cello world\n");

    // 3. Unnamed `:new` buffer (no file path) still supports `z=` replacement!
    ed.execute_ex_command("new").await;
    let buf_id = ed.active_buffer;
    ed.buffers.get_mut(&buf_id).unwrap().rope = ropey::Rope::from_str("hello\n");
    send_keys(&mut ed, &[key('z'), key('=')]).await;
    assert!(ed.code_action_menu.is_some());
    send_keys(&mut ed, &[key('1')]).await;
    assert_eq!(ed.active().text(), "cello\n");

    // 4. Visual mode selection with `z=` works and returns to Normal mode.
    ed.buffers.get_mut(&buf_id).unwrap().rope = ropey::Rope::from_str("wrold\n");
    ed.active_mut().cursors = vee_core::CursorSet::single(vee_core::Cursor::point(0));
    send_keys(&mut ed, &[key('v'), key('e'), key('z'), key('=')]).await;
    assert_eq!(ed.mode, Mode::Normal);
    assert!(ed.code_action_menu.is_some());
    send_keys(&mut ed, &[key('1')]).await;
    assert_eq!(ed.active().text(), "world\n");
}

#[tokio::test]
async fn spell_z_equal_local_add_words_dictionary_action_writes_custom_dict() {
    let dir = tempfile::tempdir().unwrap();
    let dict_dir = dir.path().join("dicts");
    let en_dir = dict_dir.join("en_US");
    std::fs::create_dir_all(&en_dir).unwrap();
    std::fs::write(en_dir.join("en.txt"), "hello\nworld\n").unwrap();

    let proj_dict = dir.path().join(".cspell/project-words.txt");
    std::fs::write(
        dir.path().join(".cspell.yaml"),
        r#"version: "0.2"
dictionaries:
  - project-words
dictionaryDefinitions:
  - name: project-words
    path: ./.cspell/project-words.txt
    addWords: true
"#,
    )
    .unwrap();

    let path = dir.path().join("notes.txt");
    std::fs::write(&path, "quuxterm\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.spell.dict_dir = Some(dict_dir);
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&path).await.unwrap();

    send_keys(&mut ed, &[key('z'), key('=')]).await;
    let menu = ed
        .code_action_menu
        .as_ref()
        .expect("z= should open menu with addWords: true dictionary action");
    let add_idx = menu
        .items
        .iter()
        .position(|(_, it)| it.title == "Add \"quuxterm\" to dictionary \"project-words\"")
        .expect("expected Add to dictionary 'project-words' action");
    assert!(
        menu.items
            .iter()
            .any(|(_, it)| it.title == "Add \"quuxterm\" to project .cspell.yaml")
    );

    let digit = char::from(b'1' + (add_idx as u8));
    send_keys(&mut ed, &[key(digit)]).await;
    assert!(ed.code_action_menu.is_none());
    assert_eq!(std::fs::read_to_string(&proj_dict).unwrap(), "quuxterm\n");

    // Re-running `z=` on `quuxterm` should no longer treat it as unknown (in-memory updated).
    send_keys(&mut ed, &[key('z'), key('=')]).await;
    if let Some(menu_after) = &ed.code_action_menu {
        assert!(
            !menu_after
                .items
                .iter()
                .any(|(_, it)| it.title.contains("Add \"quuxterm\""))
        );
    }
}

#[tokio::test]
async fn spell_z_equal_respects_cspell_config_js_as_readonly_and_loads_words() {
    let dir = tempfile::tempdir().unwrap();
    let dict_dir = dir.path().join("dicts");
    let en_dir = dict_dir.join("en_US");
    std::fs::create_dir_all(&en_dir).unwrap();
    std::fs::write(en_dir.join("en.txt"), "hello\nworld\n").unwrap();

    let proj_dict = dir.path().join(".cspell/project-words.txt");
    std::fs::write(
        dir.path().join("cspell.config.js"),
        r#"module.exports = {
  version: '0.2',
  words: ['allowedfromjs'],
  dictionaries: ['project-words'],
  dictionaryDefinitions: [
    { name: 'project-words', path: './.cspell/project-words.txt', addWords: true },
  ],
};
"#,
    )
    .unwrap();

    let path = dir.path().join("notes.txt");
    std::fs::write(&path, "allowedfromjs quuxjsword\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.spell.dict_dir = Some(dict_dir);
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&path).await.unwrap();

    // `allowedfromjs` is accepted from `cspell.config.js`: `z=` offers no "Add" actions.
    send_keys(&mut ed, &[key('z'), key('=')]).await;
    if let Some(menu) = &ed.code_action_menu {
        assert!(
            !menu
                .items
                .iter()
                .any(|(_, it)| it.title.contains("Add \"allowedfromjs\"")),
            "word from cspell.config.js must be recognized as valid: {:?}",
            menu.items.iter().map(|(_, i)| &i.title).collect::<Vec<_>>()
        );
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    }

    // Move to `quuxjsword` -> `z=` offers `project-words` + user dict, NOT `cspell.config.js`.
    send_keys(&mut ed, &[key('w'), key('z'), key('=')]).await;
    let menu = ed
        .code_action_menu
        .as_ref()
        .expect("z= should open menu for unknown word");
    let titles: Vec<&str> = menu.items.iter().map(|(_, it)| it.title.as_str()).collect();
    assert!(
        titles.contains(&"Add \"quuxjsword\" to dictionary \"project-words\""),
        "expected addWords dict from cspell.config.js, got: {titles:?}"
    );
    assert!(
        !titles.iter().any(|t| t.contains("cspell.config.js")),
        "must not offer rewriting cspell.config.js, got: {titles:?}"
    );

    let add_idx = titles
        .iter()
        .position(|t| *t == "Add \"quuxjsword\" to dictionary \"project-words\"")
        .unwrap();
    let digit = char::from(b'1' + (add_idx as u8));
    send_keys(&mut ed, &[key(digit)]).await;
    assert_eq!(std::fs::read_to_string(&proj_dict).unwrap(), "quuxjsword\n");
}

#[tokio::test]
async fn folds_preserve_treesitter_highlights_and_smooth_vertical_scrolling() {
    let dir = tempfile::tempdir().unwrap();
    let rs_path = dir.path().join("folded.rs");
    let mut src = String::new();
    src.push_str("fn top() {}\n"); // line 0
    src.push_str("fn big_fold() {\n"); // line 1
    for i in 0..60 {
        src.push_str(&format!("    let hidden_{i} = {i};\n")); // lines 2..=61
    }
    src.push_str("}\n"); // line 62
    for i in 0..30 {
        src.push_str(&format!("fn after_{i}() -> usize {{ {i} }}\n")); // lines 63..=92
    }
    std::fs::write(&rs_path, &src).unwrap();

    for wrap in [false, true] {
        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        cfg.wrap = wrap;
        cfg.scrolloff = 2;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&rs_path).await.unwrap();
        let mut surface = vee_ui::Surface::new(80, 22); // text_h = 20

        // Fold `big_fold` (lines 1..=62)
        ed.active_mut().add_fold(1, 62);
        ed.render(&mut surface);

        // 1. Treesitter highlights must extend past the closed fold onto visible lines 63..=75.
        if ed.syntax_states.contains_key(&ed.active_buffer) {
            let line63_start = ed.active().rope.line_to_byte(63);
            assert!(
                ed.active()
                    .highlights
                    .iter()
                    .any(|s| s.start_byte >= line63_start),
                "wrap={wrap}: expected treesitter highlights on visible lines after closed fold"
            );
        }

        // 2. Stepping `j` across the fold (0 -> 1 -> 63 -> 64) and `k` back (64 -> 63 -> 1 -> 0)
        // must NEVER jump scroll_line away from 0 or land inside hidden lines 2..=62.
        assert_eq!(ed.active().scroll_line, 0);
        send_keys(&mut ed, &[key('j')]).await; // line 1 (fold header)
        ed.render(&mut surface);
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head)
                .0,
            1
        );
        assert_eq!(ed.active().scroll_line, 0);

        send_keys(&mut ed, &[key('j')]).await; // line 63 (first visible line after fold)
        ed.render(&mut surface);
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head)
                .0,
            63
        );
        assert_eq!(
            ed.active().scroll_line,
            0,
            "wrap={wrap}: crossing fold with j must not jump scroll_line"
        );

        send_keys(&mut ed, &[key('k')]).await; // back to fold header (line 1)
        ed.render(&mut surface);
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head)
                .0,
            1
        );
        assert_eq!(
            ed.active().scroll_line,
            0,
            "wrap={wrap}: crossing fold back with k must not jump scroll_line"
        );

        // 3. `alt+d` / `alt+u` (`half_page_scroll`) with centering enabled & disabled
        // must step by visible lines, never land inside hidden fold, and never set scroll_line hidden.
        for center in [true, false] {
            ed.config.center_on_half_page_scroll = center;
            ed.active_mut().scroll_line = 0;
            ed.active_mut().cursors = vee_core::CursorSet::single(vee_core::Cursor::point(0));
            ed.render(&mut surface);

            // half = 20 / 2 = 10 visible lines from line 0:
            // visible lines: 0, 1, 63, 64, 65, 66, 67, 68, 69, 70, 71 -> line 71
            ed.handle_key(crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Char('d'),
                crossterm::event::KeyModifiers::ALT,
            ))
            .await;
            ed.render(&mut surface);
            let after_down = ed
                .active()
                .cursor_line_col(ed.active().cursors.primary().head)
                .0;
            assert_eq!(
                after_down, 71,
                "wrap={wrap} center={center}: alt+d should move 10 visible lines past fold"
            );
            assert!(
                !ed.active().is_line_hidden_by_fold(ed.active().scroll_line),
                "wrap={wrap} center={center}: scroll_line must never be hidden inside a fold"
            );

            // `alt+u` back 10 visible lines returns cleanly to line 0
            ed.handle_key(crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Char('u'),
                crossterm::event::KeyModifiers::ALT,
            ))
            .await;
            ed.render(&mut surface);
            let after_up = ed
                .active()
                .cursor_line_col(ed.active().cursors.primary().head)
                .0;
            assert_eq!(
                after_up, 0,
                "wrap={wrap} center={center}: alt+u should move 10 visible lines back to 0"
            );
            assert_eq!(ed.active().scroll_line, 0);
        }
    }
}

#[tokio::test]
async fn fold_actions_treat_closed_fold_as_single_line() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fold_ops.rs");
    let src = "line0\nfn block() {\n    body1();\n    body2();\n}\nafter\n";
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
    // Fold lines 1..=4 (`fn block() {` .. `}`)
    ed.active_mut().add_fold(1, 4);

    // Move to fold header (line 1)
    send_keys(&mut ed, &[key('j')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        1
    );

    // 1. `o` inserts below the fold (line 5), NOT inside the fold, and keeps fold (1, 4) intact.
    send_keys(
        &mut ed,
        &[
            key('o'),
            key('n'),
            key('e'),
            key('w'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(
        ed.active().text(),
        "line0\nfn block() {\n    body1();\n    body2();\n}\nnew\nafter\n"
    );
    assert_eq!(ed.active().folded_ranges, vec![(1, 4)]);
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        5
    );

    // 2. Move back to fold header (line 1) and press `O`: inserts above fold and shifts fold to (2, 5).
    send_keys(&mut ed, &[key('k')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        1
    );
    send_keys(
        &mut ed,
        &[
            key('O'),
            key('t'),
            key('o'),
            key('p'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(
        ed.active().text(),
        "line0\ntop\nfn block() {\n    body1();\n    body2();\n}\nnew\nafter\n"
    );
    assert_eq!(ed.active().folded_ranges, vec![(2, 5)]);

    // 3. Move to fold header (line 2), `yy` yanks entire folded block (lines 2..=5), `p` pastes below fold!
    send_keys(&mut ed, &[key('j'), key('y'), key('y'), key('p')]).await;
    assert_eq!(
        ed.active().text(),
        "line0\ntop\nfn block() {\n    body1();\n    body2();\n}\nfn block() {\n    body1();\n    body2();\n}\nnew\nafter\n"
    );
    assert_eq!(ed.active().folded_ranges, vec![(2, 5)]);

    // 4. Move back to fold header (line 2), `dd` deletes entire folded block and removes fold!
    let pos2 = ed.active().rope.line_to_char(2);
    ed.active_mut().cursors = vee_core::CursorSet::single(vee_core::Cursor::point(pos2));
    send_keys(&mut ed, &[key('d'), key('d')]).await;
    assert_eq!(
        ed.active().text(),
        "line0\ntop\nfn block() {\n    body1();\n    body2();\n}\nnew\nafter\n"
    );
    assert!(ed.active().folded_ranges.is_empty());

    // 5. Re-fold (2, 5), test `]space` inserts blank line below fold without opening it.
    ed.active_mut().add_fold(2, 5);
    let pos2 = ed.active().rope.line_to_char(2);
    ed.active_mut().cursors = vee_core::CursorSet::single(vee_core::Cursor::point(pos2));
    ed.insert_blank_lines(true);
    assert_eq!(
        ed.active().text(),
        "line0\ntop\nfn block() {\n    body1();\n    body2();\n}\n\nnew\nafter\n"
    );
    assert_eq!(ed.active().folded_ranges, vec![(2, 5)]);
}

#[tokio::test]
async fn toggle_all_folds_closes_and_opens_all_folds() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("toggle_all_folds.rs");
    let src = "fn one() {\n    a();\n}\n\nfn two() {\n    b();\n}\n";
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
    assert!(ed.active().folded_ranges.is_empty());

    // `zA` closes all top-level folds when none are closed.
    send_keys(&mut ed, &[key('z'), key('A')]).await;
    assert_eq!(ed.active().folded_ranges.len(), 2);

    // `zA` again opens all folds.
    send_keys(&mut ed, &[key('z'), key('A')]).await;
    assert!(ed.active().folded_ranges.is_empty());

    // `zi` also toggles all folds closed, and if only one fold is closed, opens all.
    send_keys(&mut ed, &[key('z'), key('i')]).await;
    assert_eq!(ed.active().folded_ranges.len(), 2);
    ed.active_mut().unfold_line(0);
    assert_eq!(ed.active().folded_ranges.len(), 1);
    send_keys(&mut ed, &[key('z'), key('i')]).await;
    assert!(ed.active().folded_ranges.is_empty());
}

#[tokio::test]
async fn dotenv_files_are_treated_as_sh_with_identical_highlighting() {
    let dir = tempfile::tempdir().unwrap();
    let sample = "# Config\nAPP_ENV=production\nAPI_URL=\"https://example.com/$APP_ENV\"\n";
    let env_path = dir.path().join(".env");
    let env_local_path = dir.path().join(".env.local");
    let named_env_path = dir.path().join("prod.env");
    let sh_path = dir.path().join("script.sh");
    for p in [&env_path, &env_local_path, &named_env_path, &sh_path] {
        std::fs::write(p, sample).unwrap();
    }

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );

    ed.open_path(&sh_path).await.unwrap();
    let sh_lang = ed.active().language.clone();
    let sh_highlights = ed.active().highlights.clone();
    assert_eq!(sh_lang.as_deref(), Some("bash"));

    for p in [&env_path, &env_local_path, &named_env_path] {
        ed.open_path(p).await.unwrap();
        assert_eq!(
            ed.active().language,
            sh_lang,
            "{} should match .sh language",
            p.display()
        );
        assert_eq!(
            ed.active().highlights,
            sh_highlights,
            "{} should receive identical highlights to .sh",
            p.display()
        );
        assert_eq!(
            crate::features::lsp::lsp_language_id(ed.active().language.as_deref(), p),
            "shellscript"
        );
    }

    // Comment toggling (`gcc`) on `.env` uses `#` just like `.sh`.
    ed.open_path(&env_path).await.unwrap();
    send_keys(&mut ed, &[key('j'), key('g'), key('c'), key('c')]).await;
    assert_eq!(
        ed.active().text(),
        "# Config\n# APP_ENV=production\nAPI_URL=\"https://example.com/$APP_ENV\"\n"
    );

    // Explicit `:set ft=env` and `:set ft=dotenv` normalize to `"bash"`.
    ed.execute_ex_command("set ft=env").await;
    assert_eq!(ed.active().language.as_deref(), Some("bash"));
    ed.execute_ex_command("set ft=dotenv").await;
    assert_eq!(ed.active().language.as_deref(), Some("bash"));
}
