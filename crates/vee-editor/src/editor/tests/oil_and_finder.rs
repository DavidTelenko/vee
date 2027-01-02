use super::*;

#[tokio::test]
async fn e2e_oil_directory_manipulation_via_buffer() {
    let dir = tempdir().unwrap();
    std::fs::write(dir.path().join("old.txt"), "hello").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(dir.path()).await.unwrap();
    assert!(matches!(ed.active().kind, BufferKind::Oil(_)));
    assert!(ed.active().text().contains("/001 old.txt"));

    // Edit the oil buffer to rename old.txt -> renamed.txt and create added.rs
    let tx = Transaction::from_changes(vec![Change::new(
        0,
        ed.active().rope.len_chars(),
        "/001 renamed.txt\nadded.rs\n",
    )]);
    ed.apply_tx(tx, "edit oil", Assoc::Before);

    // :w opens confirmation overlay; 'y' executes FS ops!
    ed.execute_ex_command("w").await;
    assert!(ed.pending_oil_ops.is_some());
    ed.handle_key(key('y')).await;

    assert!(!dir.path().join("old.txt").exists());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("renamed.txt")).unwrap(),
        "hello"
    );
    assert!(dir.path().join("added.rs").is_file());
}

#[tokio::test]
async fn e2e_oil_cross_dir_delete_and_paste_moves_file_without_id_collision() {
    let dir = tempdir().unwrap();
    let dir_a = dir.path().join("dir_a");
    let dir_b = dir.path().join("dir_b");
    let above_dir = dir_b.join("above_dir");
    std::fs::create_dir_all(&dir_a).unwrap();
    std::fs::create_dir_all(&above_dir).unwrap();
    std::fs::write(dir_a.join("alpha.txt"), "from alpha").unwrap();
    std::fs::write(above_dir.join("inside.txt"), "inside above dir").unwrap();
    std::fs::write(dir_b.join("other.txt"), "other").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );

    // Open dir_a: line 0 is `../`, line 1 is `/001 alpha.txt`
    let buf_a = ed.open_oil(&dir_a, true).unwrap();
    assert!(ed.active().text().contains("/001 alpha.txt"));

    // Cut `alpha.txt` via `j` then `dd`
    send_keys(&mut ed, &[key('j'), key('d'), key('d')]).await;
    assert!(ed.buffers[&buf_a].dirty);
    assert!(!ed.buffers[&buf_a].text().contains("alpha.txt"));

    // Open dir_b: `above_dir/` MUST NOT collide with `/001`!
    let buf_b = ed.open_oil(&dir_b, true).unwrap();
    assert_ne!(buf_a, buf_b);
    assert!(
        !ed.active().text().contains("/001 above_dir/"),
        "dir_b entries must have globally unique IDs, got:\n{}",
        ed.active().text()
    );

    // Paste `/001 alpha.txt` into dir_b via `p`
    send_keys(&mut ed, &[key('p')]).await;
    assert!(ed.buffers[&buf_b].dirty);
    assert!(ed.active().text().contains("/001 alpha.txt"));

    // Save with `:w` and confirm with `y`
    ed.execute_ex_command("w").await;
    assert!(ed.pending_oil_ops.is_some());
    ed.handle_key(key('y')).await;

    // `alpha.txt` must have been MOVED from dir_a to dir_b (NOT a copy of `above_dir/`!)
    assert!(
        !dir_a.join("alpha.txt").exists(),
        "source file must be moved"
    );
    assert!(
        dir_b.join("alpha.txt").is_file(),
        "destination must be a file, not a dir"
    );
    assert_eq!(
        std::fs::read_to_string(dir_b.join("alpha.txt")).unwrap(),
        "from alpha"
    );
    assert_eq!(
        std::fs::read_to_string(above_dir.join("inside.txt")).unwrap(),
        "inside above dir"
    );
    // Both oil buffers must be marked clean after save
    assert!(
        !ed.buffers[&buf_a].dirty,
        "source oil buffer must be clean after save"
    );
    assert!(
        !ed.buffers[&buf_b].dirty,
        "dest oil buffer must be clean after save"
    );
}

#[tokio::test]
async fn e2e_oil_cross_dir_yank_and_paste_copies_file() {
    let dir = tempdir().unwrap();
    let dir_a = dir.path().join("dir_a");
    let dir_b = dir.path().join("dir_b");
    std::fs::create_dir_all(&dir_a).unwrap();
    std::fs::create_dir_all(&dir_b).unwrap();
    std::fs::write(dir_a.join("beta.txt"), "from beta").unwrap();
    std::fs::create_dir(dir_b.join("existing_dir")).unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );

    // Open dir_a, yank `beta.txt` with `j` then `yy` (source buffer stays unmodified!)
    let buf_a = ed.open_oil(&dir_a, true).unwrap();
    send_keys(&mut ed, &[key('j'), key('y'), key('y')]).await;
    assert!(!ed.buffers[&buf_a].dirty);

    // Open dir_b, paste with `p`
    let buf_b = ed.open_oil(&dir_b, true).unwrap();
    send_keys(&mut ed, &[key('p')]).await;
    assert!(ed.buffers[&buf_b].dirty);

    // Save with `:w` and confirm with `y`
    ed.execute_ex_command("w").await;
    assert!(ed.pending_oil_ops.is_some());
    ed.handle_key(key('y')).await;

    // `beta.txt` must exist in BOTH dir_a and dir_b with identical content
    assert_eq!(
        std::fs::read_to_string(dir_a.join("beta.txt")).unwrap(),
        "from beta"
    );
    assert!(dir_b.join("beta.txt").is_file());
    assert_eq!(
        std::fs::read_to_string(dir_b.join("beta.txt")).unwrap(),
        "from beta"
    );
    assert!(!ed.buffers[&buf_b].dirty);
}

#[tokio::test]
async fn e2e_oil_rename_updates_open_file_buffer_path() {
    let dir = tempdir().unwrap();
    let old_path = dir.path().join("old.rs");
    std::fs::write(&old_path, "fn main() {}").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );

    let file_buf = ed.open_path(&old_path).await.unwrap();
    ed.open_oil(dir.path(), true).unwrap();
    let edited = ed.active().text().replace("old.rs", "renamed.rs");
    let tx = Transaction::from_changes(vec![Change::new(0, ed.active().rope.len_chars(), edited)]);
    ed.apply_tx(tx, "rename", Assoc::Before);
    ed.execute_ex_command("w").await;
    ed.handle_key(key('y')).await;

    let expected = vee_core::path::canonicalize_path(dir.path().join("renamed.rs"));
    assert_eq!(ed.buffers[&file_buf].kind, BufferKind::File(expected));
}

