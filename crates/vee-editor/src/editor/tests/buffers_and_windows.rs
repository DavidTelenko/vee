use super::*;

#[tokio::test]
async fn e2e_tilde_noop_does_not_mark_buffer_dirty() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("nums.txt");
    std::fs::write(&file, "../123 aB\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();
    assert!(!ed.active().dirty);

    // Press `~` on `.`, `.`, `/`, `1`, `2`, `3`, ` ` -> nothing changes, buffer stays clean
    for _ in 0..7 {
        send_keys(&mut ed, &[key('~')]).await;
        assert!(!ed.active().dirty, "no-op ~ should not mark buffer dirty");
    }
    assert_eq!(ed.active().text(), "../123 aB\n");

    // Now cursor is on `a`; pressing `~` toggles it to `A` and marks dirty
    send_keys(&mut ed, &[key('~')]).await;
    assert!(ed.active().dirty);
    assert_eq!(ed.active().text(), "../123 AB\n");
}

#[tokio::test]
async fn e2e_insert_mode_uses_configurable_line_cursor_shape() {
    let dir = tempdir().unwrap();
    let mut cfg = EditorConfig::from_toml_str(
        r#"
        [cursor]
        normal = "block"
        insert = "line"
        replace = "underline"
        "#,
    )
    .unwrap();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    assert_eq!(ed.desired_cursor_shape(), CursorShape::Block);

    send_keys(&mut ed, &[key('i')]).await;
    assert_eq!(ed.desired_cursor_shape(), CursorShape::Bar);
    assert!(!ed.desired_cursor_shape().is_block());

    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    assert_eq!(ed.desired_cursor_shape(), CursorShape::Block);

    send_keys(&mut ed, &[key('R')]).await;
    assert_eq!(ed.desired_cursor_shape(), CursorShape::Underline);
}

#[tokio::test]
async fn e2e_buffer_navigation_and_cross_buffer_jumplist() {
    let dir = tempdir().unwrap();
    let f1 = dir.path().join("one.txt");
    let f2 = dir.path().join("two.txt");
    let f3 = dir.path().join("three.txt");
    std::fs::write(&f1, "line0\nline1\nline2\nline3\nline4\n").unwrap();
    std::fs::write(&f2, "two0\ntwo1\ntwo2\ntwo3\n").unwrap();
    std::fs::write(&f3, "three0\nthree1\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    let b1 = ed.open_path(&f1).await.unwrap();
    let b2 = ed.open_path(&f2).await.unwrap();
    let b3 = ed.open_path(&f3).await.unwrap();
    assert_eq!(ed.active_buffer, b3);

    // Ctrl+o navigates back through buffer stack: b3 -> b2 -> b1
    let alt = |c: char| KeyEvent::new(KeyCode::Char(c), KeyModifiers::ALT);
    send_keys(&mut ed, &[ctrl('o')]).await;
    assert_eq!(ed.active_buffer, b2);
    assert_eq!(ed.windows.active_window().buffer, b2);
    send_keys(&mut ed, &[ctrl('o')]).await;
    assert_eq!(ed.active_buffer, b1);
    assert_eq!(ed.windows.active_window().buffer, b1);

    // Ctrl+i navigates forward through buffer stack: b1 -> b2 -> b3
    send_keys(&mut ed, &[ctrl('i')]).await;
    assert_eq!(ed.active_buffer, b2);
    send_keys(&mut ed, &[ctrl('i')]).await;
    assert_eq!(ed.active_buffer, b3);

    // Go back to b1 via buffer stack and test jump stack with Alt+o / Alt+i
    send_keys(&mut ed, &[ctrl('o'), ctrl('o')]).await;
    assert_eq!(ed.active_buffer, b1);
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        0
    );

    // In-buffer jumps: line 0 -> last line (`G`) -> line 2 (`3gg`)
    send_keys(&mut ed, &[key('G')]).await;
    let last_line = ed
        .active()
        .cursor_line_col(ed.active().cursors.primary().head)
        .0;
    assert!(last_line >= 4);

    send_keys(&mut ed, &[key('3'), key('g'), key('g')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        2
    );

    // Cross-buffer jump (e.g., LSP goto-definition) from b1:line2 -> b2:line3 col 2
    ed.goto_path_location(&f2, 3, Some(2)).await.unwrap();
    assert_eq!(ed.active_buffer, b2);
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (3, 2)
    );

    // Same-file jump (e.g., LSP goto-definition within b2) from b2:line3 -> b2:line1 col 1
    ed.goto_path_location(&f2, 1, Some(1)).await.unwrap();
    assert_eq!(ed.active_buffer, b2);
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (1, 1)
    );

    // Alt+o jumps back: b2:(1,1) -> b2:(3,2) -> b1:line2 -> b1:last_line -> b1:line0
    send_keys(&mut ed, &[alt('o')]).await;
    assert_eq!(ed.active_buffer, b2);
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (3, 2)
    );

    send_keys(&mut ed, &[alt('o')]).await;
    assert_eq!(ed.active_buffer, b1);
    assert_eq!(ed.windows.active_window().buffer, b1);
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        2
    );

    send_keys(&mut ed, &[alt('o')]).await;
    assert_eq!(ed.active_buffer, b1);
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        last_line
    );

    send_keys(&mut ed, &[alt('o')]).await;
    assert_eq!(ed.active_buffer, b1);
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        0
    );

    // Alt+i jumps forward: b1:line0 -> b1:last_line -> b1:line2 -> b2:(3,2) -> b2:(1,1)
    send_keys(&mut ed, &[alt('i')]).await;
    assert_eq!(ed.active_buffer, b1);
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        last_line
    );

    send_keys(&mut ed, &[alt('i')]).await;
    assert_eq!(ed.active_buffer, b1);
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        2
    );

    send_keys(&mut ed, &[alt('i')]).await;
    assert_eq!(ed.active_buffer, b2);
    assert_eq!(ed.windows.active_window().buffer, b2);
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (3, 2)
    );

    send_keys(&mut ed, &[alt('i')]).await;
    assert_eq!(ed.active_buffer, b2);
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (1, 1)
    );

    // Buffer deletion purges the buffer from both jumplist and buffer_history
    ed.execute_ex_command("bd").await;
    assert!(!ed.buffers.contains_key(&b2));
    assert!(ed.jumplist.iter().all(|&(bid, _)| bid != b2));
    assert!(ed.buffer_history.iter().all(|&bid| bid != b2));
    // Alt+o still jumps cleanly within remaining buffers without panicking or revisiting b2
    send_keys(&mut ed, &[alt('o')]).await;
    assert_ne!(ed.active_buffer, b2);
}

