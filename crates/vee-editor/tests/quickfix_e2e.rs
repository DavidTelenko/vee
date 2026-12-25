use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use tempfile::tempdir;
use vee_core::BufferKind;
use vee_editor::config::keymap::KeysConfig;
use vee_editor::config::{EditorConfig, LanguagesConfig};
use vee_editor::editor::Editor;
use vee_editor::features::quickfix::QuickfixEntry;
use vee_finder::{PickerItem, PickerKind};
use vee_ui::Surface;

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn ctrl(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
}

fn alt(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::ALT)
}

fn make_editor(root: &std::path::Path, keys_toml: Option<&str>) -> Editor {
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.theme = "gruvbox".to_string();
    if let Some(raw) = keys_toml {
        cfg.keys = toml::from_str::<KeysConfig>(raw).unwrap();
    }
    Editor::new(root.to_path_buf(), cfg, LanguagesConfig::default(), false)
}

fn row_string(surface: &Surface, y: u16) -> String {
    (0..surface.width)
        .map(|x| surface.cell_at(x, y).unwrap().ch)
        .collect::<String>()
}

#[tokio::test]
async fn quickfix_renders_quicker_nvim_layout_and_colors() {
    let dir = tempdir().unwrap();
    let long_file = dir.path().join("xx/lua/plugins/core/conform.lua");
    let short_file = dir.path().join("lazy-lock.json");
    std::fs::create_dir_all(long_file.parent().unwrap()).unwrap();
    std::fs::write(
        &long_file,
        "local js_ts_formatters = h.first {\n  'prettierd',\n}\n",
    )
    .unwrap();
    std::fs::write(&short_file, "{\"branch\": \"main\"}\n").unwrap();

    let mut ed = make_editor(dir.path(), None);
    ed.set_quickfix_entries(vec![
        QuickfixEntry {
            id: 0,
            path: Some(long_file.clone()),
            buffer_id: None,
            line: 17, // displayed as 18
            col: None,
            text: "local js_ts_formatters = h.first {".into(),
            trimmed_prefix: String::new(),
            display_path: String::new(),
            severity: None,
            valid: true,
            immutable: false,
        },
        QuickfixEntry {
            id: 0,
            path: Some(short_file.clone()),
            buffer_id: None,
            line: 166, // displayed as 167 (3 digits -> lnum_col_width = 3)
            col: None,
            text: "\"branch\": \"main\"".into(),
            trimmed_prefix: String::new(),
            display_path: String::new(),
            severity: None,
            valid: true,
            immutable: false,
        },
    ]);
    ed.open_quickfix();
    assert!(matches!(ed.active().kind, BufferKind::Quickfix));

    let mut surface = Surface::new(120, 24);
    let cursor_pos = ed.render(&mut surface);

    // Find the first row of the quickfix bottom split (contains `┃ 18┃`)
    let mut qf_row0 = None;
    for y in 0..surface.height {
        let s = row_string(&surface, y);
        if s.contains("┃ 18┃local js_ts_formatters") {
            qf_row0 = Some(y);
            break;
        }
    }
    let y0 = qf_row0.expect("quickfix row 0 with `┃ 18┃local js_ts_formatters` must render");
    let r0 = row_string(&surface, y0);
    let r1 = row_string(&surface, y0 + 1);

    // Verify exact quicker.nvim column structure & concealed /001 prefix
    assert!(
        !r0.contains("/001"),
        "concealed ID prefix must not be visible: {r0}"
    );
    assert!(
        r0.starts_with(" 1 ..lua/plugins/core/conform.lua ┃ 18┃local js_ts_formatters"),
        "row 0 mismatch: {r0}"
    );
    assert!(
        r1.starts_with(" 2 lazy-lock.json                 ┃167┃\"branch\": \"main\""),
        "row 1 mismatch: {r1}"
    );

    // Verify colors match the Gruvbox screenshot:
    // - Row 0 filename (active line): bright_purple (#d3869b) bold
    // - Row 1 filename (inactive line): bright_yellow (#fabd2f) bold
    // - Vertical borders ┃: bright_orange (#fe8019)
    // - Source line numbers: dark4 (#7c6f64)
    let fn_x = 3u16; // after " 1 "
    assert_eq!(
        surface.cell_at(fn_x, y0).unwrap().style,
        ed.theme.quickfix_filename_active
    );
    assert_eq!(
        surface.cell_at(fn_x, y0 + 1).unwrap().style,
        ed.theme.quickfix_filename
    );

    let left_bar_x = r0.chars().position(|c| c == '┃').unwrap() as u16;
    assert_eq!(
        surface.cell_at(left_bar_x, y0).unwrap().style,
        ed.theme.quickfix_border
    );
    assert_eq!(
        surface.cell_at(left_bar_x + 1, y0).unwrap().style,
        ed.theme.quickfix_linenr
    );
    assert_eq!(
        surface.cell_at(left_bar_x + 4, y0).unwrap().style,
        ed.theme.quickfix_border
    );

    // Primary cursor must sit immediately after the right border on 'l' of `local`
    let (cx, cy) = cursor_pos.expect("cursor must be visible");
    assert_eq!(cy, y0);
    assert_eq!(cx, left_bar_x + 5);
}