#[tokio::test]
async fn e2e_oil_unsaved_new_entry_shows_signcolumn_icon_and_clears_after_save() {
    let dir = tempdir().unwrap();
    std::fs::write(dir.path().join("existing.rs"), "").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.show_signcolumn = true;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_oil(dir.path(), true).unwrap();

    // Add a new unsaved entry `pending.rs` on line 2 via `j`, `o`, typing, `<Esc>`
    send_keys(
        &mut ed,
        &[
            key('j'),
            key('o'),
            key('p'),
            key('e'),
            key('n'),
            key('d'),
            key('i'),
            key('n'),
            key('g'),
            key('.'),
            key('r'),
            key('s'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            key('k'), // move cursor off line 2 so block cursor doesn't mask style
        ],
    )
    .await;

    let mut surface = Surface::new(60, 10);
    ed.render(&mut surface);
    let sign_before = surface.cell_at(0, 2).unwrap();
    assert_eq!(
        sign_before.ch, '+',
        "unsaved new entry must show '+' signcolumn icon"
    );
    assert_eq!(sign_before.style.fg, ed.theme.git_add.fg);
    let p_x = (1..20)
        .find(|&x| surface.cell_at(x, 2).is_some_and(|c| c.ch == 'p'))
        .expect("expected 'p' of pending.rs rendered on row 2");
    let text_before = surface.cell_at(p_x, 2).unwrap();
    assert_eq!(text_before.style.fg, ed.theme.git_add.fg);
    assert!(text_before.style.italic);

    // Save with `:w` and confirm with `y`
    ed.execute_ex_command("w").await;
    ed.handle_key(key('y')).await;
    assert!(dir.path().join("pending.rs").is_file());

    // After save, `pending.rs` gets an ID and clears the unsaved signcolumn icon & italic highlight
    let mut surface_after = Surface::new(60, 10);
    ed.render(&mut surface_after);
    for row in 0..4 {
        assert_ne!(
            surface_after.cell_at(0, row).unwrap().ch,
            '+',
            "row {row} must not show '+' after save"
        );
    }
}

#[tokio::test]
async fn e2e_oil_copy_move_and_rename_targets_highlight_as_new_entries() {
    let dir = tempdir().unwrap();
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    std::fs::write(dir.path().join("existing.rs"), "fn main() {}\n").unwrap();
    std::fs::write(sub.join("moved.rs"), "fn moved() {}\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.show_signcolumn = true;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_oil(dir.path(), true).unwrap();

    // 1. Copy (`yy` + `p`) `existing.rs` on row 2 -> duplicated line on row 3 must immediately highlight as new
    // Layout: row 0 = "../", row 1 = "/001 sub/", row 2 = "/002 existing.rs"
    send_keys(
        &mut ed,
        &[key('j'), key('j'), key('y'), key('y'), key('p'), key('k')],
    )
    .await;
    let mut surface = Surface::new(60, 10);
    ed.render(&mut surface);
    assert_ne!(
        surface.cell_at(0, 2).unwrap().ch,
        '+',
        "original existing.rs must not show '+'"
    );
    assert_eq!(
        surface.cell_at(0, 3).unwrap().ch,
        '+',
        "duplicated copy target must immediately show '+' in signcolumn"
    );
    let e_x = (1..20)
        .find(|&x| surface.cell_at(x, 3).is_some_and(|c| c.ch == 'e'))
        .expect("expected 'e' of copied existing.rs on row 3");
    let copied_cell = surface.cell_at(e_x, 3).unwrap();
    assert_eq!(copied_cell.style.fg, ed.theme.git_add.fg);
    assert!(copied_cell.style.bold);
    assert!(copied_cell.style.italic);

    // 2. Rename the duplicated line to `copied.rs` -> still highlighted as new
    let buf_text = ed.active().text();
    let mut lines: Vec<String> = buf_text.lines().map(String::from).collect();
    lines[3] = lines[3].replace("existing.rs", "copied.rs");
    ed.active_mut().set_virtual_content(&lines.join("\n"));
    ed.active_mut().dirty = true;
    let mut surface2 = Surface::new(60, 10);
    ed.render(&mut surface2);
    assert_eq!(surface2.cell_at(0, 3).unwrap().ch, '+');

    // 3. Cross-dir paste (cut `moved.rs` from `sub/` and paste into root) -> highlighted as new
    ed.open_oil(&sub, true).unwrap();
    // sub layout: row 0 = "../", row 1 = "/NNN moved.rs"
    send_keys(&mut ed, &[key('j'), key('d'), key('d')]).await;
    ed.open_oil(dir.path(), true).unwrap();
    send_keys(&mut ed, &[key('G'), key('p'), key('k')]).await;
    let mut surface3 = Surface::new(60, 10);
    ed.render(&mut surface3);
    let moved_row = (0..6)
        .find(|&r| {
            let row_str: String = (0..30)
                .filter_map(|x| surface3.cell_at(x, r).map(|c| c.ch))
                .collect();
            row_str.contains("moved.rs")
        })
        .expect("expected moved.rs rendered in root oil buffer");
    assert_eq!(
        surface3.cell_at(0, moved_row).unwrap().ch,
        '+',
        "cross-dir moved.rs must show '+' in signcolumn"
    );

    // 4. Save with `:w` + `y` -> files are created/moved and all `+` highlights clear
    ed.execute_ex_command("w").await;
    ed.handle_key(key('y')).await;
    assert!(dir.path().join("copied.rs").is_file());
    assert!(dir.path().join("moved.rs").is_file());
    assert!(!sub.join("moved.rs").exists());

    let mut surface_after = Surface::new(60, 10);
    ed.render(&mut surface_after);
    for row in 0..6 {
        assert_ne!(
            surface_after.cell_at(0, row).unwrap().ch,
            '+',
            "row {row} must not show '+' after save"
        );
    }
}

#[tokio::test]
async fn e2e_oil_cursor_behavior_matches_normal_buffers() {
    let dir = tempdir().unwrap();
    std::fs::write(dir.path().join("alpha_file.rs"), "").unwrap();
    std::fs::write(dir.path().join("beta_file.rs"), "").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.spider.enabled = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_oil(dir.path(), true).unwrap();

    // Append an unsaved entry without `/NNN ` prefix:
    // Line 0: `../` (prefix 0)
    // Line 1: `/001 alpha_file.rs` (prefix 5)
    // Line 2: `/002 beta_file.rs` (prefix 5)
    // Line 3: `new_entry_long.rs` (prefix 0)
    let len = ed.active().rope.len_chars();
    ed.apply_tx(
        Transaction::from_changes(vec![Change::insert(len, "\nnew_entry_long.rs")]),
        "append new",
        Assoc::Before,
    );
    // Place cursor at line 1, visible col 0 (`'a'`, raw col 5)
    let pos_l1 = ed.active().rope.line_to_char(1) + 5;
    ed.active_mut().cursors = CursorSet::single(Cursor::point(pos_l1));

    // 1. Move right 4 chars to visible col 4 (`'a'` in `alpha`, raw col 9)
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Right, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Right, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Right, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Right, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (1, 9)
    );

    // 2. Press `k` to short line `../` (clamps to col 2 `'/'`), then `j` back to line 1:
    //    `sticky_col` must be preserved so we return to visible col 4 (raw col 9)!
    send_keys(&mut ed, &[key('k')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (0, 2)
    );
    send_keys(&mut ed, &[key('j')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (1, 9),
        "sticky_col must be preserved across short line `../`"
    );

    // 3. Press `j` -> line 2 (`/002 beta_file.rs` vis col 4 = raw col 9),
    //    then `j` -> line 3 (`new_entry_long.rs`, prefix 0): must land at visible col 4 (raw col 4, NOT 9)!
    send_keys(&mut ed, &[key('j'), key('j')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (3, 4),
        "vertical motion across different prefix lengths must preserve visible column"
    );

    // 4. Press `k` back to line 2 -> visible col 4 (raw col 9), then `0` -> visible col 0 (raw col 5)
    send_keys(&mut ed, &[key('k'), key('0')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (2, 5)
    );

    // 5. `b` at start of visible filename on line 2 must cross to previous line's last word (`rs` on line 1),
    //    NOT get trapped in `/002 `!
    send_keys(&mut ed, &[key('b')]).await;
    let (b_line, b_col) = ed
        .active()
        .cursor_line_col(ed.active().cursors.primary().head);
    assert_eq!(
        b_line, 1,
        "`b` at start of visible filename must move to previous line"
    );
    assert!(b_col >= 5);

    // 6. `F1` must ignore the concealed `1` in `/001 ` and leave cursor untouched
    let before_f = ed.active().cursors.primary().head;
    send_keys(&mut ed, &[key('F'), key('1')]).await;
    assert_eq!(
        ed.active().cursors.primary().head,
        before_f,
        "`F1` must not match inside concealed `/001 ` prefix"
    );

    // 7. `d0` and `X` must NEVER delete into the concealed `/001 ` prefix
    //    Move to `'p'` (raw col 7 in `/001 alpha_file.rs`), press `d0` -> deletes `al`, keeps `/001 `
    let p_pos = ed.active().rope.line_to_char(1) + 7;
    ed.active_mut().cursors = CursorSet::single(Cursor::point(p_pos));
    send_keys(&mut ed, &[key('d'), key('0')]).await;
    assert!(
        ed.active()
            .rope
            .line(1)
            .to_string()
            .starts_with("/001 pha_file.rs"),
        "`d0` must stop at visible filename start, got: {}",
        ed.active().rope.line(1)
    );
    // Pressing `X` at start of visible filename must be a no-op (not eat `/001 `)
    send_keys(&mut ed, &[key('X')]).await;
    assert!(
        ed.active()
            .rope
            .line(1)
            .to_string()
            .starts_with("/001 pha_file.rs"),
        "`X` at start of visible filename must not eat `/001 ` prefix"
    );
}

#[tokio::test]
async fn e2e_oil_concealed_id_clamps_cursor_and_protects_prefix() {
    let dir = tempdir().unwrap();
    std::fs::write(dir.path().join("alpha.rs"), "fn main() {}").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(dir.path()).await.unwrap();

    // Line 0 is `../`, line 1 is `/001 alpha.rs`.
    // Moving down (`j`) clamps cursor onto 'a' (col 5), past the concealed `/001 ` prefix.
    send_keys(&mut ed, &[key('j')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (1, 5)
    );

    // Pressing `0` keeps cursor clamped at col 5 (start of visible filename)
    send_keys(&mut ed, &[key('0')]).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (1, 5)
    );

    // Entering insert mode and pressing Backspace does NOT eat the concealed `/001 ` prefix;
    // typing `my_` prefixes the filename cleanly -> `/001 my_alpha.rs`
    send_keys(
        &mut ed,
        &[
            key('i'),
            KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
            key('m'),
            key('y'),
            key('_'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert!(ed.active().text().contains("/001 my_alpha.rs"));
}

#[tokio::test]
async fn e2e_oil_insert_backspace_deletes_empty_lines() {
    let dir = tempdir().unwrap();
    std::fs::write(dir.path().join("alpha.rs"), "fn main() {}").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(dir.path()).await.unwrap();

    let initial_text = ed.active().text();
    let initial_lines = ed.active().rope.len_lines();

    // Move to `/001 alpha.rs`, open two empty lines below in insert mode, then backspace them away.
    send_keys(
        &mut ed,
        &[
            key('j'),
            key('o'),
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.mode, Mode::Insert);
    assert_eq!(ed.active().rope.len_lines(), initial_lines + 2);

    // Two backspaces remove both empty lines and return cursor to end of `/001 alpha.rs`.
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), initial_text);
}

#[tokio::test]
async fn e2e_oil_tilde_sets_workspace_root() {
    let dir = tempdir().unwrap();
    let sub = dir.path().join("subdir");
    std::fs::create_dir(&sub).unwrap();
    std::fs::write(sub.join("inside.rs"), "fn hi() {}").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&sub).await.unwrap();

    // Press `~` (with SHIFT modifier as terminals emit) in oil buffer to set cwd/root
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Char('~'), KeyModifiers::SHIFT)],
    )
    .await;
    assert_eq!(ed.workspace_root, vee_core::path::canonicalize_path(&sub));
    assert!(!ed.active().dirty);
    assert!(ed.status_message.starts_with("root: "));
}

#[tokio::test]
async fn e2e_finder_preview_has_syntax_highlighting_and_fast_large_file_preview() {
    let dir = tempdir().unwrap();
    let big_file = dir.path().join("big.rs");
    let mut content = String::with_capacity(50_000 * 50);
    for i in 0..50_000 {
        content.push_str(&format!(
            "pub fn func_{i}(x: usize) -> usize {{ x + {i} }}\n"
        ));
    }
    std::fs::write(&big_file, &content).unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&big_file).await.unwrap();

    // Measure opening buffers picker filtered to `big.rs`
    let t0 = std::time::Instant::now();
    ed.open_finder_with_query(PickerKind::Buffers, "big.rs");
    let first_ms = t0.elapsed().as_secs_f64() * 1000.0;

    // Second refresh with same selected item hits preview cache
    let t1 = std::time::Instant::now();
    ed.update_finder_results();
    let cached_ms = t1.elapsed().as_secs_f64() * 1000.0;

    match &ed.overlay {
        Some(Overlay::Finder {
            preview_lines,
            preview_highlights,
            preview_start_line,
            ..
        }) => {
            assert_eq!(preview_lines.len(), 50);
            assert_eq!(*preview_start_line, Some(0));
            if ed.syntax_registry.is_parser_installed("rust") {
                assert!(
                    !preview_highlights.is_empty(),
                    "expected Tree-sitter syntax highlights in finder preview"
                );
                assert!(
                    preview_highlights
                        .iter()
                        .any(|h| h.capture.starts_with("keyword")),
                    "expected Rust keyword highlight in preview"
                );
            }
        }
        other => panic!("expected Finder overlay, got {other:?}"),
    }
    // Even in debug builds on a 50k-line file, bounded streaming preview + 50-line parse is fast.
    // Allow extra headroom on Windows debug builds where parallel test runs contend with DLL loading/AV.
    let max_first_ms = if cfg!(all(windows, debug_assertions)) {
        1000.0
    } else {
        250.0
    };
    assert!(
        first_ms < max_first_ms,
        "preview load+highlight took {first_ms:.2}ms"
    );
    assert!(
        cached_ms < 20.0,
        "cached preview refresh took {cached_ms:.2}ms"
    );
}

#[tokio::test]
async fn e2e_finder_ctrl_backspace_deletes_word() {
    let dir = tempdir().unwrap();
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_finder_with_query(PickerKind::Buffers, "foo/bar baz_qux");

    // Ctrl+Backspace deletes `baz_qux`
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Backspace, KeyModifiers::CONTROL)],
    )
    .await;
    let prompt = |ed: &Editor| match &ed.overlay {
        Some(Overlay::Finder { prompt, .. }) => prompt.clone(),
        _ => panic!("expected Finder overlay"),
    };
    assert_eq!(prompt(&ed), "foo/bar ");

    // Ctrl+H (legacy terminal Ctrl+Backspace) deletes `bar `
    send_keys(&mut ed, &[ctrl('h')]).await;
    assert_eq!(prompt(&ed), "foo/");

    // Ctrl+W deletes `/`
    send_keys(&mut ed, &[ctrl('w')]).await;
    assert_eq!(prompt(&ed), "foo");

    // Ctrl+U clears the prompt
    send_keys(&mut ed, &[ctrl('u')]).await;
    assert_eq!(prompt(&ed), "");
}

#[tokio::test]
async fn e2e_fff_live_grep_cycles_regex_mode_with_shift_tab() {
    let dir = tempdir().unwrap();
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_finder(PickerKind::LiveGrep);

    let hint = |ed: &Editor| match &ed.overlay {
        Some(Overlay::Finder { prompt_hint, .. }) => prompt_hint.clone().unwrap_or_default(),
        _ => panic!("expected Finder overlay"),
    };
    assert_eq!(hint(&ed), "<S-Tab> plain");

    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT)],
    )
    .await;
    assert_eq!(hint(&ed), "<S-Tab> regex");

    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT)],
    )
    .await;
    assert_eq!(hint(&ed), "<S-Tab> fuzzy");

    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT)],
    )
    .await;
    assert_eq!(hint(&ed), "<S-Tab> plain");
}

#[tokio::test]
async fn e2e_cursor_popup_preview_hunk_anchors_on_cursor_and_dismisses_on_move() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    vee_git::run_git(root, &["init", "-b", "main"]).unwrap();
    vee_git::run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
    vee_git::run_git(root, &["config", "user.name", "Vee Test"]).unwrap();

    let file = root.join("demo.rs");
    std::fs::write(&file, "line1\nline2\nline3\nline4\n").unwrap();
    vee_git::run_git(root, &["add", "demo.rs"]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "init"]).unwrap();
    // Modify line 2 to create a git hunk
    std::fs::write(&file, "line1\nline2_modified\nline3\nline4\n").unwrap();

    let mut ed = Editor::new(
        root.to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();

    // Move to line 2 (index 1) where the hunk is
    ed.handle_key(key('j')).await;
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        1
    );

    // Trigger `<leader>gp` (preview hunk)
    ed.handle_key(key(' ')).await;
    ed.handle_key(key('g')).await;
    ed.handle_key(key('p')).await;

    let popup = ed
        .cursor_popup
        .as_ref()
        .expect("expected GitHunkPreview cursor popup");
    assert_eq!(popup.kind, CursorPopupKind::GitHunkPreview);
    assert!(!popup.focused);
    let pbuf = &ed.buffers[&popup.buffer_id];
    assert!(pbuf.text().contains("-line2"));
    assert!(pbuf.text().contains("+line2_modified"));
    assert!(
        !pbuf.highlights.is_empty(),
        "hunk preview should have diff syntax highlights"
    );

    // Render and verify it appears right below cursor row (row 1 -> box starts at row 2)
    let mut surface = Surface::new(80, 20);
    ed.render(&mut surface);
    let row2: String = (0..80).map(|x| surface.cell_at(x, 2).unwrap().ch).collect();
    assert!(
        row2.contains("Git Hunk Preview"),
        "expected popup border anchored at row 2 below cursor, got: {row2}"
    );

    // Moving cursor (`j`) immediately dismisses the popup AND still moves cursor to line 3
    ed.handle_key(key('j')).await;
    assert!(
        ed.cursor_popup.is_none(),
        "cursor popup should auto-dismiss when cursor moves"
    );
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        2
    );
}