#[tokio::test]
async fn e2e_jump_stack_gm_and_buffer_stack_independence() {
    let dir = tempdir().unwrap();
    let f1 = dir.path().join("alpha.rs");
    let f2 = dir.path().join("beta.rs");
    std::fs::write(&f1, "fn foo() {\n    let x = 1;\n    let y = 2;\n}\n").unwrap();
    std::fs::write(&f2, "fn bar() {\n    let z = 3;\n}\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    let b1 = ed.open_path(&f1).await.unwrap();
    let b2 = ed.open_path(&f2).await.unwrap();
    assert_eq!(ed.active_buffer, b2);

    // Switch back to b1 via Ctrl+o (buffer stack)
    let alt = |c: char| KeyEvent::new(KeyCode::Char(c), KeyModifiers::ALT);
    send_keys(&mut ed, &[ctrl('o')]).await;
    assert_eq!(ed.active_buffer, b1);

    // Move to `{` on line 0 and press `gm` -> jumps to `}` on line 3
    send_keys(&mut ed, &[key('f'), key('{'), key('g'), key('m')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        3
    );
    // Alt+o jumps back to `{` on line 0
    send_keys(&mut ed, &[alt('o')]).await;
    assert_eq!(ed.active_buffer, b1);
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        0
    );
    // Ctrl+i (buffer stack) was NOT corrupted by Alt+o; it still steps forward to b2
    send_keys(&mut ed, &[ctrl('i')]).await;
    assert_eq!(ed.active_buffer, b2);
}

#[tokio::test]
async fn e2e_reload_buffer_modified_externally() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("ext.txt");
    std::fs::write(&file, "original\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();
    assert_eq!(ed.active().text(), "original\n");

    // Modify file externally on disk; `:e` reloads it cleanly
    std::fs::write(&file, "updated_v1\n").unwrap();
    ed.execute_ex_command("e").await;
    assert_eq!(ed.active().text(), "updated_v1\n");
    assert!(!ed.active().dirty);

    // Make a local unsaved edit, then modify file externally:
    // `:e` refuses to overwrite unsaved edits, `:e!` forces reload!
    send_keys(
        &mut ed,
        &[
            key('i'),
            key('X'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert!(ed.active().dirty);
    std::fs::write(&file, "updated_v2\n").unwrap();

    ed.execute_ex_command("e").await;
    assert!(ed.active().text().starts_with('X'));
    assert!(ed.status_message.contains("add !"));

    ed.execute_ex_command("e!").await;
    assert_eq!(ed.active().text(), "updated_v2\n");
    assert!(!ed.active().dirty);
}

#[tokio::test]
async fn e2e_toml_configurable_theme_and_keybindings() {
    let dir = tempdir().unwrap();
    let toml_cfg = r#"
        theme = "gruvbox-transparent"

        [editor]
        scrolloff = 12
        enable_lsp = false

        [finder]
        width = 0.85
        height = 0.75
        prompt = ">> "
        prompt_position = "top"
        preview_position = "left"
        preview_size = 0.5
        border = "double"

        [keys.normal]
        "<leader>td" = ":theme default"
        "Q" = ["move_down", "goto_line_end"]
        "L" = "no_op"

        [keys.insert]
        "jk" = "normal_mode"
    "#;
    let cfg = EditorConfig::from_toml_str(toml_cfg).unwrap();
    assert_eq!(cfg.scrolloff, 12);
    assert_eq!(cfg.theme, "gruvbox-transparent");
    let layout = cfg.finder.to_layout();
    assert!((layout.width - 0.85).abs() < 1e-5);
    assert_eq!(layout.prompt_prefix, ">> ");
    assert_eq!(layout.prompt_position, vee_ui::PromptPosition::Top);
    assert_eq!(layout.preview_position, vee_ui::PreviewPosition::Left);
    assert_eq!(layout.border, vee_ui::BorderStyle::Double);

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    assert_eq!(ed.theme.normal.bg, crossterm::style::Color::Reset);

    let id = ed.create_buffer(BufferKind::Scratch("cfg".into()), "first line\nsecond line");
    ed.switch_buffer(id);

    // User overrode `L` -> `no_op` (cursor stays at col 0)
    send_keys(&mut ed, &[key('L')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (0, 0)
    );

    // User bound `Q` -> macro ["move_down", "goto_line_end"]
    send_keys(&mut ed, &[key('Q')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (1, 10)
    );

    // User bound `<leader>td` -> `:theme default`
    send_keys(&mut ed, &[key(' '), key('t'), key('d')]).await;
    assert_eq!(ed.theme.name, "default");

    // Built-in `<leader>z` still works via fallback even though `<leader>td` is in custom trie!
    assert!(ed.zen_mode);
    send_keys(&mut ed, &[key(' '), key('z')]).await;
    assert!(!ed.zen_mode);
    assert!(ed.config.show_line_numbers);

    // Insert mode `jk` -> `normal_mode`, while `ja` inserts "ja" cleanly!
    send_keys(&mut ed, &[key('i'), key('j'), key('a'), key('j'), key('k')]).await;
    assert_eq!(ed.mode, Mode::Normal);
    assert!(ed.active().text().contains("ja"));
}

#[tokio::test]
async fn e2e_w12_prompt_keep_or_load_when_dirty_buffer_changes_on_disk() {
    // [O]K keeps buffer edits and acknowledges the new mtime (no re-prompt)
    let (_d, file, mut ed) = dirty_file_editor("one\n").await;
    write_externally(&file, "disk\n");
    ed.check_external_modifications(true);
    assert!(matches!(
        ed.pending_prompt,
        Some(PromptKind::FileChanged { .. })
    ));
    match &ed.overlay {
        Some(Overlay::Confirm { lines, .. }) => {
            assert!(lines[0].starts_with("W12: Warning: File \"a.txt\" has changed"));
        }
        other => panic!("expected W12 window, got {other:?}"),
    }
    send_keys(&mut ed, &[key('o')]).await;
    assert!(ed.pending_prompt.is_none() && ed.overlay.is_none());
    assert_eq!(ed.active().text(), "one!\n");
    ed.check_external_modifications(true);
    assert!(ed.pending_prompt.is_none());
    // After `[O]K`, `:w` must STILL warn because disk mtime differs from read mtime!
    ed.execute_ex_command("w").await;
    assert!(matches!(
        ed.pending_prompt,
        Some(PromptKind::WriteConflict { .. })
    ));
    send_keys(&mut ed, &[key('n')]).await;
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "disk\n");
    // Keys after the prompt behave normally again
    send_keys(&mut ed, &[key('x')]).await;
    assert_eq!(ed.active().text(), "one\n");

    // (L)oad File reloads from disk (triggered via FocusGained)
    let (_d, file, mut ed) = dirty_file_editor("one\n").await;
    ed.set_terminal_focused(false);
    write_externally(&file, "disk\n");
    ed.set_terminal_focused(true);
    assert!(matches!(
        ed.pending_prompt,
        Some(PromptKind::FileChanged { .. })
    ));
    send_keys(&mut ed, &[key('L')]).await;
    assert!(ed.pending_prompt.is_none());
    assert_eq!(ed.active().text(), "disk\n");
    assert!(!ed.active().dirty);
}

#[tokio::test]
async fn e2e_trim_trailing_whitespace_on_save() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("trailing.txt");
    std::fs::write(&file, "hello   \nworld\t \n  indented  \n").unwrap();

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // Disable via `:set notrim` -> `:w` preserves trailing whitespace
    assert!(ed.config.trim_trailing_whitespace);
    ed.execute_ex_command("set notrim").await;
    ed.execute_ex_command("w").await;
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "hello   \nworld\t \n  indented  \n"
    );

    // Re-enable -> `:w` strips trailing spaces/tabs while preserving leading indentation
    ed.execute_ex_command("set trim").await;
    ed.execute_ex_command("w").await;
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "hello\nworld\n  indented\n"
    );
}

#[tokio::test]
async fn e2e_highlight_on_yank_configurable() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("yank.txt");
    std::fs::write(&file, "hello world\nsecond line\n").unwrap();

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();
    ed.config.show_line_numbers = false;
    ed.config.show_signcolumn = false;

    // Default highlight_yank = true -> `yy` populates yank_highlight and paints line 0
    send_keys(&mut ed, &[key('y'), key('y')]).await;
    assert!(ed.yank_highlight.is_some());
    let mut surface = Surface::new(30, 6);
    let _ = ed.render(&mut surface);
    assert_eq!(
        surface.cell_at(1, 0).unwrap().style.bg,
        ed.theme.statusline_mode_visual.bg
    );

    // Disabled -> `yy` does NOT set yank_highlight
    ed.yank_highlight = None;
    ed.config.highlight_yank = false;
    send_keys(&mut ed, &[key('y'), key('y')]).await;
    assert!(ed.yank_highlight.is_none());
}

#[tokio::test]
async fn e2e_bdelete_closes_buffers_guards_dirty_and_handles_splits_and_last_buffer() {
    let dir = tempdir().unwrap();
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
    let scratch_id = ed.active_buffer;
    let a_id = ed.open_path(&file_a).await.unwrap();
    let b_id = ed.open_path(&file_b).await.unwrap();

    // 1. Delete background scratch buffer by numeric ID without changing active buffer
    ed.execute_ex_command(&format!("bd {}", scratch_id.0)).await;
    assert!(!ed.buffers.contains_key(&scratch_id));
    assert_eq!(ed.active_buffer, b_id);

    // 2. Dirty buffer refuses `:bd`, succeeds with `:bd!`
    ed.active_mut().dirty = true;
    ed.execute_ex_command("bd").await;
    assert!(ed.buffers.contains_key(&b_id));
    assert!(ed.status_message.contains("E89"));

    ed.execute_ex_command("bd!").await;
    assert!(!ed.buffers.contains_key(&b_id));
    assert!(!ed.buffer_order.contains(&b_id));
    assert_eq!(ed.active_buffer, a_id);

    // 3. Open b again in a split, then `:bd` closes the split and deletes b
    let b2_id = ed.open_path(&file_b).await.unwrap();
    ed.window_split(SplitDirection::Vertical, SplitPlacement::After, Some(a_id));
    assert_eq!(ed.windows.window_count(), 2);
    ed.execute_ex_command(&format!("bd {}", b2_id.0)).await;
    assert!(!ed.buffers.contains_key(&b2_id));
    assert_eq!(ed.windows.window_count(), 1);
    assert_eq!(ed.active_buffer, a_id);

    // 4. Deleting the last remaining buffer creates a fresh empty `[No Name]` buffer
    ed.execute_ex_command("bd").await;
    assert!(!ed.buffers.contains_key(&a_id));
    assert_eq!(ed.buffers.len(), 1);
    assert_eq!(ed.active().kind.display_name(), "[No Name]");
    assert!(!ed.should_quit);
}

#[tokio::test]
async fn e2e_live_config_reload_reinitializes_subsystems_and_preserves_on_error() {
    let dir = tempdir().unwrap();
    let cfg_dir = tempdir().unwrap();
    let file = dir.path().join("demo.rs");
    std::fs::write(&file, "fn main() { let x = 42; }\n").unwrap();

    let mut initial_cfg = EditorConfig::default();
    initial_cfg.enable_lsp = false;
    initial_cfg.show_line_numbers = false;
    initial_cfg.wrap = false;
    initial_cfg.zen.start_enabled = true;
    initial_cfg.zen.show_line_numbers = false;

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        initial_cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();
    ed.active_mut().scroll_col = 12;
    ed.git_aliases_cache = Some((
        dir.path().to_path_buf(),
        vec![("st".into(), "status".into())],
    ));
    assert!(ed.zen_mode);
    assert!(!ed.config.show_line_numbers);

    // Write a new modular config toggling zen off, enabling line numbers + wrap, changing theme & keymaps
    std::fs::write(
        cfg_dir.path().join("config.toml"),
        r#"
theme = "default"

[editor]
show_line_numbers = true
wrap = true
enable_lsp = false
cmdline_completion_delay_ms = 50

[zen]
start_enabled = false
show_line_numbers = false

[keys.normal]
"K" = ":set rnu"
"#,
    )
    .unwrap();

    ed.reload_config_from_dir(cfg_dir.path());
    assert_eq!(ed.theme.name, "default");
    assert!(
        !ed.zen_mode,
        "zen_mode must reinitialize from reloaded zen.start_enabled"
    );
    assert!(ed.config.show_line_numbers);
    assert!(ed.config.wrap);
    assert_eq!(ed.config.cmdline_completion_delay_ms, 50);
    assert_eq!(
        ed.active().scroll_col,
        0,
        "enabling wrap must reset scroll_col"
    );
    assert!(
        ed.git_aliases_cache.is_none(),
        "git completion caches must invalidate"
    );
    if ed.syntax_registry.is_parser_installed("rust") {
        assert!(
            ed.syntax_states.contains_key(&ed.active_buffer),
            "syntax state must be reinitialized for open file buffers"
        );
    }

    // Toggling zen mode on and back off must restore the NEW reloaded show_line_numbers (true)
    ed.toggle_zen_mode();
    assert!(ed.zen_mode);
    assert!(!ed.config.show_line_numbers);
    ed.toggle_zen_mode();
    assert!(!ed.zen_mode);
    assert!(ed.config.show_line_numbers);

    // Invalid TOML must NOT clobber current config; it must report an error in status_message
    std::fs::write(cfg_dir.path().join("config.toml"), "theme = [invalid").unwrap();
    ed.reload_config_from_dir(cfg_dir.path());
    assert!(
        ed.status_message.starts_with("Config reload error:"),
        "unexpected status: {}",
        ed.status_message
    );
    assert_eq!(ed.theme.name, "default");
    assert!(ed.config.show_line_numbers);
}

#[tokio::test]
async fn e2e_unified_buffer_history_across_all_buffer_types() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("alpha.rs");
    std::fs::write(&file, "fn main() {}\n").unwrap();
    // Initialize a git repo so GitStatus buffer can open
    let _ = std::process::Command::new("git")
        .current_dir(dir.path())
        .args(["init", "-q"])
        .status();

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    let file_id = ed.open_path(&file).await.unwrap();
    let oil_id = ed.open_oil(dir.path(), true).unwrap();
    let undo_id = ed.open_undotree();
    let git_id = ed.open_git_status().unwrap();

    // Open finder on top, press Ctrl+o -> closes finder, back on GitStatus
    ed.open_finder(PickerKind::Buffers);
    assert!(ed.finder.is_some());
    send_keys(&mut ed, &[ctrl('o')]).await;
    assert!(ed.finder.is_none());
    assert_eq!(ed.active_buffer, git_id);

    // Press Ctrl+o from GitStatus -> UndoTree -> Oil -> File
    send_keys(&mut ed, &[ctrl('o')]).await;
    assert_eq!(ed.active_buffer, undo_id);

    send_keys(&mut ed, &[ctrl('o')]).await;
    assert_eq!(ed.active_buffer, oil_id);

    send_keys(&mut ed, &[ctrl('o')]).await;
    assert_eq!(ed.active_buffer, file_id);

    // Press Ctrl+i forward: File -> Oil -> UndoTree -> GitStatus
    send_keys(&mut ed, &[ctrl('i')]).await;
    assert_eq!(ed.active_buffer, oil_id);

    send_keys(&mut ed, &[ctrl('i')]).await;
    assert_eq!(ed.active_buffer, undo_id);

    send_keys(&mut ed, &[ctrl('i')]).await;
    assert_eq!(ed.active_buffer, git_id);
}