#[tokio::test]
async fn quickfix_navigation_toggle_and_ex_commands() {
    let dir = tempdir().unwrap();
    let f1 = dir.path().join("a.rs");
    let f2 = dir.path().join("b.rs");
    std::fs::write(&f1, "line1\nline2\nline3\n").unwrap();
    std::fs::write(&f2, "alpha\nbeta\ngamma\n").unwrap();

    let mut ed = make_editor(dir.path(), None);
    ed.set_quickfix_entries(vec![
        QuickfixEntry {
            id: 0,
            path: Some(f1.clone()),
            buffer_id: None,
            line: 1,
            col: Some(2),
            text: "line2".into(),
            trimmed_prefix: String::new(),
            display_path: String::new(),
            severity: None,
            valid: true,
            immutable: false,
        },
        QuickfixEntry {
            id: 0,
            path: Some(f2.clone()),
            buffer_id: None,
            line: 2,
            col: Some(1),
            text: "gamma".into(),
            trimmed_prefix: String::new(),
            display_path: String::new(),
            severity: None,
            valid: true,
            immutable: false,
        },
    ]);

    // `<leader>q` opens quickfix split; `<leader>q` again closes it
    ed.handle_key(key(KeyCode::Char(' '))).await;
    ed.handle_key(key(KeyCode::Char('q'))).await;
    assert!(matches!(ed.active().kind, BufferKind::Quickfix));
    assert_eq!(ed.windows.window_count(), 2);

    ed.handle_key(key(KeyCode::Char(' '))).await;
    ed.handle_key(key(KeyCode::Char('q'))).await;
    assert!(!matches!(ed.active().kind, BufferKind::Quickfix));
    assert_eq!(ed.windows.window_count(), 1);

    // `]q` advances from index 0 -> 1 (`b.rs` line 2 col 1)
    ed.handle_key(key(KeyCode::Char(']'))).await;
    ed.handle_key(key(KeyCode::Char('q'))).await;
    assert_eq!(ed.active().kind.file_path(), Some(f2.as_path()));
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (2, 1)
    );

    // `[q` steps back from index 1 -> 0 (`a.rs` line 1 col 2)
    ed.handle_key(key(KeyCode::Char('['))).await;
    ed.handle_key(key(KeyCode::Char('q'))).await;
    assert_eq!(ed.active().kind.file_path(), Some(f1.as_path()));
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (1, 2)
    );

    // `:quickfix next` and `:quickfix prev` Ex commands work identically
    ed.execute_ex_command("quickfix next").await;
    assert_eq!(ed.active().kind.file_path(), Some(f2.as_path()));
    ed.execute_ex_command("quickfix prev").await;
    assert_eq!(ed.active().kind.file_path(), Some(f1.as_path()));

    // Inside quickfix buffer: `j` + `<CR>` jumps to second entry; `q` closes split
    ed.open_quickfix();
    ed.handle_key(key(KeyCode::Char('j'))).await;
    ed.handle_key(key(KeyCode::Enter)).await;
    assert_eq!(ed.active().kind.file_path(), Some(f2.as_path()));
    assert_eq!(ed.windows.window_count(), 2);

    ed.open_quickfix();
    ed.handle_key(key(KeyCode::Char('q'))).await;
    assert_eq!(ed.windows.window_count(), 1);
}