#[tokio::test]
async fn e2e_oil_reports_duplicate_and_existing_entries_immediately_on_save() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(root.join("exists.txt"), "hello").unwrap();
    std::fs::write(root.join(".secret"), "shh").unwrap();

    let mut ed = Editor::new(
        root.to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    ed.open_oil(root, true).unwrap();
    // Create a file externally after Oil opened so it isn't in the buffer
    std::fs::write(root.join("external.txt"), "shh").unwrap();

    // Append a valid new file plus duplicate `dup.txt` twice
    let base_text = ed.active().text();
    ed.active_mut().rope =
        ropey::Rope::from_str(&format!("{base_text}\nvalid_new.txt\ndup.txt\ndup.txt"));
    ed.execute_ex_command("w").await;
    assert!(
        ed.pending_oil_ops.is_none(),
        "duplicate entries must abort and not queue pending_oil_ops"
    );
    match &ed.overlay {
        Some(Overlay::Confirm { title, lines }) => {
            assert!(
                title.contains("aborted"),
                "expected aborted oil confirm title, got: {title}"
            );
            let joined = lines.join("\n");
            assert!(
                joined.contains("duplicate"),
                "expected duplicate error inside oil operations window, got: {joined}"
            );
        }
        other => panic!("expected Overlay::Confirm error window, got: {other:?}"),
    }
    assert!(
        ed.status_message.contains("duplicate"),
        "expected immediate duplicate status error, got: {}",
        ed.status_message
    );
    // Pressing 'y' on the aborted error window must dismiss it and execute NOTHING
    ed.handle_key(key('y')).await;
    assert!(ed.overlay.is_none());
    assert!(!root.join("dup.txt").exists());
    assert!(
        !root.join("valid_new.txt").exists(),
        "entire batch must be aborted until duplicate is resolved"
    );

    // Try creating `external.txt` which already exists on disk alongside `valid_new.txt`
    ed.active_mut().rope =
        ropey::Rope::from_str(&format!("{base_text}\nvalid_new.txt\nexternal.txt"));
    ed.execute_ex_command("w").await;
    assert!(
        ed.pending_oil_ops.is_none(),
        "existing file must abort and not queue pending_oil_ops"
    );
    match &ed.overlay {
        Some(Overlay::Confirm { lines, .. }) => {
            let joined = lines.join("\n");
            assert!(
                joined.contains("already exists"),
                "expected already exists error inside oil operations window, got: {joined}"
            );
        }
        other => panic!("expected Overlay::Confirm error window, got: {other:?}"),
    }
    assert!(
        ed.status_message.contains("already exists"),
        "expected immediate already exists error, got: {}",
        ed.status_message
    );
    ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        .await;
    assert!(ed.overlay.is_none());
    assert!(!root.join("valid_new.txt").exists());

    // Once the conflict is resolved, :w queues operations and 'y' applies them
    ed.active_mut().rope = ropey::Rope::from_str(&format!("{base_text}\nvalid_new.txt"));
    ed.execute_ex_command("w").await;
    assert!(ed.pending_oil_ops.is_some());
    assert!(matches!(ed.overlay, Some(Overlay::Confirm { .. })));
    ed.handle_key(key('y')).await;
    assert!(root.join("valid_new.txt").exists());
}

#[tokio::test]
async fn e2e_oil_blocks_entering_uncreated_file_or_dir() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(root.join("real.txt"), "hello").unwrap();

    let mut ed = Editor::new(
        root.to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    let oil_id = ed.open_oil(root, true).unwrap();

    // Add an uncreated file and an uncreated directory to the Oil buffer (without :w)
    let base_text = ed.active().text();
    let edited = format!("{base_text}\nnot_created.rs\nnew_dir/");
    ed.active_mut().rope = ropey::Rope::from_str(&edited);

    // Move cursor to `not_created.rs`
    let uncreated_line = edited.lines().position(|l| l == "not_created.rs").unwrap();
    let ch = ed.active().rope.line_to_char(uncreated_line);
    ed.active_mut().cursors = CursorSet::single(Cursor::point(ch));

    // Pressing <CR>, `l`, and <C-s> must stay in Oil and report an error
    ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        .await;
    assert_eq!(ed.active_buffer, oil_id);
    assert!(ed.status_message.contains("does not exist"));

    ed.handle_key(key('l')).await;
    assert_eq!(ed.active_buffer, oil_id);
    assert!(ed.status_message.contains("does not exist"));

    let win_count_before = ed.windows.window_count();
    ed.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL))
        .await;
    assert_eq!(ed.active_buffer, oil_id);
    assert_eq!(ed.windows.window_count(), win_count_before);

    // Move cursor to `new_dir/` -> also blocked
    let new_dir_line = edited.lines().position(|l| l == "new_dir/").unwrap();
    let dch = ed.active().rope.line_to_char(new_dir_line);
    ed.active_mut().cursors = CursorSet::single(Cursor::point(dch));
    ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        .await;
    assert_eq!(ed.active_buffer, oil_id);
    assert!(ed.status_message.contains("does not exist"));

    // Move cursor to `real.txt` -> opens normally
    let real_line = edited
        .lines()
        .position(|l| l.ends_with("real.txt"))
        .unwrap();
    let rch = ed.active().rope.line_to_char(real_line);
    ed.active_mut().cursors = CursorSet::single(Cursor::point(rch));
    ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        .await;
    assert_ne!(ed.active_buffer, oil_id);
    assert!(matches!(ed.active().kind, BufferKind::File(_)));
}

#[tokio::test]
async fn e2e_oil_disables_hl_navigation_in_multicursor_and_visual_modes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(root.join("alpha.txt"), "a").unwrap();
    std::fs::write(root.join("beta.txt"), "b").unwrap();

    // Include explicit [keys.oil] h/l mappings (like runtime/config/keymaps.toml)
    let cfg: EditorConfig = toml::from_str(
        r#"
        [keys.oil]
        l = "oil_select"
        h = "oil_parent"
        "#,
    )
    .unwrap();

    let mut ed = Editor::new(root.to_path_buf(), cfg, LanguagesConfig::default(), false);
    let oil_id = ed.open_oil(root, true).unwrap();
    let text = ed.active().text();
    let l1 = text.lines().position(|l| l.ends_with("alpha.txt")).unwrap();
    let l2 = text.lines().position(|l| l.ends_with("beta.txt")).unwrap();
    let c1 = ed.active().rope.line_to_char(l1) + 5; // on 'a' of alpha.txt
    let c2 = ed.active().rope.line_to_char(l2) + 5; // on 'b' of beta.txt

    // 1. Multicursor mode: `l` and `h` must move both cursors, NOT open/close Oil
    ed.active_mut().cursors =
        CursorSet::from_cursors(vec![Cursor::point(c1), Cursor::point(c2)], 0);
    ed.handle_key(key('l')).await;
    assert_eq!(
        ed.active_buffer, oil_id,
        "l in multicursor must stay in Oil"
    );
    assert_eq!(ed.active().cursors.cursors()[0].head, c1 + 1);
    assert_eq!(ed.active().cursors.cursors()[1].head, c2 + 1);

    ed.handle_key(key('h')).await;
    assert_eq!(
        ed.active_buffer, oil_id,
        "h in multicursor must stay in Oil"
    );
    assert_eq!(ed.active().cursors.cursors()[0].head, c1);
    assert_eq!(ed.active().cursors.cursors()[1].head, c2);

    // 2. Visual mode: `l` and `h` must extend/shrink selection, NOT open/close Oil
    ed.active_mut().cursors = CursorSet::single(Cursor::point(c1));
    ed.handle_key(key('v')).await;
    assert_eq!(ed.mode, Mode::Visual);
    ed.handle_key(key('l')).await;
    assert_eq!(
        ed.active_buffer, oil_id,
        "l in visual mode must stay in Oil"
    );
    assert_eq!(ed.active().cursors.primary().head, c1 + 1);
    ed.handle_key(key('h')).await;
    assert_eq!(
        ed.active_buffer, oil_id,
        "h in visual mode must stay in Oil"
    );
    assert_eq!(ed.active().cursors.primary().head, c1);

    // Exit visual mode -> single-cursor Normal `l` opens alpha.txt again
    ed.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
        .await;
    assert_eq!(ed.mode, Mode::Normal);
    ed.handle_key(key('l')).await;
    assert_ne!(ed.active_buffer, oil_id);
    assert!(matches!(ed.active().kind, BufferKind::File(_)));
}

#[tokio::test]
async fn e2e_oil_archive_browse_unpack_and_pack() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let pkg = root.join("pkg");
    std::fs::create_dir_all(pkg.join("sub")).unwrap();
    std::fs::write(pkg.join("readme.md"), "# Hello\n").unwrap();
    std::fs::write(pkg.join("sub/lib.rs"), "pub fn ok() {}\n").unwrap();

    let mut ed = Editor::new(
        root.to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    ed.open_oil(root, true).unwrap();

    // 1. Move cursor onto `pkg/` and archive it as `.tar.gz` via `:OilArchive tar.gz`
    let text = ed.active().text();
    let pkg_line = text.lines().position(|l| l.ends_with("pkg/")).unwrap();
    let pch = ed.active().rope.line_to_char(pkg_line);
    ed.active_mut().cursors = CursorSet::single(Cursor::point(pch));
    ed.execute_ex_command("oil archive tar.gz").await;
    assert!(root.join("pkg.tar.gz").is_file());
    assert!(ed.active().text().contains("pkg.tar.gz"));

    // 2. Press `<CR>` on `pkg.tar.gz` -> opens virtual ArchiveView!
    let text2 = ed.active().text();
    let arc_line = text2
        .lines()
        .position(|l| l.ends_with("pkg.tar.gz"))
        .unwrap();
    let ach = ed.active().rope.line_to_char(arc_line);
    ed.active_mut().cursors = CursorSet::single(Cursor::point(ach));
    ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        .await;
    assert!(ed.archive_views.contains_key(&ed.active_buffer));
    assert!(ed.active().text().contains("pkg/"));

    // 3. Descend into `pkg/` -> `sub/` -> open `lib.rs` inside the archive
    ed.handle_key(key('j')).await; // on `/001 pkg/`
    ed.handle_key(key('l')).await; // enter `pkg/`
    assert!(ed.active().text().contains("sub/"));
    assert!(ed.active().text().contains("readme.md"));

    let sub_line = ed
        .active()
        .text()
        .lines()
        .position(|l| l.ends_with("sub/"))
        .unwrap();
    let sch = ed.active().rope.line_to_char(sub_line);
    ed.active_mut().cursors = CursorSet::single(Cursor::point(sch));
    ed.handle_key(key('l')).await; // enter `pkg/sub/`
    assert!(ed.active().text().contains("lib.rs"));

    let rs_line = ed
        .active()
        .text()
        .lines()
        .position(|l| l.ends_with("lib.rs"))
        .unwrap();
    let rch = ed.active().rope.line_to_char(rs_line);
    ed.active_mut().cursors = CursorSet::single(Cursor::point(rch));
    ed.handle_key(key('l')).await; // open `lib.rs` from archive
    assert_eq!(ed.active().text(), "pub fn ok() {}\n");

    // 4. Return to Oil root, remove `pkg/`, and unpack `pkg.tar.gz` via `<leader>7u`
    std::fs::remove_dir_all(&pkg).unwrap();
    ed.open_oil(root, true).unwrap();
    let text3 = ed.active().text();
    let arc_line3 = text3
        .lines()
        .position(|l| l.ends_with("pkg.tar.gz"))
        .unwrap();
    let ach3 = ed.active().rope.line_to_char(arc_line3);
    ed.active_mut().cursors = CursorSet::single(Cursor::point(ach3));
    send_keys(&mut ed, &[key(' '), key('7'), key('u')]).await;
    assert!(root.join("pkg/pkg/sub/lib.rs").is_file());
}