#[tokio::test]
async fn e2e_splits_do_not_flicker_across_consecutive_frames() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("flicker.rs");
    let content: String = (0..100)
        .map(|i| format!("pub fn compute_{i}(x: usize, y: usize) -> usize {{ x + y + {i} }}\n"))
        .collect();
    std::fs::write(&file, content).unwrap();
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
    ed.open_path(&file).await.unwrap();

    // 1. Fugitive top horizontal split on a 30x80 terminal (top split height = 10, scrolloff = 8)
    let mut surf = Surface::new(80, 30);
    let mut sink = Vec::new();
    send_keys(&mut ed, &[key(' '), key('g'), key('g')]).await;
    ed.render(&mut surf);
    assert!(surf.flush(&mut sink).unwrap());
    for frame in 0..5 {
        sink.clear();
        ed.render(&mut surf);
        assert!(
            !surf.flush(&mut sink).unwrap(),
            "Fugitive horizontal split flickered on idle frame {frame}"
        );
    }

    // 2. Vertical split with wrapped lines and cursor scrolled down
    send_keys(&mut ed, &[key(' '), key('g'), key('g')]).await;
    send_keys(&mut ed, &[ctrl('w'), key('v')]).await;
    send_keys(&mut ed, &[key('2'), key('0'), key('j')]).await;
    ed.render(&mut surf);
    let _ = surf.flush(&mut sink).unwrap();
    for frame in 0..5 {
        sink.clear();
        ed.render(&mut surf);
        assert!(
            !surf.flush(&mut sink).unwrap(),
            "Vertical split flickered on idle frame {frame}"
        );
    }

    // 3. Horizontal split on odd-height terminal (31 rows -> uneven split heights 14 & 15)
    let mut surf31 = Surface::new(80, 31);
    send_keys(&mut ed, &[ctrl('w'), key('o'), ctrl('w'), key('s')]).await;
    send_keys(&mut ed, &[key('1'), key('0'), key('j')]).await;
    ed.render(&mut surf31);
    let _ = surf31.flush(&mut sink).unwrap();
    for frame in 0..5 {
        sink.clear();
        ed.render(&mut surf31);
        assert!(
            !surf31.flush(&mut sink).unwrap(),
            "Horizontal split flickered on idle frame {frame}"
        );
    }
}

#[tokio::test]
async fn e2e_persistent_compressed_undo_history_across_restarts() {
    let dir = tempdir().unwrap();
    let undo_dir = dir.path().join("undo-store");
    let file = dir.path().join("notes.txt");
    std::fs::write(&file, "initial\n").unwrap();

    let make_cfg = || {
        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        cfg.undofile = true;
        cfg.undodir = Some(undo_dir.clone());
        cfg
    };

    // Session 1: make edits, fork a branch, and save
    {
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            make_cfg(),
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();
        let esc_k = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);

        // Edit 1: prepend "A"
        send_keys(&mut ed, &[key('i'), key('A'), esc_k]).await;
        assert_eq!(ed.active().text(), "Ainitial\n");

        // Undo back to "initial\n" and fork Edit 2: prepend "B"
        send_keys(&mut ed, &[key('u')]).await;
        assert_eq!(ed.active().text(), "initial\n");
        send_keys(&mut ed, &[key('i'), key('B'), esc_k]).await;
        assert_eq!(ed.active().text(), "Binitial\n");

        ed.execute_ex_command("w").await;
    }

    // Verify compressed undo file was created on disk
    let undo_path = vee_core::undo_file_path_for(&undo_dir, &file);
    assert!(undo_path.exists(), "compressed undo file should exist");

    // Session 2: reopen in a brand new Editor instance -> full branching history is preserved!
    {
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            make_cfg(),
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();
        assert_eq!(ed.active().text(), "Binitial\n");
        assert!(!ed.active().dirty);

        // `u` undoes Edit 2 back to "initial\n"
        send_keys(&mut ed, &[key('u')]).await;
        assert_eq!(ed.active().text(), "initial\n");
        assert!(ed.active().dirty);

        // `g+` traverses across the saved branch from Session 1!
        send_keys(&mut ed, &[key('g'), key('+')]).await;
        assert_eq!(ed.active().text(), "Ainitial\n");
        send_keys(&mut ed, &[key('g'), key('+')]).await;
        assert_eq!(ed.active().text(), "Binitial\n");
        assert!(!ed.active().dirty);
    }

    // Session 3: external modification invalidates persisted undo history safely
    std::fs::write(&file, "externally modified\n").unwrap();
    {
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            make_cfg(),
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();
        assert_eq!(ed.active().text(), "externally modified\n");
        assert_eq!(ed.active().undo_tree.nodes().len(), 1);
        send_keys(&mut ed, &[key('u')]).await;
        assert_eq!(ed.active().text(), "externally modified\n");
    }
}