#[tokio::test]
async fn finder_ctrl_q_sends_all_entries_and_is_configurable() {
    let dir = tempdir().unwrap();
    let f1 = dir.path().join("one.rs");
    let f2 = dir.path().join("two.rs");
    std::fs::write(&f1, "fn one() {}\n").unwrap();
    std::fs::write(&f2, "fn two() {}\n").unwrap();

    let mut ed = make_editor(dir.path(), None);
    ed.open_finder(PickerKind::LiveGrep);
    if let Some(sess) = &mut ed.finder {
        sess.filtered = vec![
            PickerItem {
                display: "one.rs:1: fn one() {}".into(),
                path: Some(f1.clone()),
                relative_path: Some("one.rs".into()),
                line: Some(0),
                col: Some(3),
                line_content: Some("fn one() {}".into()),
                match_ranges: vec![],
                buffer_id: None,
                preview_override: None,
                git_status: None,
                frecency: None,
                is_binary: false,
            },
            PickerItem {
                display: "two.rs:1: fn two() {}".into(),
                path: Some(f2.clone()),
                relative_path: Some("two.rs".into()),
                line: Some(0),
                col: Some(3),
                line_content: Some("fn two() {}".into()),
                match_ranges: vec![],
                buffer_id: None,
                preview_override: None,
                git_status: None,
                frecency: None,
                is_binary: false,
            },
        ];
    }

    // Default `<C-q>` sends all filtered entries into quickfix
    ed.handle_key(ctrl('q')).await;
    assert!(ed.finder.is_none());
    assert_eq!(ed.quickfix.len(), 2);
    assert!(matches!(ed.active().kind, BufferKind::Quickfix));

    // Configurable `[keys.finder]`: disable `<C-q>` and rebind to `<A-q>`
    let mut ed2 = make_editor(
        dir.path(),
        Some(
            r#"
            [finder]
            C-q = "no_op"
            A-q = "finder_send_to_quickfix"
            "#,
        ),
    );
    ed2.open_finder(PickerKind::LiveGrep);
    if let Some(sess) = &mut ed2.finder {
        sess.filtered = vec![PickerItem {
            display: "one.rs:1: fn one() {}".into(),
            path: Some(f1.clone()),
            relative_path: Some("one.rs".into()),
            line: Some(0),
            col: None,
            line_content: Some("fn one() {}".into()),
            match_ranges: vec![],
            buffer_id: None,
            preview_override: None,
            git_status: None,
            frecency: None,
            is_binary: false,
        }];
    }
    ed2.handle_key(ctrl('q')).await;
    assert!(ed2.finder.is_some(), "C-q overridden to no_op");
    assert!(ed2.quickfix.is_empty());

    ed2.handle_key(alt('q')).await;
    assert!(ed2.finder.is_none());
    assert_eq!(ed2.quickfix.len(), 1);
}

#[tokio::test]
async fn quickfix_export_import_and_non_file_guard() {
    let dir = tempdir().unwrap();
    let f1 = dir.path().join("lib.rs");
    std::fs::write(&f1, "pub fn a() {}\npub fn b() {}\n").unwrap();

    let mut ed = make_editor(dir.path(), None);
    ed.set_quickfix_entries(vec![
        QuickfixEntry {
            id: 0,
            path: Some(f1.clone()),
            buffer_id: None,
            line: 0,
            col: None,
            text: "pub fn a() {}".into(),
            trimmed_prefix: String::new(),
            display_path: String::new(),
            severity: None,
            valid: true,
            immutable: false,
        },
        QuickfixEntry {
            id: 0,
            path: Some(f1.clone()),
            buffer_id: None,
            line: 1,
            col: Some(7),
            text: "pub fn b() {}".into(),
            trimmed_prefix: String::new(),
            display_path: String::new(),
            severity: None,
            valid: true,
            immutable: false,
        },
    ]);

    // `<leader>Qs` exports to default `.vee-quickfix`
    ed.handle_key(key(KeyCode::Char(' '))).await;
    ed.handle_key(key(KeyCode::Char('Q'))).await;
    ed.handle_key(key(KeyCode::Char('s'))).await;
    let exported = std::fs::read_to_string(dir.path().join(".vee-quickfix")).unwrap();
    assert_eq!(exported, "lib.rs:1\nlib.rs:2:8\n");

    // Clear and reload with `<leader>Ql`
    ed.execute_ex_command("quickfix clear").await;
    assert!(ed.quickfix.is_empty());

    ed.handle_key(key(KeyCode::Char(' '))).await;
    ed.handle_key(key(KeyCode::Char('Q'))).await;
    ed.handle_key(key(KeyCode::Char('l'))).await;
    assert_eq!(ed.quickfix.len(), 2);
    assert_eq!(ed.quickfix.entries[0].text, "pub fn a() {}");
    assert_eq!(ed.quickfix.entries[1].col, Some(7));

    // Also test explicit `:quickfix export` / `:quickfix import` with custom path
    ed.execute_ex_command("quickfix export saved/list.qf").await;
    assert!(dir.path().join("saved/list.qf").exists());
    ed.execute_ex_command("quickfix clear").await;
    ed.execute_ex_command("quickfix import saved/list.qf").await;
    assert_eq!(ed.quickfix.len(), 2);

    // Non-file entry (scratch/temp buffer) must block export
    let scratch_id = ed.create_buffer(BufferKind::Scratch("temp".into()), "scratch line\n");
    ed.set_quickfix_entries(vec![
        QuickfixEntry {
            id: 0,
            path: Some(f1.clone()),
            buffer_id: None,
            line: 0,
            col: None,
            text: "pub fn a() {}".into(),
            trimmed_prefix: String::new(),
            display_path: String::new(),
            severity: None,
            valid: true,
            immutable: false,
        },
        QuickfixEntry {
            id: 0,
            path: None,
            buffer_id: Some(scratch_id),
            line: 0,
            col: None,
            text: "scratch line".into(),
            trimmed_prefix: String::new(),
            display_path: "temp".into(),
            severity: None,
            valid: true,
            immutable: false,
        },
    ]);
    assert!(!ed.quickfix.can_export());
    ed.execute_ex_command("quickfix export blocked.qf").await;
    assert!(
        !dir.path().join("blocked.qf").exists(),
        "export must be refused when non-file entries exist"
    );
    assert!(ed.status_message.contains("cannot export"));
}