#[tokio::test]
async fn e2e_hop_in_oil_aligns_labels_with_visible_filenames() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(root.join("alpha_file.rs"), "").unwrap();
    std::fs::write(root.join("beta_file.rs"), "").unwrap();

    let mut ed = Editor::new(
        root.to_path_buf(),
        EditorConfig::default(),
        LanguagesConfig::default(),
        false,
    );
    ed.open_oil(root, true).unwrap();

    // Render once without hop to locate exact screen column of 'a' in `alpha_file.rs`
    let mut base_surface = vee_ui::Surface::new(80, 20);
    ed.render(&mut base_surface);
    let alpha_line = ed
        .active()
        .text()
        .lines()
        .position(|l| l.ends_with("alpha_file.rs"))
        .expect("expected alpha_file.rs line in oil buffer");
    let base_row: String = (0..80)
        .map(|x| base_surface.cell_at(x, alpha_line as u16).unwrap().ch)
        .collect();
    let alpha_byte_idx = base_row
        .find("alpha_file.rs")
        .expect("expected alpha_file.rs rendered in oil surface");
    let alpha_screen_x = base_row[..alpha_byte_idx].chars().count() as u16;
    let file_screen_x = alpha_screen_x + 6; // 'f' in `alpha_file.rs`

    // 1. Trigger `sl` (hop lines) -> label must render directly on 'a' (not shifted +5 right)
    send_keys(&mut ed, &[key('s'), key('l')]).await;
    let sl_label = ed
        .hop
        .as_ref()
        .expect("expected active hop session")
        .targets
        .iter()
        .find(|t| t.line == alpha_line)
        .expect("expected hop target on alpha_file.rs line")
        .label
        .clone();
    let mut hop_surface = vee_ui::Surface::new(80, 20);
    ed.render(&mut hop_surface);
    assert_eq!(
        hop_surface
            .cell_at(alpha_screen_x, alpha_line as u16)
            .unwrap()
            .ch,
        sl_label.chars().next().unwrap(),
        "hop line label in oil must align with first visible char of filename, not offset by concealed /001 prefix"
    );
    ed.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
        .await;

    // 2. Trigger `sd` (hop word) -> must NOT target concealed `/001 ` prefix, and 'f' label must sit on 'f'
    send_keys(&mut ed, &[key('s'), key('d')]).await;
    let hop = ed.hop.as_ref().expect("expected active hop word session");
    assert!(
        hop.targets
            .iter()
            .filter(|t| t.line == alpha_line)
            .all(|t| t.col >= 5),
        "hop word must not generate targets inside concealed /001 prefix"
    );
    let f_target = hop
        .targets
        .iter()
        .find(|t| t.line == alpha_line && t.col == 5 + 6)
        .expect("expected hop word target on 'f' of alpha_file.rs")
        .label
        .clone();
    let mut word_surface = vee_ui::Surface::new(80, 20);
    ed.render(&mut word_surface);
    assert_eq!(
        word_surface
            .cell_at(file_screen_x, alpha_line as u16)
            .unwrap()
            .ch,
        f_target.chars().next().unwrap(),
        "hop word label for 'f' must render directly on 'f'"
    );
}

#[tokio::test]
async fn e2e_gf_fff_fallback_unique_and_multi_match() {
    let dir = tempdir().unwrap();
    let nested_a = dir.path().join("pkg_a").join("src");
    let nested_b = dir.path().join("pkg_b").join("src");
    std::fs::create_dir_all(&nested_a).unwrap();
    std::fs::create_dir_all(&nested_b).unwrap();

    let unique = nested_a.join("unique_gf_target.rs");
    std::fs::write(&unique, "fn a() {}\nfn b() {}\nfn c() {}\n").unwrap();
    let dup_a = nested_a.join("shared_mod.rs");
    let dup_b = nested_b.join("shared_mod.rs");
    std::fs::write(&dup_a, "line1\nline2_a\nline3_a\n").unwrap();
    std::fs::write(&dup_b, "line1\nline2_b\nline3_b\n").unwrap();

    let notes = dir.path().join("notes.txt");
    std::fs::write(&notes, "unique_gf_target.rs:2:4\nshared_mod.rs:3:2\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        true,
    );
    if let Some(fff) = &ed.fff {
        assert!(fff.wait_for_initial_scan(std::time::Duration::from_secs(5)));
    }
    let notes_id = ed.open_path(&notes).await.unwrap();

    // 1. Unique fff fallback auto-opens nested file and jumps to `:2:4` (0-based 1, 3)
    send_keys(&mut ed, &[key('g'), key('f')]).await;
    assert!(ed.finder.is_none());
    assert!(
        ed.active()
            .kind
            .file_path()
            .is_some_and(|p| paths_match(p, &unique)),
        "expected {}, got {:?}",
        unique.display(),
        ed.active().kind
    );
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (1, 3)
    );

    // 2. Multiple fff matches open FindFiles picker pre-populated with query and apply `:3:2` on Enter
    ed.switch_buffer(notes_id);
    send_keys(&mut ed, &[key('2'), key('G'), key('0'), key('g'), key('f')]).await;
    let session = ed
        .finder
        .as_ref()
        .expect("expected FindFiles picker to open for multiple matches");
    assert_eq!(session.kind, PickerKind::FindFiles);
    assert_eq!(ed.buffers[&session.prompt_buf].text(), "shared_mod.rs");
    assert!(session.filtered.len() >= 2);
    assert_eq!(session.pending_location, Some((2, Some(1))));

    // Pressing Enter opens selected file and jumps to line 3 col 2 (0-based 2, 1)
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)],
    )
    .await;
    assert!(ed.finder.is_none());
    let opened = ed.active().kind.file_path().expect("expected file buffer");
    assert!(paths_match(opened, &dup_a) || paths_match(opened, &dup_b));
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head),
        (2, 1)
    );
}

#[tokio::test]
async fn e2e_oil_updates_on_edit_reload_external_creation_switch_and_save() {
    let dir = tempdir().unwrap();
    let existing = dir.path().join("mid.txt");
    std::fs::write(&existing, "hello\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    let oil_id = ed.open_oil(dir.path(), true).unwrap();
    assert!(ed.active().text().contains("mid.txt"));

    // Move cursor onto `mid.txt` so we can verify cursor preservation across refreshes
    let mid_line = ed
        .active()
        .text()
        .lines()
        .position(|l| l.ends_with("mid.txt"))
        .unwrap();
    let mid_pos = ed.active().rope.line_to_char(mid_line)
        + Editor::oil_line_prefix_len(&ed.active().rope, mid_line);
    ed.active_mut().cursors = CursorSet::single(Cursor::point(mid_pos));

    // 1. Create a file externally (alphabetically before `mid.txt`): `:e` refreshes clean oil
    //    buffer and keeps cursor on `mid.txt`.
    std::fs::write(dir.path().join("aaa_new.txt"), "new\n").unwrap();
    ed.execute_ex_command("e").await;
    assert!(ed.active().text().contains("aaa_new.txt"));
    assert!(ed.active().text().contains("mid.txt"));
    assert!(!ed.active().dirty);
    let cur_line = ed
        .active()
        .rope
        .char_to_line(ed.active().cursors.primary().head);
    assert!(
        ed.active()
            .rope
            .line(cur_line)
            .to_string()
            .trim_end()
            .ends_with("mid.txt"),
        "cursor should stay on mid.txt after oil refresh"
    );

    // 2. Dirty oil buffer: `:e` refuses with `add !`, external check does not clobber edits,
    //    and `:e!` force-reloads from disk.
    send_keys(
        &mut ed,
        &[
            key('o'),
            key('d'),
            key('r'),
            key('a'),
            key('f'),
            key('t'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ],
    )
    .await;
    assert!(ed.active().dirty);
    std::fs::write(dir.path().join("bbb_created.txt"), "b\n").unwrap();

    ed.execute_ex_command("e").await;
    assert!(ed.status_message.contains("add !"));
    assert!(ed.active().text().contains("draft"));
    assert!(!ed.active().text().contains("bbb_created.txt"));

    ed.check_external_modifications(true);
    assert!(ed.active().text().contains("draft"));
    assert!(!ed.active().text().contains("bbb_created.txt"));

    ed.execute_ex_command("e!").await;
    assert!(!ed.active().dirty);
    assert!(ed.active().text().contains("bbb_created.txt"));
    assert!(!ed.active().text().contains("draft"));

    // 3. External creation while clean oil buffer is active is picked up by FocusGained /
    //    `:checktime` (`check_external_modifications(true)`).
    std::fs::write(dir.path().join("ccc_focus.txt"), "c\n").unwrap();
    ed.set_terminal_focused(false);
    ed.set_terminal_focused(true);
    assert!(ed.active().text().contains("ccc_focus.txt"));

    // 4. Switching away to a file buffer, creating a new file externally, and switching back
    //    via `switch_buffer` immediately refreshes the clean oil buffer.
    ed.open_path(&existing).await.unwrap();
    assert_ne!(ed.active_buffer, oil_id);
    std::fs::write(dir.path().join("ddd_switch.txt"), "d\n").unwrap();
    ed.switch_buffer(oil_id);
    assert!(ed.active().text().contains("ddd_switch.txt"));

    // 5. Creating and saving a new file from inside vee (`:e` + `:w`) immediately refreshes
    //    the open clean oil buffer for that directory.
    let saved_in_vee = dir.path().join("eee_from_vee.txt");
    ed.execute_ex_command(&format!("e {}", saved_in_vee.display()))
        .await;
    ed.execute_ex_command("w").await;
    assert!(
        ed.buffers[&oil_id].text().contains("eee_from_vee.txt"),
        "clean oil buffer should refresh immediately when a new file is saved in its dir"
    );
}

#[tokio::test]
async fn e2e_finder_skips_binary_previews_handles_home_refusal_and_cleans_temp_buffers() {
    let dir = tempdir().unwrap();
    let bin_file = dir.path().join("blob.bin");
    let extless_png = dir.path().join(".face");
    let text_file = dir.path().join("hello.rs");
    std::fs::write(&bin_file, b"\x7fELF\x02\x01\x01\x00\x00\x00\x00\x00").unwrap();
    std::fs::write(&extless_png, b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR").unwrap();
    std::fs::write(&text_file, "fn main() {}\n").unwrap();

    // 1. Binary files in finder preview show clean notice with zero mojibake / syntax highlights
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg.clone(),
        LanguagesConfig::default(),
        true,
    );
    if let Some(fff) = &ed.fff {
        assert!(fff.wait_for_initial_scan(std::time::Duration::from_secs(5)));
    }

    let buf_count_before = ed.buffers.len();
    ed.open_finder_with_query(PickerKind::FindFiles, "blob.bin");
    assert!(ed.finder.is_some());
    if let Some(Overlay::Finder {
        preview_lines,
        preview_highlights,
        ..
    }) = &ed.overlay
    {
        assert!(
            preview_lines
                .first()
                .is_some_and(|l| l.contains("Binary file")),
            "expected binary preview notice, got: {preview_lines:?}"
        );
        assert!(preview_highlights.is_empty());
    } else {
        panic!("expected Finder overlay");
    }

    // Closing finder purges temporary prompt/results/preview buffers
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    assert!(ed.finder.is_none());
    assert_eq!(ed.buffers.len(), buf_count_before);

    // 2. Home directory (`~`) and filesystem root (`/`) both initialize cleanly without refusal
    if let Some(home) = crate::config::home_dir() {
        let mut home_ed = Editor::new(home, cfg.clone(), LanguagesConfig::default(), true);
        assert!(
            home_ed.fff.is_some(),
            "home directory ~ must be supported by finder: {:?}",
            home_ed.fff_init_error
        );
        assert!(home_ed.fff_init_error.is_none());
        home_ed.open_finder(PickerKind::FindFiles);
        assert!(
            home_ed.finder.is_some(),
            "finder must open cleanly in home directory ~"
        );
        send_keys(
            &mut home_ed,
            &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)],
        )
        .await;

        // Moving workspace root to a project directory keeps fff active
        home_ed.set_workspace_root(dir.path().to_path_buf());
        assert!(home_ed.fff.is_some());
        assert!(home_ed.fff_init_error.is_none());
    }

    #[cfg(unix)]
    {
        let mut root_ed = Editor::new(PathBuf::from("/"), cfg, LanguagesConfig::default(), true);
        assert!(
            root_ed.fff.is_some(),
            "filesystem root / must be supported by finder: {:?}",
            root_ed.fff_init_error
        );
        assert!(root_ed.fff_init_error.is_none());
        root_ed.open_finder(PickerKind::FindFiles);
        assert!(
            root_ed.finder.is_some(),
            "finder must open cleanly in filesystem root /"
        );
        send_keys(
            &mut root_ed,
            &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)],
        )
        .await;
    }
}