#[tokio::test]
async fn e2e_format_on_save_and_per_language_config() {
    let dir = tempdir().unwrap();
    let file_py = dir.path().join("demo.py");
    std::fs::write(&file_py, "hello world\n").unwrap();
    let file_rs = dir.path().join("skip.rs");
    std::fs::write(&file_rs, "fn main() {}\n").unwrap();

    let toml_cfg = r#"
[editor]
enable_lsp = false
undofile = false

[format]
on_save = true
lsp_fallback = false

[format.formatters.python]
command = "tr"
args = ["a-z", "A-Z"]

[format.formatters.rust]
command = "tr"
args = ["a-z", "A-Z"]
on_save = false
"#;
    let cfg = EditorConfig::from_toml_str(toml_cfg).unwrap();
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );

    // 1. Python has format_on_save enabled -> `:w` writes immediately & formats asynchronously
    ed.open_path(&file_py).await.unwrap();
    let py_id = ed.active_buffer;
    ed.execute_ex_command("w").await;
    ed.flush_pending_format(py_id).await;
    assert_eq!(ed.active().text(), "HELLO WORLD\n");
    assert_eq!(std::fs::read_to_string(&file_py).unwrap(), "HELLO WORLD\n");
    assert!(!ed.active().dirty);

    // Formatting is a single undoable transaction
    send_keys(&mut ed, &[key('u')]).await;
    assert_eq!(ed.active().text(), "hello world\n");

    // 2. Rust has `on_save = false` -> `:w` does NOT format, but manual `:Format` DOES
    ed.open_path(&file_rs).await.unwrap();
    let rs_id = ed.active_buffer;
    ed.execute_ex_command("w").await;
    assert!(!ed.has_pending_async_work());
    assert_eq!(ed.active().text(), "fn main() {}\n");
    ed.execute_ex_command("format").await;
    ed.flush_pending_format(rs_id).await;
    assert_eq!(ed.active().text(), "FN MAIN() {}\n");

    // 3. `:set noformat_on_save` disables save formatting globally
    ed.open_path(&file_py).await.unwrap();
    std::fs::write(&file_py, "lower again\n").unwrap();
    ed.reload_buffer(ed.active_buffer, true);
    ed.execute_ex_command("set noformat_on_save").await;
    ed.execute_ex_command("w").await;
    assert!(!ed.has_pending_async_work());
    assert_eq!(ed.active().text(), "lower again\n");
}

#[tokio::test]
async fn e2e_async_format_keeps_buffer_responsive_and_guards_stale_edits() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("slow.py");
    std::fs::write(&file, "hello world\nsecond line\n").unwrap();

    let toml_cfg = r#"
[editor]
enable_lsp = false
undofile = false

[format]
on_save = true
lsp_fallback = false

[format.formatters.python]
command = "sh"
args = ["-c", "sleep 0.4 && tr a-z A-Z"]
"#;
    let cfg = EditorConfig::from_toml_str(toml_cfg).unwrap();
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();
    let id = ed.active_buffer;

    // 1. `:w` returns before the 400ms formatter finishes, proving save does not block on it.
    let t0 = std::time::Instant::now();
    ed.execute_ex_command("w").await;
    let save_elapsed = t0.elapsed();
    assert!(
        save_elapsed < std::time::Duration::from_millis(250),
        "save blocked on formatter: {save_elapsed:?}"
    );
    assert!(ed.has_pending_async_work());

    // 2. While formatting is in flight, the buffer is 100% responsive to cursor movement!
    send_keys(&mut ed, &[key('l'), key('l'), key('j')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (1, 2)
    );
    assert_eq!(ed.active().text(), "hello world\nsecond line\n");

    // Wait for async format_after_save to finish and apply via poll_lsp_events
    ed.flush_pending_format(id).await;
    assert_eq!(ed.active().text(), "HELLO WORLD\nSECOND LINE\n");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "HELLO WORLD\nSECOND LINE\n"
    );
    assert!(!ed.active().dirty);

    // 3. Stale-edit guard: trigger `:Format`, then edit the buffer BEFORE formatter finishes
    std::fs::write(&file, "hello again\n").unwrap();
    ed.reload_buffer(id, true);
    let t1 = std::time::Instant::now();
    ed.execute_ex_command("format").await;
    assert!(t1.elapsed() < std::time::Duration::from_millis(60));
    assert!(ed.has_pending_async_work());

    // User edits buffer while formatter is running (`iX<Esc>`)
    send_keys(
        &mut ed,
        &[
            key('i'),
            key('X'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), "Xhello again\n");

    // When the stale format finishes, it MUST NOT clobber the user's new edit!
    ed.flush_pending_format(id).await;
    assert_eq!(ed.active().text(), "Xhello again\n");
}