#[tokio::test]
async fn quickfix_magic_edit_applies_to_files_and_respects_immutability() {
    let dir = tempdir().unwrap();
    let f1 = dir.path().join("target.rs");
    std::fs::write(&f1, "    let foo = 1;\n    let bar = 2;\n").unwrap();

    let mut ed = make_editor(dir.path(), None);
    ed.set_quickfix_entries(vec![
        QuickfixEntry {
            id: 0,
            path: Some(f1.clone()),
            buffer_id: None,
            line: 0,
            col: None,
            text: "    let foo = 1;".into(),
            trimmed_prefix: String::new(),
            display_path: String::new(),
            severity: None,
            valid: true,
            immutable: false,
        },
        QuickfixEntry {
            id: 0,
            path: Some(f1.clone()),
            buffer_id: None,
            line: 1,
            col: None,
            text: "    let bar = 2;".into(),
            trimmed_prefix: String::new(),
            display_path: String::new(),
            severity: None,
            valid: true,
            immutable: false,
        },
    ]);
    ed.open_quickfix();
    assert!(!ed.active().readonly);

    // Edit first line in the magic quickfix buffer: `cwconst<Esc>` then `:w`
    // Cursor starts on 'l' of `let` (after concealed `/001 ` prefix).
    ed.handle_key(key(KeyCode::Char('c'))).await;
    ed.handle_key(key(KeyCode::Char('w'))).await;
    for ch in "const".chars() {
        ed.handle_key(key(KeyCode::Char(ch))).await;
    }
    ed.handle_key(key(KeyCode::Esc)).await;
    ed.execute_ex_command("w").await;

    let disk = std::fs::read_to_string(&f1).unwrap();
    assert_eq!(disk, "    const foo = 1;\n    let bar = 2;\n");

    // Now test immutability: if ANY entry comes from an immutable buffer, whole buffer is readonly
    ed.set_quickfix_entries(vec![
        QuickfixEntry {
            id: 0,
            path: Some(f1.clone()),
            buffer_id: None,
            line: 0,
            col: None,
            text: "    const foo = 1;".into(),
            trimmed_prefix: String::new(),
            display_path: String::new(),
            severity: None,
            valid: true,
            immutable: false,
        },
        QuickfixEntry {
            id: 0,
            path: None,
            buffer_id: None,
            line: 0,
            col: None,
            text: "immutable entry".into(),
            trimmed_prefix: String::new(),
            display_path: "[readonly]".into(),
            severity: None,
            valid: true,
            immutable: true,
        },
    ]);
    ed.open_quickfix();
    assert!(
        ed.active().readonly,
        "quickfix buffer must be immutable if any entry is immutable"
    );
    let before = ed.active().text();
    ed.handle_key(key(KeyCode::Char('x'))).await;
    assert_eq!(
        ed.active().text(),
        before,
        "immutable quickfix rejects edits"
    );
}