#[tokio::test]
async fn e2e_oil_delete_removes_file_dir_nested_buffers_from_history_and_jumplist() {
    let dir = tempdir().unwrap();
    let keep_file = dir.path().join("keep.txt");
    let dead_file = dir.path().join("dead.txt");
    let dead_dir = dir.path().join("dead_dir");
    let nested_sub = dead_dir.join("sub");
    let nested_file = nested_sub.join("deep.txt");
    std::fs::create_dir_all(&nested_sub).unwrap();
    std::fs::write(&keep_file, "keep\n").unwrap();
    std::fs::write(&dead_file, "dead\n").unwrap();
    std::fs::write(&nested_file, "deep\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );

    let keep_id = ed.open_path(&keep_file).await.unwrap();
    let dead_file_id = ed.open_path(&dead_file).await.unwrap();
    let dead_dir_id = ed.open_oil(&dead_dir, true).unwrap();
    let nested_sub_id = ed.open_oil(&nested_sub, true).unwrap();
    let nested_file_id = ed.open_path(&nested_file).await.unwrap();
    // Also display `dead_file` in a split window to verify split cleanup
    ed.window_split(
        SplitDirection::Vertical,
        SplitPlacement::After,
        Some(dead_file_id),
    );
    let root_oil_id = ed.open_oil(dir.path(), true).unwrap();

    // Remove `dead.txt` and `dead_dir/` lines from the root Oil buffer
    let filtered: Vec<String> = ed
        .active()
        .text()
        .lines()
        .filter(|l| !l.contains("dead.txt") && !l.contains("dead_dir"))
        .map(String::from)
        .collect();
    ed.active_mut().set_virtual_content(&filtered.join("\n"));
    ed.active_mut().dirty = true;

    ed.execute_ex_command("w").await;
    assert!(ed.pending_oil_ops.is_some());
    send_keys(&mut ed, &[key('y')]).await;

    assert!(!dead_file.exists());
    assert!(!dead_dir.exists());
    assert!(keep_file.exists());

    // All buffers for deleted entries (file, dir, nested dir, nested file) must be purged
    let dead_ids = [dead_file_id, dead_dir_id, nested_sub_id, nested_file_id];
    for id in dead_ids {
        assert!(
            !ed.buffers.contains_key(&id),
            "dead buffer {id:?} still exists"
        );
        assert!(!ed.oil_views.contains_key(&id));
        assert!(ed.jumplist.iter().all(|&(b, _)| b != id));
        assert!(ed.buffer_history.iter().all(|&b| b != id));
        assert!(!ed.windows.is_buffer_visible(id));
    }
    assert!(ed.buffers.contains_key(&keep_id));
    assert!(ed.buffers.contains_key(&root_oil_id));

    // Navigating back/forward via both Alt+o/i (jump stack) and Ctrl+o/i (buffer stack)
    // must never revisit any dead buffer.
    let alt = |c: char| KeyEvent::new(KeyCode::Char(c), KeyModifiers::ALT);
    for _ in 0..6 {
        send_keys(&mut ed, &[alt('o')]).await;
        assert!(!dead_ids.contains(&ed.active_buffer));
    }
    for _ in 0..6 {
        send_keys(&mut ed, &[alt('i')]).await;
        assert!(!dead_ids.contains(&ed.active_buffer));
    }
    for _ in 0..6 {
        send_keys(&mut ed, &[ctrl('o')]).await;
        assert!(!dead_ids.contains(&ed.active_buffer));
    }
    for _ in 0..6 {
        send_keys(&mut ed, &[ctrl('i')]).await;
        assert!(!dead_ids.contains(&ed.active_buffer));
    }
}

#[tokio::test]
async fn gx_in_oil_buffer_resolves_files_with_spaces_dirs_and_ignores_unsaved() {
    let dir = tempfile::tempdir().unwrap();
    let file_spaces = dir.path().join("my report.pdf");
    let subdir = dir.path().join("docs");
    std::fs::write(&file_spaces, "pdf").unwrap();
    std::fs::create_dir(&subdir).unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_oil(dir.path(), true).unwrap();

    // Oil special buffer binds `gx` -> KeyAction::OpenExternal
    let g = crate::config::keymap::KeyCombo::new(
        crossterm::event::KeyCode::Char('g'),
        crossterm::event::KeyModifiers::NONE,
    );
    let x = crate::config::keymap::KeyCombo::new(
        crossterm::event::KeyCode::Char('x'),
        crossterm::event::KeyModifiers::NONE,
    );
    let oil_spec = ed
        .special_buffers
        .get(vee_core::SpecialBufferType::Oil)
        .unwrap();
    assert_eq!(
        oil_spec.normal_keymap().lookup(&[g, x]),
        crate::config::keymap::LookupResult::Matched(
            crate::config::keymap::KeyAction::OpenExternal
        )
    );

    // Locate `my report.pdf` line and verify resolve_gx_target returns its full path
    let text = ed.active().text();
    let file_line = text
        .lines()
        .position(|l| l.contains("my report.pdf"))
        .expect("file entry in oil");
    let pos = ed.active().rope.line_to_char(file_line);
    ed.active_mut().cursors = vee_core::CursorSet::single(vee_core::Cursor::point(pos));
    let resolved = ed
        .resolve_gx_target(None)
        .expect("gx should resolve file with spaces in oil");
    assert_eq!(
        std::path::Path::new(&resolved).canonicalize().unwrap(),
        file_spaces.canonicalize().unwrap()
    );

    // Locate `docs/` directory line and verify resolve_gx_target returns its full path
    let dir_line = text
        .lines()
        .position(|l| l.contains("docs/"))
        .expect("dir entry in oil");
    let dir_pos = ed.active().rope.line_to_char(dir_line);
    ed.active_mut().cursors = vee_core::CursorSet::single(vee_core::Cursor::point(dir_pos));
    let resolved_dir = ed
        .resolve_gx_target(None)
        .expect("gx should resolve directory in oil");
    assert_eq!(
        std::path::Path::new(&resolved_dir).canonicalize().unwrap(),
        subdir.canonicalize().unwrap()
    );

    // Unsaved new line in oil buffer returns None
    let append_idx = ed.active().rope.len_chars();
    ed.active_mut().rope.insert(append_idx, "unsaved_new.txt\n");
    let new_line = ed.active().rope.len_lines().saturating_sub(2);
    let new_pos = ed.active().rope.line_to_char(new_line);
    ed.active_mut().cursors = vee_core::CursorSet::single(vee_core::Cursor::point(new_pos));
    assert_eq!(ed.resolve_gx_target(None), None);
}

#[tokio::test]
async fn ex_new_save_relative_path_allows_returning_to_oil_parent() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );

    // Start from oil, create a new buffer with `:new`, save with relative `:w created.txt`
    ed.open_oil(dir.path(), true).unwrap();
    ed.execute_ex_command("new").await;
    ed.active_mut().rope = ropey::Rope::from_str("brand new file\n");
    ed.active_mut().dirty = true;
    ed.execute_ex_command("w created.txt").await;

    let expected_path = normalize_lexical_path(dir.path().join("created.txt"));
    assert!(expected_path.exists());
    assert_eq!(ed.active().kind, BufferKind::File(expected_path));

    // Pressing `-` (open_oil_parent_of_active) must return to the parent oil directory
    // with `created.txt` present and selected.
    ed.open_oil_parent_of_active();
    assert!(
        matches!(&ed.active().kind, BufferKind::Oil(_)),
        "expected oil buffer after navigating to parent from newly saved file, got {:?}",
        ed.active().kind
    );
    let cur_line = ed
        .active()
        .rope
        .line(
            ed.active()
                .rope
                .char_to_line(ed.active().cursors.primary().head),
        )
        .to_string();
    assert!(
        cur_line.contains("created.txt"),
        "expected cursor on created.txt in oil buffer, got line: {cur_line:?}"
    );
}