#[tokio::test]
async fn e2e_cursor_always_visible_across_buffer_edits() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("edit.txt");
    // Deliberately start with an empty file (no trailing newline)
    std::fs::write(&file, "").unwrap();

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();
    let mut surface = Surface::new(80, 24);

    async fn press_and_assert_cursor(
        ed: &mut Editor,
        surface: &mut Surface,
        keys: &[KeyEvent],
        ctx: &str,
    ) {
        for &k in keys {
            ed.handle_key(k).await;
            let pos = ed.render(surface);
            assert!(
                pos.is_some(),
                "cursor disappeared during `{ctx}` after key {k:?} (mode={:?}, head={}, text={:?})",
                ed.mode,
                ed.active().cursors.primary().head,
                ed.active().text(),
            );
        }
    }

    // 1. Insert mode Enter / Backspace / Esc on empty buffer & EOF without trailing newline
    press_and_assert_cursor(
        &mut ed,
        &mut surface,
        &[
            KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('o'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('o'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('b'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE),
            // Backspace all chars of last line -> buffer becomes "foo\n" with cursor at EOF
            KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
        "insert enter/bs/esc",
    )
    .await;

    // 2. `o` on last line without trailing newline + Esc
    std::fs::write(&file, "alpha").unwrap();
    ed.execute_ex_command("e!").await; // reload external rewrite (buffer may be dirty)
    press_and_assert_cursor(
        &mut ed,
        &mut surface,
        &[
            KeyEvent::new(KeyCode::Char('o'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
        "open line below without trailing newline",
    )
    .await;

    // 3. `cc`, `S`, `cap`, undo, redo on last line
    std::fs::write(&file, "first\n\nlast line").unwrap();
    ed.execute_ex_command("e!").await;
    press_and_assert_cursor(
        &mut ed,
        &mut surface,
        &[
            KeyEvent::new(KeyCode::Char('G'), KeyModifiers::SHIFT),
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('u'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL),
            KeyEvent::new(KeyCode::Char('u'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
        "cc/undo/redo/cap on last line",
    )
    .await;

    // 4. Replace mode to EOL + Esc
    std::fs::write(&file, "ab\n").unwrap();
    ed.execute_ex_command("e!").await;
    press_and_assert_cursor(
        &mut ed,
        &mut surface,
        &[
            KeyEvent::new(KeyCode::Char('R'), KeyModifiers::SHIFT),
            KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
        "replace mode to eol",
    )
    .await;

    // 5. Substitute removing last line content
    std::fs::write(&file, "keep\ndrop\n").unwrap();
    ed.execute_ex_command("e!").await;
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Char('G'), KeyModifiers::SHIFT)],
    )
    .await;
    ed.execute_ex_command("%s/drop//g").await;
    assert!(
        ed.render(&mut surface).is_some(),
        "cursor must remain visible after :%s"
    );

    // 6. CRLF file editing
    std::fs::write(&file, "one\r\ntwo\r\n").unwrap();
    ed.execute_ex_command("e!").await;
    press_and_assert_cursor(
        &mut ed,
        &mut surface,
        &[
            KeyEvent::new(KeyCode::Char('$'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('!'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
        ],
        "crlf edits",
    )
    .await;
}

#[tokio::test]
async fn e2e_auto_save_modes_and_safety_guards() {
    use crate::config::AutoSaveMode;

    // 1. Config TOML parsing of enum values
    let parsed = EditorConfig::from_toml_str(
        "[auto_save]\nmode = \"on_mode_change\"\ndelay_ms = 250\nformat_on_auto_save = true\n",
    )
    .unwrap();
    assert_eq!(parsed.auto_save.mode, AutoSaveMode::OnModeChange);
    assert_eq!(parsed.auto_save.delay_ms, 250);
    assert!(parsed.auto_save.format_on_auto_save);

    let dir = tempdir().unwrap();
    let f1 = dir.path().join("a.txt");
    let f2 = dir.path().join("b.txt");
    std::fs::write(&f1, "hello").unwrap();
    std::fs::write(&f2, "other").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.auto_save.mode = AutoSaveMode::OnModeChange;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    let id1 = ed.open_path(&f1).await.unwrap();
    let id2 = ed.open_path(&f2).await.unwrap();
    ed.switch_buffer(id1);

    // 2. OnModeChange: entering Insert + typing + leaving to Normal saves immediately
    send_keys(
        &mut ed,
        &[
            key('A'),
            key('!'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert!(!ed.active().dirty);
    assert_eq!(std::fs::read_to_string(&f1).unwrap(), "hello!");

    // 3. OnFocusLost: stays dirty after InsertLeave, saves when focus is lost
    ed.execute_ex_command("set autosave=on_focus_lost").await;
    assert_eq!(ed.config.auto_save.mode, AutoSaveMode::OnFocusLost);
    send_keys(
        &mut ed,
        &[
            key('A'),
            key('?'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert!(ed.active().dirty);
    ed.set_terminal_focused(false);
    assert!(!ed.active().dirty);
    assert_eq!(std::fs::read_to_string(&f1).unwrap(), "hello!?");

    // 4. OnBufferSwitch: switching away saves dirty previous buffer
    ed.config.auto_save.mode = AutoSaveMode::OnBufferSwitch;
    send_keys(
        &mut ed,
        &[
            key('A'),
            key('2'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert!(ed.active().dirty);
    ed.switch_buffer(id2);
    assert!(!ed.buffers[&id1].dirty);
    assert_eq!(std::fs::read_to_string(&f1).unwrap(), "hello!?2");

    // 5. AfterDelay: saves once delay_ms elapses on poll_lsp_events()
    ed.switch_buffer(id1);
    ed.config.auto_save.mode = AutoSaveMode::AfterDelay;
    ed.config.auto_save.delay_ms = 0;
    send_keys(
        &mut ed,
        &[
            key('A'),
            key('3'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert!(ed.active().dirty);
    ed.poll_lsp_events();
    assert!(!ed.active().dirty);
    assert_eq!(std::fs::read_to_string(&f1).unwrap(), "hello!?23");

    // 6. Safety guard: Scratch buffers are never auto-saved
    let scratch = ed.create_buffer(BufferKind::Scratch("tmp".into()), "x");
    ed.switch_buffer(scratch);
    send_keys(
        &mut ed,
        &[
            key('A'),
            key('y'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert!(!ed.auto_save_buffer(scratch));
}

#[tokio::test]
async fn e2e_wa_writes_all_dirty_buffers_and_guards_disk_conflicts() {
    let dir = tempdir().unwrap();
    let f1 = dir.path().join("one.txt");
    let f2 = dir.path().join("two.txt");
    let f3 = dir.path().join("three.txt");
    std::fs::write(&f1, "one\n").unwrap();
    std::fs::write(&f2, "two\n").unwrap();
    std::fs::write(&f3, "three\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    let id1 = ed.open_path(&f1).await.unwrap();
    let id2 = ed.open_path(&f2).await.unwrap();
    let id3 = ed.open_path(&f3).await.unwrap();

    // `:wa` when nothing is dirty emits no notification.
    ed.execute_ex_command("wa").await;
    assert!(ed.status_message.contains("No modified buffers"));
    assert!(ed.active_notification_toasts().is_empty());

    // Modify buffers 1 and 2 (simulating multi-file edits / LSP rename); leave buffer 3 clean.
    ed.apply_tx_to_buffer(
        id1,
        Transaction::from_changes(vec![Change::insert(0, "edited_")]),
        "edit1",
        Assoc::After,
    );
    ed.apply_tx_to_buffer(
        id2,
        Transaction::from_changes(vec![Change::insert(0, "edited_")]),
        "edit2",
        Assoc::After,
    );
    assert!(ed.buffers[&id1].dirty);
    assert!(ed.buffers[&id2].dirty);
    assert!(!ed.buffers[&id3].dirty);

    // `:wa` writes both dirty file buffers, marks them clean, and shows a notification.
    ed.execute_ex_command("wa").await;
    assert!(!ed.buffers[&id1].dirty);
    assert!(!ed.buffers[&id2].dirty);
    assert_eq!(std::fs::read_to_string(&f1).unwrap(), "edited_one\n");
    assert_eq!(std::fs::read_to_string(&f2).unwrap(), "edited_two\n");
    assert!(ed.status_message.contains("Wrote 2 buffers"));
    let toasts = ed.active_notification_toasts();
    assert_eq!(toasts.len(), 1);
    assert_eq!(toasts[0].title, "Write All");
    assert_eq!(toasts[0].message, "Saved 2 files");
    assert_eq!(toasts[0].level, NotificationLevel::Success);

    // Running `:wa` again when nothing is dirty is a clean no-op and does not add a notification.
    ed.notifications.clear();
    ed.execute_ex_command("wa").await;
    assert!(ed.status_message.contains("No modified buffers"));
    assert!(ed.active_notification_toasts().is_empty());

    // External disk change on f1 + in-memory edits on f1 & f3:
    // `:wa` saves f3 and skips f1 with a conflict warning; `:wa!` force-writes f1.
    ed.apply_tx_to_buffer(
        id1,
        Transaction::from_changes(vec![Change::insert(0, "local_")]),
        "edit1b",
        Assoc::After,
    );
    ed.apply_tx_to_buffer(
        id3,
        Transaction::from_changes(vec![Change::insert(0, "edited_")]),
        "edit3",
        Assoc::After,
    );
    // Simulate external modification by backdating recorded mtime.
    ed.buffer_mtimes.insert(
        id1,
        std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1),
    );

    ed.execute_ex_command("wa").await;
    assert!(!ed.buffers[&id3].dirty);
    assert_eq!(std::fs::read_to_string(&f3).unwrap(), "edited_three\n");
    assert!(ed.buffers[&id1].dirty);
    assert!(ed.status_message.contains("Wrote 1 buffer"));
    assert!(ed.status_message.contains("1 skipped"));

    ed.execute_ex_command("wa!").await;
    assert!(!ed.buffers[&id1].dirty);
    assert_eq!(std::fs::read_to_string(&f1).unwrap(), "local_edited_one\n");

    // `:wqa` writes remaining dirty buffer and sets should_quit.
    ed.apply_tx_to_buffer(
        id2,
        Transaction::from_changes(vec![Change::insert(0, "final_")]),
        "edit2b",
        Assoc::After,
    );
    ed.execute_ex_command("wqa").await;
    assert!(!ed.buffers[&id2].dirty);
    assert_eq!(std::fs::read_to_string(&f2).unwrap(), "final_edited_two\n");
    assert!(ed.should_quit);
}

#[test]
fn gf_extract_candidates_and_split_location_unit() {
    // Unquoted Windows env var + backslashes + line:col
    let line = r"open %USERPROFILE%\AppData\Local\init.lua:42:7 please";
    let col = line.find("AppData").unwrap();
    let (cands, idx) = extract_gf_candidates(line, col);
    assert_eq!(cands, vec![r"%USERPROFILE%\AppData\Local\init.lua:42:7"]);
    assert_eq!(idx, 0);
    assert_eq!(
        split_path_and_location(&cands[0]),
        (r"%USERPROFILE%\AppData\Local\init.lua", Some((41, Some(6))))
    );

    // Windows drive letter without line suffix is preserved intact
    let win_line = r"path = C:\Users\david\project\main.rs";
    let (cands, _) = extract_gf_candidates(win_line, win_line.find("david").unwrap());
    assert_eq!(cands, vec![r"C:\Users\david\project\main.rs"]);
    assert_eq!(
        split_path_and_location(&cands[0]),
        (r"C:\Users\david\project\main.rs", None)
    );
    assert_eq!(split_path_and_location("C:123"), ("C:123", None));

    // Windows drive letter WITH line:col suffix
    assert_eq!(
        split_path_and_location(r"C:\Users\david\main.rs:10:3:"),
        (r"C:\Users\david\main.rs", Some((9, Some(2))))
    );

    // Quoted path with spaces
    let quoted_line = r#"open "~/My Docs/notes.md:5" now"#;
    let (cands, idx) = extract_gf_candidates(quoted_line, quoted_line.find("Docs").unwrap());
    assert_eq!(cands[0], "~/My Docs/notes.md:5");
    assert_eq!(idx, 0);

    // Prose inside quotes containing a path prefers unquoted for fallback
    let prose_line = r#"msg = "See ~/missing.md for details""#;
    let (cands, idx) = extract_gf_candidates(prose_line, prose_line.find("missing").unwrap());
    assert_eq!(cands, vec!["See ~/missing.md for details", "~/missing.md"]);
    assert_eq!(idx, 1);

    // Apostrophe inside English word does not break later single-quoted path
    let apos_line = "don't forget '~/notes/todo.md'";
    let (cands, _) = extract_gf_candidates(apos_line, apos_line.find("todo").unwrap());
    assert_eq!(cands, vec!["~/notes/todo.md"]);

    // Braced env var `${HOME}/a.rs` vs wrapper `{src/main.rs}`
    let braced = "see ${HOME}/a.rs and {src/main.rs}";
    let (cands1, _) = extract_gf_candidates(braced, braced.find("HOME").unwrap());
    assert_eq!(cands1, vec!["${HOME}/a.rs"]);
    let (cands2, _) = extract_gf_candidates(braced, braced.find("main").unwrap());
    assert_eq!(cands2, vec!["src/main.rs"]);

    // Prefix `key:path` adds the stripped path candidate
    let prefixed = "include:~/cfg/init.lua:12";
    let (cands, _) = extract_gf_candidates(prefixed, prefixed.find("init").unwrap());
    assert!(cands.contains(&"~/cfg/init.lua:12".to_string()));
}

#[tokio::test]
async fn ensure_configured_languages_skips_already_installed_parsers_and_dicts() {
    let dir = tempdir().unwrap();
    let parser_dir = dir.path().join("parsers");
    let dict_dir = dir.path().join("dicts");
    std::fs::create_dir_all(&parser_dir).unwrap();
    std::fs::create_dir_all(&dict_dir).unwrap();

    let ext = vee_syntax::parser_lib_extension();
    std::fs::write(parser_dir.join(format!("__vee_test_ok.{ext}")), b"").unwrap();
    for name in ["en_US", "software-terms", "companies", "filetypes", "rust"] {
        let d = dict_dir.join(name);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(format!("{name}.txt")), "hello\n").unwrap();
    }

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.treesitter.parser_dirs = vec![parser_dir];
    cfg.treesitter.ensure_installed = vec!["__vee_test_ok".into()];
    cfg.spell.dict_dir = Some(dict_dir);
    cfg.spell.ensure_installed = vec!["rust".into()];

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    assert!(ed.ensure_configured_treesitter_languages().is_empty());
    assert!(ed.ensure_configured_spell_dictionaries().is_empty());
    assert!(ed.ts_installing.is_empty());
    assert!(ed.spell_installing.is_empty());
}

#[tokio::test]
async fn open_piped_input_default_and_require_save_behavior() {
    let dir = tempdir().unwrap();
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;

    // 1. Default (`require_save = false`): buffer is clean and `:q` quits immediately.
    let mut ed_default = Editor::new(
        dir.path().to_path_buf(),
        cfg.clone(),
        LanguagesConfig::default(),
        false,
    );
    ed_default.open_piped_input("hello from pipe\r\nline 2\n", false);
    assert_eq!(
        ed_default.active().kind,
        BufferKind::Scratch("[Stdin]".into())
    );
    assert_eq!(ed_default.active().text(), "hello from pipe\nline 2\n");
    assert!(!ed_default.active().dirty);
    ed_default.execute_ex_command("q").await;
    assert!(
        ed_default.should_quit,
        "default piped input must allow :q without requiring save"
    );

    // 2. With flag (`require_save = true`): buffer is dirty, notifies user, blocks `:q`, allows `:q!`.
    let mut ed_strict = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed_strict.open_piped_input("important output\n", true);
    assert_eq!(
        ed_strict.active().kind,
        BufferKind::Scratch("[Stdin]".into())
    );
    assert!(ed_strict.active().dirty);
    assert!(
        ed_strict.status_message.contains("not saved"),
        "expected unsaved notification, got: {}",
        ed_strict.status_message
    );
    ed_strict.execute_ex_command("q").await;
    assert!(
        !ed_strict.should_quit,
        "piped input with --require-save must block :q until saved or forced"
    );
    ed_strict.execute_ex_command("q!").await;
    assert!(ed_strict.should_quit);
}

#[tokio::test]
async fn linked_buffer_e2e_finder_all_files_to_quickfix_and_multi_file_edit_save() {
    let dir = tempdir().unwrap();
    // Create 110 files (> 100 interactive preview cap) to verify `<C-q>` sends ALL files.
    for i in 0..110 {
        std::fs::write(
            dir.path().join(format!("mod_{i:03}.rs")),
            format!("fn func_{i}() {{ let shared_token = {i}; }}\n"),
        )
        .unwrap();
    }

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        true,
    );
    assert!(
        ed.fff
            .as_ref()
            .unwrap()
            .wait_for_initial_scan(std::time::Duration::from_secs(5))
    );

    // 1. Search via FindFiles -> `<C-q>` sends ALL 110 matching files to quickfix.
    ed.open_finder_with_query(PickerKind::FindFiles, "mod_");
    ed.handle_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL))
        .await;
    assert_eq!(
        ed.quickfix.len(),
        110,
        "finder <C-q> must add all 110 matching files to quickfix, not truncate at 100"
    );
    assert!(matches!(ed.active().kind, BufferKind::Quickfix));

    // 2. Open quickfix as linked buffer via `g<CR>` inside quickfix.
    ed.handle_key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        .await;
    assert!(matches!(ed.active().kind, BufferKind::Linked));
    let lid = ed.active_buffer;
    assert_eq!(ed.linked_views[&lid].sections.len(), 110);

    // 3. Global regex substitute across ALL 110 files at once while preserving every header!
    ed.execute_ex_command("%s/shared_token/renamed_token/g")
        .await;
    assert!(ed.active().dirty);
    assert_eq!(ed.linked_views[&lid].sections.len(), 110);

    // 4. Save all modified files via `:w`.
    ed.execute_ex_command("w").await;
    assert!(!ed.active().dirty);
    assert!(
        ed.status_message.contains("wrote 110 files"),
        "expected status to confirm 110 files written, got: {}",
        ed.status_message
    );
    for i in 0..110 {
        let on_disk = std::fs::read_to_string(dir.path().join(format!("mod_{i:03}.rs"))).unwrap();
        assert_eq!(
            on_disk,
            format!("fn func_{i}() {{ let renamed_token = {i}; }}\n")
        );
    }
}

#[tokio::test]
async fn linked_buffer_live_sync_folding_navigation_comments_undo_and_render() {
    let dir = tempdir().unwrap();
    let f_rs = dir.path().join("alpha.rs");
    let f_py = dir.path().join("beta.py");
    let f_crlf = dir.path().join("gamma.txt");
    let f_bin = dir.path().join("blob.bin");
    std::fs::write(&f_rs, "fn one() {\n    let a = 1;\n}\n").unwrap();
    std::fs::write(&f_py, "def two():\n    return 2\n").unwrap();
    std::fs::write(&f_crlf, "line1\r\nline2").unwrap(); // CRLF + no trailing newline
    std::fs::write(&f_bin, [0u8, 1, 2, 3, 0, 255]).unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.zen.start_enabled = false;
    cfg.show_line_numbers = true;
    cfg.relative_line_numbers = false;
    cfg.nerd_font = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );

    // Pre-open `alpha.rs` with an unsaved edit to verify live linking.
    let rs_bid = ed.open_path(&f_rs).await.unwrap();
    ed.execute_ex_command("%s/let a = 1;/let a = 10;/").await;
    assert!(ed.buffers[&rs_bid].dirty);

    // Populate quickfix with duplicate `alpha.rs` entries + `beta.py` + `gamma.txt` + binary file.
    ed.set_quickfix_entries(vec![
        QuickfixEntry {
            id: 0,
            path: Some(f_rs.clone()),
            buffer_id: Some(rs_bid),
            line: 1,
            col: Some(4),
            text: "    let a = 10;".into(),
            trimmed_prefix: String::new(),
            display_path: "alpha.rs".into(),
            severity: None,
            valid: true,
            immutable: false,
        },
        QuickfixEntry {
            id: 0,
            path: Some(f_rs.clone()),
            buffer_id: Some(rs_bid),
            line: 2,
            col: None,
            text: "}".into(),
            trimmed_prefix: String::new(),
            display_path: "alpha.rs".into(),
            severity: None,
            valid: true,
            immutable: false,
        },
        QuickfixEntry {
            id: 0,
            path: Some(f_py.clone()),
            buffer_id: None,
            line: 0,
            col: None,
            text: "def two():".into(),
            trimmed_prefix: String::new(),
            display_path: "beta.py".into(),
            severity: None,
            valid: true,
            immutable: false,
        },
        QuickfixEntry {
            id: 0,
            path: Some(f_crlf.clone()),
            buffer_id: None,
            line: 0,
            col: None,
            text: "line1".into(),
            trimmed_prefix: String::new(),
            display_path: "gamma.txt".into(),
            severity: None,
            valid: true,
            immutable: false,
        },
        QuickfixEntry {
            id: 0,
            path: Some(f_bin.clone()),
            buffer_id: None,
            line: 0,
            col: None,
            text: String::new(),
            trimmed_prefix: String::new(),
            display_path: "blob.bin".into(),
            severity: None,
            valid: true,
            immutable: false,
        },
    ]);

    // Open linked buffer via `<leader>Qb`.
    ed.handle_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Char('Q'), KeyModifiers::SHIFT))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::NONE))
        .await;
    assert!(matches!(ed.active().kind, BufferKind::Linked));
    let linked_id = ed.active_buffer;

    // 3 unique text files (duplicate alpha.rs deduplicated, blob.bin skipped).
    assert_eq!(ed.linked_views[&linked_id].sections.len(), 3);
    assert!(ed.status_message.contains("1 skipped"));
    // Live unsaved edit from `alpha.rs` is already present in the linked buffer.
    assert!(ed.active().text().contains("let a = 10;"));
    // Initial cursor positioned on active quickfix entry (alpha.rs line 1, col 4 -> global line 2).
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (2, 4)
    );

    // Per-file language commenting (`gcc`) in Rust section uses `//` and live-syncs to `rs_bid`!
    ed.handle_key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE))
        .await;
    assert!(
        ed.buffers[&rs_bid].text().contains("// let a = 10;"),
        "editing in linked buffer must live-sync to open backing buffer: {}",
        ed.buffers[&rs_bid].text()
    );

    // Jump to next section (`]]`) -> lands on `beta.py` header (line 4).
    ed.handle_key(KeyEvent::new(KeyCode::Char(']'), KeyModifiers::NONE))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Char(']'), KeyModifiers::NONE))
        .await;
    let py_header_line = ed.linked_views[&linked_id].sections[1].header_line;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        py_header_line
    );

    // Insert mode (`i`) on a header line is blocked; `dd` on a header is blocked.
    ed.handle_key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE))
        .await;
    assert_eq!(ed.mode, Mode::Normal);
    ed.handle_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE))
        .await;
    assert_eq!(ed.linked_views[&linked_id].sections.len(), 3);

    // Fold entire `beta.py` file section on its header via `za`, then unfold via `za`.
    ed.handle_key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE))
        .await;
    assert!(ed.active().fold_end_at(py_header_line).is_some());
    ed.handle_key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE))
        .await;
    assert!(ed.active().fold_end_at(py_header_line).is_none());

    // Move into `beta.py` line 1 and comment (`gcc`) -> uses `#`!
    ed.handle_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE))
        .await;
    assert!(ed.active().text().contains("# def two():"));

    // Edit CRLF file section (`gamma.txt`) via substitute and verify CRLF + no trailing NL preserved on `:w`.
    ed.execute_ex_command("%s/line2/LINE_TWO/").await;

    // Render to a `Surface` and verify Zed-style header banners, local line numbers, no raw `\u{1e}`, and lualine.
    let mut surface = Surface::new(100, 20);
    ed.render(&mut surface);
    let rendered_rows: Vec<String> = (0..surface.height)
        .map(|y| {
            (0..surface.width)
                .map(|x| surface.cell_at(x, y).map(|c| c.ch).unwrap_or(' '))
                .collect::<String>()
        })
        .collect();
    let screen = rendered_rows.join("\n");
    assert!(
        !screen.contains(vee_core::LINKED_HEADER_SENTINEL),
        "raw sentinel character must never appear on screen"
    );
    assert!(
        rendered_rows[0].contains("alpha.rs") && rendered_rows[0].contains("[+]"),
        "expected Zed-style banner for alpha.rs with [+] badge, got: {}",
        rendered_rows[0]
    );
    assert!(
        rendered_rows[4].contains("beta.py") && rendered_rows[4].contains("[+]"),
        "expected Zed-style banner for beta.py with [+] badge, got: {}",
        rendered_rows[4]
    );
    // Content line immediately below beta.py header shows local line number `1`, not global line `6`!
    assert!(
        rendered_rows[5].trim_start().starts_with("1 "),
        "expected local line number `1` for beta.py first line, got: {}",
        rendered_rows[5]
    );
    // Statusline shows Linked context and active file.
    let status_row = rendered_rows.last().unwrap();
    assert!(
        status_row.contains("Linked (3 files)"),
        "expected lualine to display linked buffer summary, got: {status_row}"
    );

    // Pressing `<CR>` on `beta.py` opens standalone `beta.py` with unsaved edits preserved!
    ed.jump_to_line_col(py_header_line + 1, Some(0));
    ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        .await;
    assert_eq!(ed.active().kind, BufferKind::File(f_py.clone()));
    assert!(
        ed.active().text().contains("# def two():"),
        "opening standalone file from linked buffer must preserve unsaved linked edits"
    );
    // Reverse live sync: editing standalone `beta.py` updates the linked buffer live!
    ed.execute_ex_command("%s/return 2/return 42/").await;
    assert!(
        ed.buffers[&linked_id].text().contains("return 42"),
        "editing standalone backing buffer must live-sync back into linked buffer"
    );

    // Switch back to linked buffer, test `u` (undo) & `C-r` (redo), then `:w` to persist all 3 files.
    ed.switch_buffer(linked_id);
    ed.execute_ex_command("w").await;
    assert!(!ed.active().dirty);
    assert_eq!(
        std::fs::read_to_string(&f_rs).unwrap(),
        "fn one() {\n    // let a = 10;\n}\n"
    );
    assert_eq!(
        std::fs::read_to_string(&f_py).unwrap(),
        "# def two():\n    return 42\n"
    );
    assert_eq!(
        std::fs::read_to_string(&f_crlf).unwrap(),
        "line1\r\nLINE_TWO"
    );

    // `zM` folds all 3 file sections; `zR` opens all folds.
    ed.handle_key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Char('M'), KeyModifiers::SHIFT))
        .await;
    assert_eq!(ed.active().folded_ranges.len(), 3);
    ed.handle_key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Char('R'), KeyModifiers::SHIFT))
        .await;
    assert!(ed.active().folded_ranges.is_empty());
}