#[tokio::test]
async fn e2e_open_image_from_oil_and_finder_supported_and_unsupported_terminals() {
    const SAMPLE_PNG: [u8; 77] = [
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 16, 0, 0, 0, 8, 8,
        2, 0, 0, 0, 127, 20, 232, 192, 0, 0, 0, 20, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192,
        64, 18, 34, 77, 245, 168, 6, 34, 17, 0, 36, 198, 127, 129, 222, 74, 125, 162, 0, 0, 0, 0,
        73, 69, 78, 68, 174, 66, 96, 130,
    ];

    let dir = tempdir().unwrap();
    let img_path = dir.path().join("banner.png");
    let txt_path = dir.path().join("notes.txt");
    std::fs::write(&img_path, SAMPLE_PNG).unwrap();
    std::fs::write(&txt_path, "hello\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;

    // 1. Supported terminal (Ghostty / Kitty Graphics Protocol)
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg.clone(),
        LanguagesConfig::default(),
        true,
    );
    ed.set_image_capabilities(TerminalCapabilities::kitty(false, Some("ghostty".into())));
    if let Some(fff) = &ed.fff {
        assert!(fff.wait_for_initial_scan(std::time::Duration::from_secs(5)));
    }

    // Open Oil and select `banner.png` with `<CR>`
    ed.open_oil(dir.path(), true).unwrap();
    let oil_text = ed.active().text();
    let img_line = oil_text
        .lines()
        .position(|l| l.contains("banner.png"))
        .expect("banner.png entry in Oil");
    let pos = ed.active().rope.line_to_char(img_line);
    ed.active_mut().cursors = CursorSet::single(Cursor::point(pos));
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)],
    )
    .await;

    assert!(
        matches!(&ed.active().kind, BufferKind::Image(p) if p == &img_path),
        "expected BufferKind::Image, got {:?}",
        ed.active().kind
    );
    assert!(
        ed.active().text().is_empty(),
        "live image canvas must be clean"
    );
    assert!(ed.status_message.contains("PNG 16×8"));

    // Render emits a Kitty placement request and clean canvas (no '~' tilde)
    let mut surface = Surface::new(80, 24);
    let cursor = ed.render(&mut surface);
    assert!(cursor.is_none(), "live image canvas hides text cursor");
    assert_ne!(surface.cell_at(0, 1).unwrap().ch, '~');
    assert_eq!(ed.image_placements().len(), 1);
    assert_eq!(ed.image_placements()[0].path, img_path);
    assert_eq!(ed.image_placements()[0].zoom, 1.0);

    // Zoom in (`+`), zoom out (`_`), reset (`0`), reload (`r`), and `gx` target
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Char('+'), KeyModifiers::NONE)],
    )
    .await;
    ed.render(&mut surface);
    assert!((ed.image_placements()[0].zoom - 1.25).abs() < 1e-4);

    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Char('_'), KeyModifiers::NONE)],
    )
    .await;
    ed.render(&mut surface);
    assert!((ed.image_placements()[0].zoom - 1.0).abs() < 1e-4);

    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Char('+'), KeyModifiers::NONE)],
    )
    .await;
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Char('0'), KeyModifiers::NONE)],
    )
    .await;
    ed.render(&mut surface);
    assert!((ed.image_placements()[0].zoom - 1.0).abs() < 1e-4);

    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE)],
    )
    .await;
    assert_eq!(ed.take_image_invalidations(), vec![img_path.clone()]);
    assert_eq!(
        ed.resolve_gx_target(None).as_deref(),
        Some(vee_core::path::display_path(&img_path).as_str())
    );

    // Modal popup suppresses underlying image placements so text overlays are never occluded
    ed.set_popup_overlay("Info", vec!["hello".into()]);
    ed.render(&mut surface);
    assert!(ed.image_placements().is_empty());
    ed.overlay = None;

    // Pressing `-` from an image buffer returns to Oil with the image selected
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Char('-'), KeyModifiers::NONE)],
    )
    .await;
    assert!(matches!(ed.active().kind, BufferKind::Oil(_)));
    let (cur_line, _) = ed
        .active()
        .cursor_line_col(ed.active().cursors.primary().head);
    assert!(
        ed.active()
            .rope
            .line(cur_line)
            .to_string()
            .contains("banner.png")
    );

    // Open `banner.png` from Fuzzy Finder -> live preview placement while open, opens image on `<CR>`
    ed.open_finder_with_query(PickerKind::FindFiles, "banner.png");
    ed.render(&mut surface);
    assert_eq!(ed.image_placements().len(), 1);
    assert_eq!(ed.image_placements()[0].key, u64::MAX);
    assert_eq!(ed.image_placements()[0].path, img_path);
    if let Some(Overlay::Finder { preview_lines, .. }) = &ed.overlay {
        assert!(
            preview_lines
                .first()
                .is_some_and(|l| l.contains("PNG 16×8")),
            "expected PNG metadata in finder preview, got: {preview_lines:?}"
        );
    } else {
        panic!("expected Finder overlay");
    }
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)],
    )
    .await;
    assert!(matches!(&ed.active().kind, BufferKind::Image(p) if p == &img_path));

    // 2. Unsupported terminal (e.g. alacritty/foot): opens clean info view with ZERO placements
    let mut ed_unsup = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed_unsup.set_image_capabilities(TerminalCapabilities::unsupported());
    ed_unsup.open_path(&img_path).await.unwrap();
    assert!(matches!(&ed_unsup.active().kind, BufferKind::Image(p) if p == &img_path));
    let info_text = ed_unsup.active().text();
    assert!(info_text.contains("PNG · 16×8"), "got: {info_text}");
    assert!(
        info_text.contains("does not support image rendering"),
        "got: {info_text}"
    );
    ed_unsup.render(&mut surface);
    assert!(
        ed_unsup.image_placements().is_empty(),
        "unsupported terminals must never emit image placements"
    );
}

#[tokio::test]
async fn e2e_svg_preview_command_alt_o_i_live_reload_and_cleanup() {
    let dir = tempfile::tempdir().unwrap();
    let svg_path = dir.path().join("badge.svg");
    std::fs::write(
        &svg_path,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20">
            <rect width="40" height="20" fill="#ff5500"/>
        </svg>"##,
    )
    .unwrap();
    let txt_path = dir.path().join("notes.txt");
    std::fs::write(&txt_path, "plain text\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.spell.enabled = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.set_image_capabilities(TerminalCapabilities {
        protocol: vee_image::GraphicsProtocol::Kitty,
        in_tmux: false,
        unicode_placeholders: false,
        terminal_name: Some("kitty".into()),
    });

    // 1. `:svg <Tab>` completes `preview`
    ed.handle_key(KeyEvent::new(KeyCode::Char(':'), KeyModifiers::NONE))
        .await;
    for ch in "svg ".chars() {
        ed.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE))
            .await;
    }
    assert!(
        ed.cmd_suggestions.iter().any(|s| s.label == "preview"),
        "expected `preview` suggestion for `:svg `, got {:?}",
        ed.cmd_suggestions
    );
    ed.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
        .await;

    // 2. Non-SVG buffer reports an error and does not switch buffers
    let txt_id = ed.open_path(&txt_path).await.unwrap();
    ed.execute_ex_command("svg preview").await;
    assert_eq!(ed.active_buffer, txt_id);
    assert!(
        ed.status_message.contains("not an SVG"),
        "got: {}",
        ed.status_message
    );

    // 3. Open SVG file and run `:svg preview` -> temporary Image buffer with rendered PNG
    let svg_id = ed.open_path(&svg_path).await.unwrap();
    ed.execute_ex_command("svg preview").await;
    let preview_id = ed.active_buffer;
    assert_ne!(preview_id, svg_id);
    let temp_png = match &ed.active().kind {
        BufferKind::Image(p) => p.clone(),
        other => panic!("expected BufferKind::Image, got {other:?}"),
    };
    assert!(temp_png.is_file(), "rendered temp PNG must exist on disk");
    let info = ed.image_infos.get(&preview_id).expect("image info stored");
    assert_eq!(info.format_name, "SVG");
    assert_eq!(info.width, 512);
    assert_eq!(info.height, 256);

    // Render emits a Kitty placement for the rendered PNG and displays `[svg preview]`
    let mut surface = Surface::new(100, 30);
    ed.render(&mut surface);
    assert_eq!(ed.image_placements().len(), 1);
    assert_eq!(ed.image_placements()[0].path, temp_png);

    // 4. Alt+o / Alt+i navigates normally between SVG source and temporary preview buffer
    let alt_o = KeyEvent::new(KeyCode::Char('o'), KeyModifiers::ALT);
    let alt_i = KeyEvent::new(KeyCode::Char('i'), KeyModifiers::ALT);
    send_keys(&mut ed, &[alt_o]).await;
    assert_eq!(ed.active_buffer, svg_id, "Alt+o must return to SVG source");
    send_keys(&mut ed, &[alt_i]).await;
    assert_eq!(
        ed.active_buffer, preview_id,
        "Alt+i must return to SVG preview buffer"
    );

    // 5. Unsaved in-memory edit to SVG source updates the preview on `r` reload (reusing buffer)
    send_keys(&mut ed, &[alt_o]).await;
    let updated_svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="30" height="30">
        <circle cx="15" cy="15" r="10" fill="#00aa88"/>
    </svg>"##;
    let len = ed.active().rope.len_chars();
    ed.apply_tx(
        Transaction::from_changes(vec![Change::new(0, len, updated_svg)]),
        "edit svg",
        Assoc::Before,
    );
    send_keys(&mut ed, &[alt_i, key('r')]).await;
    assert_eq!(ed.active_buffer, preview_id);
    let updated_info = ed.image_infos.get(&preview_id).unwrap();
    assert_eq!(updated_info.width, 512);
    assert_eq!(updated_info.height, 512);

    // 6. Deleting preview buffer (`:bd`) removes the temporary PNG file from disk
    ed.execute_ex_command("bd").await;
    assert!(
        !temp_png.exists(),
        "temp SVG preview PNG must be cleaned up on :bd"
    );
    assert!(!ed.svg_preview_sources.contains_key(&preview_id));

    // 7. Explicit `:svg preview badge.svg` works directly from another buffer
    ed.switch_buffer(txt_id);
    ed.execute_ex_command("svg preview badge.svg").await;
    assert!(matches!(ed.active().kind, BufferKind::Image(_)));
    let preview2_png = match &ed.active().kind {
        BufferKind::Image(p) => p.clone(),
        _ => unreachable!(),
    };
    assert!(preview2_png.is_file());
    // Dropping Editor cleans up remaining temp PNGs automatically
    drop(ed);
    assert!(
        !preview2_png.exists(),
        "temp SVG preview PNG must be cleaned up when Editor is dropped"
    );
}

#[tokio::test]
async fn alt_o_and_oil_parent_on_deleted_file_opens_pwd() {
    let dir = tempfile::tempdir().unwrap();
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    let file = sub.join("ephemeral.txt");
    std::fs::write(&file, "hello\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_oil(&sub, true).unwrap();
    let file_id = ed.open_path(&file).await.unwrap();
    assert_eq!(ed.active_buffer, file_id);

    // Delete both the file and its parent directory externally.
    std::fs::remove_file(&file).unwrap();
    std::fs::remove_dir(&sub).unwrap();

    // Pressing Alt+o (`jump_back`) must exit the dead buffer into pwd (`workspace_root`).
    let alt_o = KeyEvent::new(KeyCode::Char('o'), KeyModifiers::ALT);
    send_keys(&mut ed, &[alt_o]).await;
    let canon_root = vee_core::path::canonicalize_path(dir.path());
    assert_eq!(
        ed.active().kind,
        BufferKind::Oil(canon_root.clone()),
        "Alt+o on deleted file should open pwd in Oil"
    );

    // Switching back to the deleted file buffer and invoking open_oil_parent_of_active also opens pwd.
    ed.activate_buffer_without_history(file_id, false);
    ed.open_oil_parent_of_active();
    assert_eq!(
        ed.active().kind,
        BufferKind::Oil(canon_root),
        "open_oil_parent_of_active on deleted file should open pwd in Oil"
    );
}

#[tokio::test]
async fn alt_o_on_moved_file_opens_new_parent_directory() {
    let dir = tempfile::tempdir().unwrap();
    let dir_a = dir.path().join("dir_a");
    let dir_b = dir.path().join("dir_b");
    std::fs::create_dir(&dir_a).unwrap();
    std::fs::create_dir(&dir_b).unwrap();
    let old_path = dir_a.join("moved.txt");
    let new_path = dir_b.join("moved.txt");
    std::fs::write(&old_path, "content\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    // Open from dir_a's oil buffer so jumplist has oil(dir_a) -> file(dir_a/moved.txt)
    ed.open_oil(&dir_a, true).unwrap();
    let file_id = ed.open_path(&old_path).await.unwrap();
    assert_eq!(ed.active_buffer, file_id);

    // Move the file on disk and apply Oil's update_moved_buffers
    std::fs::rename(&old_path, &new_path).unwrap();
    ed.update_moved_buffers(&[vee_oil::FsOp::Rename {
        from: old_path.clone(),
        to: new_path.clone(),
    }]);

    // Pressing Alt+o in the moved file buffer must open dir_b (the new parent directory),
    // with `moved.txt` selected.
    let alt_o = KeyEvent::new(KeyCode::Char('o'), KeyModifiers::ALT);
    send_keys(&mut ed, &[alt_o]).await;
    let canon_b = vee_core::path::canonicalize_path(&dir_b);
    assert_eq!(
        ed.active().kind,
        BufferKind::Oil(canon_b),
        "Alt+o on moved file should open its new parent directory"
    );
    let cur_line = ed
        .active()
        .rope
        .line(
            ed.active()
                .rope
                .char_to_line(ed.active().cursors.primary().head),
        )
        .to_string();
    assert!(
        cur_line.contains("moved.txt"),
        "expected cursor on moved.txt in new parent oil buffer, got: {cur_line:?}"
    );
}

#[tokio::test]
async fn finder_bracketed_paste_inserts_atomically() {
    let dir = tempfile::tempdir().unwrap();
    let f1 = dir.path().join("alpha_target_file.rs");
    let f2 = dir.path().join("beta_other.rs");
    std::fs::write(&f1, "fn alpha() {}\n").unwrap();
    std::fs::write(&f2, "fn beta() {}\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&f1).await.unwrap();
    ed.open_path(&f2).await.unwrap();
    ed.open_finder(PickerKind::Buffers);

    // Paste a string with trailing newline atomically via handle_paste
    ed.handle_paste("alpha_target\n".to_string());
    let prompt = match &ed.overlay {
        Some(Overlay::Finder { prompt, .. }) => prompt.clone(),
        other => panic!("expected Overlay::Finder, got {other:?}"),
    };
    assert_eq!(prompt, "alpha_target");
    let session = ed.finder.as_ref().unwrap();
    assert_eq!(session.filtered.len(), 1);
    assert!(session.filtered[0].display.contains("alpha_target_file.rs"));
}

#[tokio::test]
async fn finder_find_files_debounces_and_runs_async_search() {
    let dir = tempfile::tempdir().unwrap();
    let f1 = dir.path().join("unique_needle_file.rs");
    let f2 = dir.path().join("other_plain.rs");
    std::fs::write(&f1, "fn needle() {}\n").unwrap();
    std::fs::write(&f2, "fn other() {}\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        true,
    );
    if let Some(fff) = &ed.fff {
        assert!(fff.wait_for_initial_scan(std::time::Duration::from_secs(5)));
    }
    ed.open_finder(PickerKind::FindFiles);

    // 1. Typing immediately updates prompt in Overlay::Finder without synchronously running search.
    send_keys(
        &mut ed,
        &[key('n'), key('e'), key('e'), key('d'), key('l'), key('e')],
    )
    .await;
    let prompt = match &ed.overlay {
        Some(Overlay::Finder { prompt, .. }) => prompt.clone(),
        other => panic!("expected Overlay::Finder, got {other:?}"),
    };
    assert_eq!(prompt, "needle");
    assert!(
        ed.finder
            .as_ref()
            .unwrap()
            .search_debounce_deadline
            .is_some(),
        "typing in FindFiles must schedule a debounced search"
    );
    assert!(ed.has_pending_async_work());

    // 2. Once debounce elapses, poll_finder_search dispatches async search and applies results.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        ed.poll_finder_search();
        let s = ed.finder.as_ref().unwrap();
        if s.search_debounce_deadline.is_none() && !s.search_in_flight {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for async finder search"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let s = ed.finder.as_ref().unwrap();
    assert!(!s.filtered.is_empty());
    assert!(s.filtered[0].display.contains("unique_needle_file.rs"));

    // 3. Clearing and typing a new query followed immediately by <Enter> (before debounce expires)
    //    flushes synchronously and opens `other_plain.rs`.
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL),
            key('o'),
            key('t'),
            key('h'),
            key('e'),
            key('r'),
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
        ],
    )
    .await;
    assert!(ed.finder.is_none());
    assert_eq!(
        ed.active().kind,
        BufferKind::File(vee_core::path::canonicalize_path(&f2))
    );
}

#[tokio::test]
async fn zoxide_auto_detect_registers_leader_sz_and_changes_cwd() {
    let dir = tempdir().unwrap();
    let proj_a = dir.path().join("alpha_project");
    let proj_b = dir.path().join("beta_workspace");
    #[cfg(unix)]
    let missing_dir = dir.path().join("deleted_old_dir");
    std::fs::create_dir_all(proj_a.join("src")).unwrap();
    std::fs::write(proj_a.join("Cargo.toml"), "[package]\n").unwrap();
    std::fs::create_dir_all(&proj_b).unwrap();
    std::fs::write(proj_b.join("README.md"), "# beta\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.which_key.delay_ms = 0;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg.clone(),
        LanguagesConfig::default(),
        false,
    );

    // 1. When zoxide is NOT detected, `<leader>sz` is not bound and does not appear in which-key.
    ed.set_zoxide_binary(None);
    assert!(!ed.zoxide_installed());
    send_keys(&mut ed, &[key(' '), key('s')]).await;
    let wk_without = ed.active_which_key().expect("expected <leader>s which-key");
    assert!(
        !wk_without.items.iter().any(|it| it.key == "z"),
        "expected no `z` binding when zoxide is absent, got: {:?}",
        wk_without.items
    );
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;

    ed.execute_ex_command("finder zoxide").await;
    assert!(ed.finder.is_none());
    assert!(ed.status_message.contains("not installed"));

    // 2. With a mock zoxide executable, `<leader>sz` is auto-registered & shown in which-key.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mock_zoxide = dir.path().join("mock-zoxide");
        let script = format!(
            "#!/bin/sh\nif [ \"$1\" = \"query\" ]; then\n  printf '950.0 %s\\n420.5 %s\\n10.0 %s\\n' '{}' '{}' '{}'\nfi\n",
            proj_a.display(),
            proj_b.display(),
            missing_dir.display(),
        );
        std::fs::write(&mock_zoxide, script).unwrap();
        std::fs::set_permissions(&mock_zoxide, std::fs::Permissions::from_mode(0o755)).unwrap();

        ed.set_zoxide_binary(Some(mock_zoxide));
        assert!(ed.zoxide_installed());

        send_keys(&mut ed, &[key(' '), key('s')]).await;
        let wk_with = ed.active_which_key().expect("expected <leader>s which-key");
        assert!(
            wk_with
                .items
                .iter()
                .any(|it| it.key == "z" && it.desc == "Zoxide"),
            "expected `z: Zoxide` in which-key, got: {:?}",
            wk_with.items
        );

        // Complete `<leader>sz` to open the Zoxide fuzzy finder.
        send_keys(&mut ed, &[key('z')]).await;
        let sess = ed.finder.as_ref().expect("expected Zoxide finder open");
        assert_eq!(sess.kind, PickerKind::Zoxide);
        assert_eq!(sess.filtered.len(), 3);
        assert_eq!(sess.filtered[0].path.as_deref(), Some(proj_a.as_path()));

        // Verify directory preview and trailing `/` path for directory devicon.
        match &ed.overlay {
            Some(Overlay::Finder {
                title,
                results,
                preview_lines,
                ..
            }) => {
                assert_eq!(title, "Zoxide");
                assert!(
                    results[0].path.as_deref().is_some_and(|p| p.ends_with('/')),
                    "expected trailing slash for directory icon: {:?}",
                    results[0].path
                );
                assert!(
                    preview_lines.iter().any(|l| l == "src/"),
                    "expected live directory preview, got: {preview_lines:?}"
                );
            }
            other => panic!("expected Overlay::Finder, got {other:?}"),
        }

        // Filter to `beta` and press Enter -> changes workspace_root to proj_b.
        send_keys(
            &mut ed,
            &[
                key('b'),
                key('e'),
                key('t'),
                key('a'),
                KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            ],
        )
        .await;
        assert!(ed.finder.is_none());
        assert_eq!(
            ed.workspace_root,
            vee_core::path::canonicalize_path(&proj_b)
        );
        assert!(ed.status_message.contains("Directory changed to"));

        // Selecting a stale/deleted zoxide directory must NOT change workspace_root.
        let before_root = ed.workspace_root.clone();
        send_keys(
            &mut ed,
            &[
                key(' '),
                key('s'),
                key('z'),
                key('d'),
                key('e'),
                key('l'),
                key('e'),
                key('t'),
                key('e'),
                key('d'),
                KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.workspace_root, before_root);
        assert!(ed.status_message.contains("Directory not found"));

        // 3. User `"<leader>sz" = "no_op"` override still wins even when zoxide is installed.
        let mut cfg_noop: EditorConfig = toml::from_str(
            r#"
[keys.normal]
"<leader>sz" = "no_op"
"#,
        )
        .unwrap();
        cfg_noop.which_key.delay_ms = 0;
        ed.apply_config(cfg_noop, LanguagesConfig::default());
        send_keys(&mut ed, &[key(' '), key('s')]).await;
        let wk_overridden = ed.active_which_key().expect("expected <leader>s which-key");
        assert!(
            !wk_overridden.items.iter().any(|it| it.key == "z"),
            "user no_op must hide auto-registered zoxide binding"
        );
    }
}

#[tokio::test]
async fn e2e_finder_prompt_navigation_editing_and_cursor_rendering() {
    let dir = tempdir().unwrap();
    let f1 = dir.path().join("alpha_one.rs");
    let f2 = dir.path().join("beta_two.rs");
    std::fs::write(&f1, "fn alpha() {}\n").unwrap();
    std::fs::write(&f2, "fn beta() {}\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&f1).await.unwrap();
    ed.open_path(&f2).await.unwrap();
    ed.open_finder(PickerKind::Buffers);

    let prompt_state = |ed: &Editor| match &ed.overlay {
        Some(Overlay::Finder {
            prompt,
            prompt_cursor,
            ..
        }) => (prompt.clone(), *prompt_cursor),
        other => panic!("expected Finder overlay, got {other:?}"),
    };

    // 1. Backspace on empty prompt must NOT close the finder (unlike cmdline).
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE)],
    )
    .await;
    assert!(ed.finder.is_some());
    assert_eq!(prompt_state(&ed), ("".to_string(), 0));

    // 2. Type "foo bar baz", verify cursor at end (11) and rendered cursor position.
    for ch in "foo bar baz".chars() {
        ed.handle_key(key(ch)).await;
    }
    assert_eq!(prompt_state(&ed), ("foo bar baz".to_string(), 11));
    assert_eq!(ed.finder.as_ref().unwrap().prompt_cursor, 11);
    let mut surface = Surface::new(100, 30);
    let pos_end = ed.render(&mut surface).expect("finder cursor must render");
    // Full-screen default bottom prompt: y = 28, prefix "> " at x = 2..4, cursor = 4 + 11 = 15
    assert_eq!(pos_end, (15, 28));

    // 3. Word/char navigation (`<A-b>`, `<A-h>`, `<Left>`, `<Right>`, `<A-l>`, `<Home>`, `<End>`,
    //    `<C-a>`, `<C-e>`, `<C-Left>`, `<C-Right>`, `<A-w>`) moves cursor without re-running search.
    let gen_before_moves = ed.finder.as_ref().unwrap().search_generation;
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('b'), KeyModifiers::ALT), // 11 -> 8 ("foo bar |baz")
            KeyEvent::new(KeyCode::Char('h'), KeyModifiers::ALT), // 8 -> 7 ("foo bar| baz")
        ],
    )
    .await;
    assert_eq!(prompt_state(&ed), ("foo bar baz".to_string(), 7));
    assert_eq!(
        ed.finder.as_ref().unwrap().search_generation,
        gen_before_moves,
        "cursor-only movement must not re-trigger finder search"
    );
    let pos_mid = ed.render(&mut surface).expect("finder cursor must render");
    assert_eq!(pos_mid, (11, 28)); // 4 + 7

    // Insert mid-line at cursor=7 -> "foo barX baz", cursor=8
    send_keys(&mut ed, &[key('X')]).await;
    assert_eq!(prompt_state(&ed), ("foo barX baz".to_string(), 8));

    // `<C-a>` -> 0, `<C-Right>` -> 4 ("foo |barX baz"), `<Right>` -> 5, `<Delete>` deletes 'a'
    send_keys(
        &mut ed,
        &[
            ctrl('a'),
            KeyEvent::new(KeyCode::Right, KeyModifiers::CONTROL),
            KeyEvent::new(KeyCode::Right, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Delete, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(prompt_state(&ed), ("foo brX baz".to_string(), 5));

    // `<Home>` -> 0, `<Backspace>` at col 0 is a no-op, `<C-d>` deletes "foo " forward
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Home, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
            ctrl('d'),
        ],
    )
    .await;
    assert_eq!(prompt_state(&ed), ("brX baz".to_string(), 0));

    // `<A-w>` -> 4 ("brX |baz"), `<A-l>` -> 5, `<Left>` -> 4, mid-line paste "mid " -> "brX mid baz"
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('w'), KeyModifiers::ALT),
            KeyEvent::new(KeyCode::Char('l'), KeyModifiers::ALT),
            KeyEvent::new(KeyCode::Left, KeyModifiers::NONE),
        ],
    )
    .await;
    assert_eq!(prompt_state(&ed), ("brX baz".to_string(), 4));
    ed.handle_paste("mid \n".to_string());
    assert_eq!(prompt_state(&ed), ("brX mid baz".to_string(), 8));

    // `<C-u>` deletes only BEFORE cursor (0..8), keeping "baz" and setting cursor=0
    send_keys(&mut ed, &[ctrl('u')]).await;
    assert_eq!(prompt_state(&ed), ("baz".to_string(), 0));

    // `<End>` -> 3, `<C-Left>` -> 0, `<C-e>` -> 3
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::End, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Left, KeyModifiers::CONTROL),
        ],
    )
    .await;
    assert_eq!(prompt_state(&ed), ("baz".to_string(), 0));
    send_keys(&mut ed, &[ctrl('e')]).await;
    assert_eq!(prompt_state(&ed), ("baz".to_string(), 3));

    // 4. UTF-8 prompt editing (cursor is char-indexed, no byte-boundary panics)
    send_keys(&mut ed, &[ctrl('u')]).await;
    for ch in "привет мир".chars() {
        ed.handle_key(key(ch)).await;
    }
    assert_eq!(prompt_state(&ed), ("привет мир".to_string(), 10));
    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Char('b'), KeyModifiers::ALT), // 10 -> 7
            KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE), // deletes space -> "приветмир", 6
            key('_'),
        ],
    )
    .await;
    assert_eq!(prompt_state(&ed), ("привет_мир".to_string(), 7));

    // 5. `<C-k>` and `<A-k>`/`<A-j>` navigate the results list (must NOT kill-to-end)
    send_keys(&mut ed, &[ctrl('e'), ctrl('u')]).await;
    assert_eq!(prompt_state(&ed), ("".to_string(), 0));
    for ch in "rs".chars() {
        ed.handle_key(key(ch)).await;
    }
    send_keys(&mut ed, &[ctrl('a')]).await; // cursor at 0 with "rs" in prompt
    let sel0 = ed.finder.as_ref().unwrap().selected;
    assert!(ed.finder.as_ref().unwrap().filtered.len() >= 2);
    send_keys(&mut ed, &[ctrl('k')]).await;
    assert_eq!(
        prompt_state(&ed),
        ("rs".to_string(), 0),
        "<C-k> in finder must move selection, not delete prompt"
    );
    assert_ne!(ed.finder.as_ref().unwrap().selected, sel0);
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Char('j'), KeyModifiers::ALT)],
    )
    .await;
    assert_eq!(ed.finder.as_ref().unwrap().selected, sel0);
}