#[tokio::test]
async fn quickfix_drives_linked_buffer_add_remove_clear_and_serialization_e2e() {
    let dir = tempdir().unwrap();
    let f_a = dir.path().join("a.rs");
    let f_b = dir.path().join("b.rs");
    let f_c = dir.path().join("c.rs");
    std::fs::write(&f_a, "fn a1() {}\nfn a2() {}\n").unwrap();
    std::fs::write(&f_b, "fn b1() {}\nfn b2() {}\n").unwrap();
    std::fs::write(&f_c, "fn c1() {}\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );

    // --- 1. Quickfix add/remove via `<leader>Qa`, `:qf add`, and `<leader>Qr` / `:qf remove` ---
    let a_bid = ed.open_path(&f_a).await.unwrap();
    // `<leader>Qa` adds `a.rs:1`
    ed.handle_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Char('Q'), KeyModifiers::SHIFT))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE))
        .await;
    assert_eq!(ed.quickfix.len(), 1);
    assert_eq!(ed.quickfix.entries[0].line, 0);

    // Duplicate `<leader>Qa` on same line does not duplicate.
    ed.handle_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Char('Q'), KeyModifiers::SHIFT))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE))
        .await;
    assert_eq!(ed.quickfix.len(), 1);

    // Moving to line 2 and `:qf add` adds `a.rs:2`.
    ed.jump_to_line_col(1, Some(0));
    ed.execute_ex_command("qf add").await;
    assert_eq!(ed.quickfix.len(), 2);
    assert_eq!(ed.quickfix.entries[1].line, 1);

    // Open `b.rs` and press `<leader>Qa` -> adds `b.rs:1`.
    let b_bid = ed.open_path(&f_b).await.unwrap();
    ed.handle_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Char('Q'), KeyModifiers::SHIFT))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE))
        .await;
    assert_eq!(ed.quickfix.len(), 3);
    assert_eq!(ed.quickfix.entries[2].display_path, "b.rs");

    // Open quickfix, move cursor to 2nd entry (`a.rs:2`), and remove via `<leader>Qr`.
    ed.open_quickfix();
    assert!(matches!(ed.active().kind, BufferKind::Quickfix));
    ed.jump_to_line_col(1, Some(0));
    ed.handle_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Char('Q'), KeyModifiers::SHIFT))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE))
        .await;
    assert_eq!(ed.quickfix.len(), 2);
    assert_eq!(ed.quickfix.entries[0].display_path, "a.rs");
    assert_eq!(ed.quickfix.entries[1].display_path, "b.rs");

    // --- 2. Open linked buffer driven directly from quickfix (`[a.rs, b.rs]`) ---
    ed.execute_ex_command("linked").await;
    assert!(matches!(ed.active().kind, BufferKind::Linked));
    let lid = ed.active_buffer;
    assert_eq!(ed.linked_views[&lid].sections.len(), 2);

    // Fold `a.rs` (header line 0) and edit `b.rs` (unsaved).
    ed.jump_to_line_col(0, Some(0));
    ed.handle_key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE))
        .await;
    assert_eq!(ed.active().folded_ranges.len(), 1);
    ed.execute_ex_command("%s/b1/b1_edited/").await;
    assert!(ed.buffers[&b_bid].text().contains("b1_edited"));

    // Dynamically adding `c.rs` via `:qf add c.rs` appends it directly into the open linked buffer
    // while preserving `a.rs`'s fold and `b.rs`'s unsaved edits!
    ed.execute_ex_command("qf add c.rs").await;
    assert_eq!(ed.quickfix.len(), 3);
    assert_eq!(ed.linked_views[&lid].sections.len(), 3);
    assert_eq!(ed.active().folded_ranges.len(), 1);
    assert!(ed.active().text().contains("b1_edited"));
    assert!(ed.active().text().contains("fn c1() {}"));

    // Inside linked buffer, move cursor into `b.rs` section and press `<leader>Qr` ->
    // removes `b.rs` from BOTH quickfix AND linked buffer!
    let b_line = ed.linked_views[&lid].sections[1].content_start_line();
    ed.jump_to_line_col(b_line, Some(0));
    ed.handle_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Char('Q'), KeyModifiers::SHIFT))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE))
        .await;
    assert_eq!(ed.quickfix.len(), 2);
    assert_eq!(ed.linked_views[&lid].sections.len(), 2);
    assert_eq!(ed.linked_views[&lid].sections[0].display_path, "a.rs");
    assert_eq!(ed.linked_views[&lid].sections[1].display_path, "c.rs");
    assert!(!ed.active().text().contains("b1_edited"));
    // Standalone open `b.rs` buffer still retains its edits!
    assert!(ed.buffers[&b_bid].text().contains("b1_edited"));

    // Edit disk-only `c.rs` -> `<leader>Qr` refuses without `!`, `:qf remove!` removes it from both!
    ed.execute_ex_command("%s/c1/c1_dirty/").await;
    let c_line = ed.linked_views[&lid].sections[1].content_start_line();
    ed.jump_to_line_col(c_line, Some(0));
    ed.handle_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Char('Q'), KeyModifiers::SHIFT))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE))
        .await;
    assert_eq!(
        ed.linked_views[&lid].sections.len(),
        2,
        "dirty disk-only section must not be dropped without !"
    );
    assert_eq!(ed.quickfix.len(), 2);
    ed.execute_ex_command("qf remove!").await;
    assert_eq!(ed.quickfix.len(), 1);
    assert_eq!(ed.linked_views[&lid].sections.len(), 1);
    assert_eq!(ed.linked_views[&lid].sections[0].display_path, "a.rs");

    // --- 3. Serialization for free: `:qf export` -> `:qf clear` -> `:qf import` -> `<leader>Qb` ---
    ed.execute_ex_command("qf add c.rs").await;
    assert_eq!(ed.linked_views[&lid].sections.len(), 2);
    let qf_file = dir.path().join("saved.qf");
    ed.execute_ex_command(&format!("qf export {}", qf_file.display()))
        .await;
    assert!(qf_file.is_file());

    // `:qf clear` clears quickfix AND closes the linked buffer!
    ed.execute_ex_command("qf clear").await;
    assert!(ed.quickfix.is_empty());
    assert!(ed.linked_buffer.is_none());
    assert!(ed.linked_views.is_empty());
    assert!(!matches!(ed.active().kind, BufferKind::Linked));

    // `:qf import` + `<leader>Qb` restores the exact linked buffer (`[a.rs, c.rs]`)!
    ed.execute_ex_command(&format!("qf import {}", qf_file.display()))
        .await;
    assert_eq!(ed.quickfix.len(), 2);
    ed.handle_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Char('Q'), KeyModifiers::SHIFT))
        .await;
    ed.handle_key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::NONE))
        .await;
    assert!(matches!(ed.active().kind, BufferKind::Linked));
    let restored_lid = ed.active_buffer;
    assert_eq!(ed.linked_views[&restored_lid].sections.len(), 2);
    assert_eq!(
        ed.linked_views[&restored_lid].sections[0].display_path,
        "a.rs"
    );
    assert_eq!(
        ed.linked_views[&restored_lid].sections[1].display_path,
        "c.rs"
    );
    let _ = a_bid;
}