#[tokio::test]
async fn e2e_finder_cursor_only_move_does_not_schedule_debounced_search() {
    let dir = tempdir().unwrap();
    std::fs::write(dir.path().join("hello_world.rs"), "fn main() {}\n").unwrap();
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        true,
    );
    if let Some(fff) = &ed.fff {
        assert!(fff.wait_for_initial_scan(std::time::Duration::from_secs(5)));
    }
    ed.open_finder_with_query(PickerKind::FindFiles, "hello world");
    assert!(
        ed.finder
            .as_ref()
            .unwrap()
            .search_debounce_deadline
            .is_none()
    );
    let gen0 = ed.finder.as_ref().unwrap().search_generation;

    send_keys(
        &mut ed,
        &[
            KeyEvent::new(KeyCode::Left, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('b'), KeyModifiers::ALT),
            ctrl('a'),
            ctrl('e'),
            KeyEvent::new(KeyCode::Delete, KeyModifiers::NONE), // at end: no-op
        ],
    )
    .await;
    let sess = ed.finder.as_ref().unwrap();
    assert_eq!(sess.search_generation, gen0);
    assert!(sess.search_debounce_deadline.is_none());
    assert_eq!(sess.prompt_cursor, 11);
}

#[tokio::test]
async fn e2e_oil_and_editor_paths_use_forward_slashes_and_display_cwd_as_oil_dot() {
    let parent_dir = tempdir().unwrap();
    let ws = parent_dir.path().join("workspace");
    let nested = ws.join("crates").join("sub");
    std::fs::create_dir_all(&nested).unwrap();
    let file = nested.join("main.rs");
    std::fs::write(&file, "fn main() {}\n").unwrap();

    // Pass the raw OS path (with `\` on Windows, non-canonicalized) to Editor::new.
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.hide_cmdline = false;
    let mut ed = Editor::new(ws.clone(), cfg, LanguagesConfig::default(), false);

    // Helper: read the rendered lualine row text from a Surface.
    let render_lualine = |ed: &mut Editor| -> String {
        let mut surface = Surface::new(120, 20);
        ed.render(&mut surface);
        let status_y = 18u16; // height - 2 when cmdline is shown
        (0..120u16)
            .filter_map(|x| surface.cell_at(x, status_y).map(|c| c.ch))
            .collect()
    };

    // 1. Oil at current working directory displays `oil://.` (never `oil://\\?\...` or `\`).
    ed.open_oil(&ws, true).unwrap();
    let cwd_line = render_lualine(&mut ed);
    assert!(
        cwd_line.contains("oil://."),
        "expected `oil://.` in lualine for cwd, got: {cwd_line:?}"
    );
    assert!(
        !cwd_line.contains(r"\\?\"),
        "lualine leaked Windows verbatim prefix: {cwd_line:?}"
    );
    #[cfg(windows)]
    assert!(
        !cwd_line.contains('\\'),
        "lualine leaked backslash on Windows: {cwd_line:?}"
    );

    // 2. Oil in a nested subdirectory displays `oil://crates/sub` with forward slashes.
    ed.open_oil(&nested, true).unwrap();
    let sub_line = render_lualine(&mut ed);
    assert!(
        sub_line.contains("oil://crates/sub"),
        "expected `oil://crates/sub` in lualine, got: {sub_line:?}"
    );
    #[cfg(windows)]
    assert!(
        !sub_line.contains('\\'),
        "nested oil lualine leaked backslash on Windows: {sub_line:?}"
    );

    // 3. Oil outside workspace root displays normalized absolute forward-slash path (no `\\?\` or `\`).
    ed.open_oil(parent_dir.path(), true).unwrap();
    let outside_line = render_lualine(&mut ed);
    assert!(
        outside_line.contains("oil://"),
        "expected `oil://` in lualine outside workspace, got: {outside_line:?}"
    );
    assert!(
        !outside_line.contains(r"\\?\"),
        "outside oil lualine leaked verbatim prefix: {outside_line:?}"
    );
    #[cfg(windows)]
    assert!(
        !outside_line.contains('\\'),
        "outside oil lualine leaked backslash on Windows: {outside_line:?}"
    );

    // 4. Nested file buffer stores normalized `/` path, renders `crates/sub/main.rs` in lualine,
    //    yanks `crates/sub/main.rs`, and displays `crates/sub/main.rs` in Buffers picker.
    ed.open_path(&file).await.unwrap();
    let stored = ed.active().kind.file_path().unwrap().to_string_lossy();
    assert!(
        !stored.starts_with(r"\\?\"),
        "buffer file path leaked verbatim prefix: {stored}"
    );
    #[cfg(windows)]
    assert!(
        !stored.contains('\\'),
        "buffer file path leaked backslash on Windows: {stored}"
    );

    let file_line = render_lualine(&mut ed);
    assert!(
        file_line.contains("crates/sub/main.rs"),
        "expected `crates/sub/main.rs` in lualine, got: {file_line:?}"
    );

    ed.yank_relative_path();
    assert!(
        ed.status_message.contains("crates/sub/main.rs"),
        "expected forward-slash relative path yank, got: {}",
        ed.status_message
    );

    ed.open_finder(PickerKind::Buffers);
    let has_fwd_file = ed
        .finder
        .as_ref()
        .unwrap()
        .filtered
        .iter()
        .any(|it| it.display == "crates/sub/main.rs");
    assert!(
        has_fwd_file,
        "expected `crates/sub/main.rs` in Buffers picker"
    );
    ed.close_finder();

    // 5. OS opener output boundary converts local `/` paths to `\` on Windows while preserving URLs.
    let (_prog, url_args) = os_open_command("https://example.com/a/b");
    assert!(url_args.iter().any(|a| a == "https://example.com/a/b"));
    let (_prog, path_args) = os_open_command("C:/Users/dev/file.txt");
    #[cfg(windows)]
    assert!(
        path_args.iter().any(|a| a == r"C:\Users\dev\file.txt"),
        "expected native Windows path for cmd start, got: {path_args:?}"
    );
    #[cfg(not(windows))]
    assert!(path_args.iter().any(|a| a == "C:/Users/dev/file.txt"));
}

#[tokio::test]
async fn e2e_oil_broken_symlink_highlighted_in_red_and_live_target_check() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    std::fs::write(root.join("real.rs"), "fn ok() {}\n").unwrap();

    #[cfg(unix)]
    let symlinks_created = std::os::unix::fs::symlink("real.rs", root.join("valid_link"))
        .and_then(|_| std::os::unix::fs::symlink("missing.rs", root.join("dead_link")))
        .is_ok();
    #[cfg(windows)]
    let symlinks_created = std::os::windows::fs::symlink_file("real.rs", root.join("valid_link"))
        .and_then(|_| std::os::windows::fs::symlink_file("missing.rs", root.join("dead_link")))
        .is_ok();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.hide_cmdline = false;
    let mut ed = Editor::new(root.to_path_buf(), cfg, LanguagesConfig::default(), false);
    ed.open_oil(root, true).unwrap();

    let find_line = |ed: &Editor, needle: &str| -> usize {
        ed.active()
            .text()
            .lines()
            .position(|l| l.contains(needle))
            .unwrap_or_else(|| panic!("expected line containing {needle:?}"))
    };

    let first_non_space_cell = |surface: &Surface, row: u16, expected: char| {
        (5..80u16)
            .find_map(|x| {
                let c = surface.cell_at(x, row)?;
                (c.ch == expected).then_some(c)
            })
            .unwrap_or_else(|| panic!("expected {expected:?} on row {row}"))
    };

    if symlinks_created {
        // Keep cursor on row 0 (`../`) so symlink rows aren't masked by cursor inverse video
        ed.active_mut().cursors = CursorSet::single(Cursor::point(0));
        let mut surface = Surface::new(100, 20);
        ed.render(&mut surface);

        let dead_row = find_line(&ed, "dead_link") as u16;
        let valid_row = find_line(&ed, "valid_link") as u16;

        let dead_cell = first_non_space_cell(&surface, dead_row, 'd');
        assert_eq!(
            dead_cell.style.fg, ed.theme.diag_error.fg,
            "broken symlink must be highlighted in red (diag_error)"
        );
        let valid_cell = first_non_space_cell(&surface, valid_row, 'v');
        assert_eq!(
            valid_cell.style.fg, ed.theme.diag_info.fg,
            "valid symlink must keep normal symlink highlight (diag_info)"
        );

        // Pressing <CR> on a broken symlink reports a clear non-existent target message
        let dead_pos = ed.active().rope.line_to_char(dead_row as usize)
            + Editor::oil_line_prefix_len(&ed.active().rope, dead_row as usize);
        ed.active_mut().cursors = CursorSet::single(Cursor::point(dead_pos));
        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)],
        )
        .await;
        assert!(
            ed.status_message.contains("non-existent target"),
            "expected broken symlink message, got: {}",
            ed.status_message
        );
    }

    // Also verify unsaved/live symlink typing works on every platform (even without symlink privs):
    // typing `draft_dead -> missing.rs` highlights red immediately, while `draft_ok -> real.rs` is green.
    let end_char = ed.active().rope.len_chars();
    ed.apply_tx(
        Transaction::from_changes(vec![Change::insert(
            end_char,
            "\ndraft_dead -> missing.rs\ndraft_ok -> real.rs",
        )]),
        "draft symlinks",
        Assoc::Before,
    );
    ed.active_mut().cursors = CursorSet::single(Cursor::point(0));
    let mut surface = Surface::new(100, 20);
    ed.render(&mut surface);

    let draft_dead_row = find_line(&ed, "draft_dead") as u16;
    let draft_ok_row = find_line(&ed, "draft_ok") as u16;
    let draft_dead_cell = first_non_space_cell(&surface, draft_dead_row, 'd');
    assert_eq!(draft_dead_cell.style.fg, ed.theme.diag_error.fg);
    let draft_ok_cell = first_non_space_cell(&surface, draft_ok_row, 'd');
    assert_eq!(draft_ok_cell.style.fg, ed.theme.git_add.fg);
}