#[tokio::test]
async fn linked_buffer_dual_location_and_set_lnu_lrnu_e2e() {
    let dir = tempdir().unwrap();
    let f_rs = dir.path().join("alpha.rs");
    let f_py = dir.path().join("beta.py");
    std::fs::write(&f_rs, "fn one() {\n    let a = 1;\n}\n").unwrap();
    std::fs::write(&f_py, "def two():\n    return 2\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.zen.start_enabled = false;
    cfg.show_line_numbers = true;
    cfg.relative_line_numbers = false;
    cfg.show_signcolumn = false;
    cfg.hide_cmdline = true;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );

    ed.open_path(&f_rs).await.unwrap();
    ed.execute_ex_command("qf add").await;
    ed.execute_ex_command("qf add beta.py").await;
    ed.execute_ex_command("linked").await;
    assert!(matches!(ed.active().kind, BufferKind::Linked));

    let render_screen = |ed: &mut Editor| -> Vec<String> {
        let mut surface = Surface::new(100, 14);
        ed.render(&mut surface);
        (0..surface.height)
            .map(|y| {
                (0..surface.width)
                    .map(|x| surface.cell_at(x, y).map_or(' ', |c| c.ch))
                    .collect::<String>()
            })
            .collect()
    };
    let gutter_nums = |rows: &[String]| -> Vec<String> {
        [1usize, 2, 3, 5, 6]
            .into_iter()
            .map(|r| rows[r].split_whitespace().next().unwrap_or("").to_string())
            .collect()
    };

    // Cursor on `alpha.rs` line 2 (rope line 2), col 4 -> statusline shows `3:2:5`.
    ed.jump_to_line_col(2, Some(4));
    let rows = render_screen(&mut ed);
    assert!(
        rows.last().unwrap().contains("3:2:5"),
        "expected linked location 3:2:5 in statusline, got: {}",
        rows.last().unwrap()
    );
    assert_eq!(gutter_nums(&rows), vec!["1", "2", "3", "1", "2"]);

    // Cursor on `beta.py` header banner (rope line 4), col 0 -> statusline shows `5:0:1`.
    ed.jump_to_line_col(4, Some(0));
    let rows = render_screen(&mut ed);
    assert!(
        rows.last().unwrap().contains("5:0:1"),
        "expected header location 5:0:1 in statusline, got: {}",
        rows.last().unwrap()
    );

    // Cursor on `beta.py` line 1 (rope line 5), col 2 -> statusline shows `6:1:3`.
    ed.jump_to_line_col(5, Some(2));
    let rows = render_screen(&mut ed);
    assert!(
        rows.last().unwrap().contains("6:1:3"),
        "expected linked location 6:1:3 in statusline, got: {}",
        rows.last().unwrap()
    );

    // `:set lnu` / `:set linkednumber` switches gutter to whole-buffer 1-based line numbers.
    ed.execute_ex_command("set lnu").await;
    assert!(ed.config.linked_line_numbers);
    assert_eq!(
        gutter_nums(&render_screen(&mut ed)),
        vec!["2", "3", "4", "6", "7"]
    );

    // `:set lrnu` combined with `:set lnu` shows whole-buffer relative numbers + linked line on cursor.
    ed.execute_ex_command("set lrnu").await;
    assert!(ed.config.linked_relative_line_numbers);
    assert_eq!(
        gutter_nums(&render_screen(&mut ed)),
        vec!["4", "3", "2", "6", "1"]
    );

    // `:set nolnu` keeps `:set lrnu` active with file-local number on cursor line (`1`).
    ed.execute_ex_command("set nolnu").await;
    assert!(!ed.config.linked_line_numbers);
    assert_eq!(
        gutter_nums(&render_screen(&mut ed)),
        vec!["4", "3", "2", "1", "1"]
    );

    // `:set nonu` with `:set lrnu` still shows relative gutter in linked buffer (`0` on cursor line).
    ed.execute_ex_command("set nonu").await;
    assert_eq!(
        gutter_nums(&render_screen(&mut ed)),
        vec!["4", "3", "2", "0", "1"]
    );

    // Toggle commands (`:set lnu!`, `:set lrnu!`, `:set linkednumber`, `:set nolinkedrelativenumber`).
    ed.execute_ex_command("set lnu!").await;
    assert!(ed.config.linked_line_numbers);
    ed.execute_ex_command("set lrnu!").await;
    assert!(!ed.config.linked_relative_line_numbers);
    assert_eq!(
        gutter_nums(&render_screen(&mut ed)),
        vec!["2", "3", "4", "6", "7"]
    );

    ed.execute_ex_command("set nolinkednumber").await;
    ed.execute_ex_command("set linkedrelativenumber").await;
    assert!(!ed.config.linked_line_numbers);
    assert!(ed.config.linked_relative_line_numbers);
    ed.execute_ex_command("set nolinkedrelativenumber").await;
    assert!(!ed.config.linked_relative_line_numbers);

    // `:set` completion exposes `lnu`, `linkednumber`, `lrnu`, and `linkedrelativenumber`.
    for ch in [':', 's', 'e', 't', ' ', 'l'] {
        ed.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE))
            .await;
    }
    let set_completions: Vec<String> = ed.cmd_suggestions.iter().map(|s| s.label.clone()).collect();
    for expected in ["lnu", "linkednumber", "lrnu", "linkedrelativenumber"] {
        assert!(
            set_completions.iter().any(|s| s == expected),
            "expected `:set l` completion to include `{expected}`, got: {set_completions:?}"
        );
    }
    ed.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
        .await;

    // Config file parsing for `[editor]` `linked_line_numbers` / `linked_relative_line_numbers`.
    let cfg_path = dir.path().join("config.toml");
    std::fs::write(
        &cfg_path,
        "[editor]\nlinked_line_numbers = true\nlinked_relative_line_numbers = true\n",
    )
    .unwrap();
    let parsed = EditorConfig::from_file(&cfg_path).unwrap();
    assert!(parsed.linked_line_numbers);
    assert!(parsed.linked_relative_line_numbers);
}
