use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use tempfile::tempdir;
use vee_core::BufferKind;
use vee_editor::config::{EditorConfig, LanguagesConfig};
use vee_editor::editor::Editor;

fn key(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
}

async fn send_keys(ed: &mut Editor, keys: &[KeyEvent]) {
    for &k in keys {
        ed.handle_key(k).await;
    }
}

fn init_repo() -> tempfile::TempDir {
    let dir = tempdir().unwrap();
    let root = dir.path();
    vee_git::run_git(root, &["init"]).unwrap();
    vee_git::run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
    vee_git::run_git(root, &["config", "user.name", "Vee Test"]).unwrap();
    dir
}

#[tokio::test]
async fn diffsplit_blame_log_grep_write_and_read_workflows() {
    let dir = init_repo();
    let root = dir.path();
    let file = root.join("lib.rs");
    std::fs::write(&file, "fn one() {}\nfn two() {}\n").unwrap();
    vee_git::run_git(root, &["add", "lib.rs"]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "commit one"]).unwrap();

    std::fs::write(&file, "fn one() {}\nfn two_updated() {}\n").unwrap();
    vee_git::run_git(root, &["add", "lib.rs"]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "commit two"]).unwrap();

    // Local unstaged edit
    std::fs::write(&file, "fn one() {}\nfn two_local() {}\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(root.to_path_buf(), cfg, LanguagesConfig::default(), false);
    ed.open_path(&file).await.unwrap();

    // 1. `:Git diffsplit` opens `:0:%` side-by-side in a split
    assert_eq!(ed.windows.window_count(), 1);
    ed.execute_ex_command("git diffsplit").await;
    assert_eq!(ed.windows.window_count(), 2);
    assert!(matches!(ed.active().kind, BufferKind::GitObject { .. }));
    assert!(ed.active().text().contains("two_updated"));
    send_keys(&mut ed, &[key('q')]).await;
    assert_eq!(ed.windows.window_count(), 1);

    // 2. `:Git read` restores index content, `:Git write` stages current buffer
    ed.execute_ex_command("git read").await;
    assert!(ed.active().text().contains("two_updated"));
    ed.execute_ex_command("git write").await;
    assert!(ed.status_message.contains("Git write: staged"));

    // 3. `:Git blame` opens left vertical split synced to cursor line; `~` re-blames parent; `<CR>` shows commit
    send_keys(&mut ed, &[key('j')]).await; // line 1 (blamed to commit two)
    ed.execute_ex_command("git blame").await;
    assert_eq!(ed.windows.window_count(), 2);
    assert!(matches!(ed.active().kind, BufferKind::GitBlame { .. }));
    assert_eq!(
        ed.active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0,
        1
    );
    send_keys(&mut ed, &[key('~')]).await;
    assert!(matches!(
        &ed.active().kind,
        BufferKind::GitBlame { rev: Some(r), .. } if r.ends_with("~1")
    ));
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)],
    )
    .await;
    assert!(matches!(ed.active().kind, BufferKind::GitObject { .. }));
    assert!(ed.active().text().contains("commit one"));
    send_keys(&mut ed, &[key('q')]).await;

    // 4. `:Git grep two_updated` opens GitGrep and `<CR>` jumps to file:line
    ed.execute_ex_command("git grep two_updated").await;
    assert!(matches!(ed.active().kind, BufferKind::GitGrep { .. }));
    send_keys(
        &mut ed,
        &[KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)],
    )
    .await;
    assert!(matches!(ed.active().kind, BufferKind::File(_)));

    // 5. Obsolete `:G*` commands remain rejected
    for obsolete in ["Gstatus", "Gdiffsplit", "Gblame", "Gwrite", "Gcommit"] {
        ed.execute_ex_command(obsolete).await;
        assert_eq!(
            ed.status_message,
            format!("Not an editor command: {obsolete}")
        );
    }
}

#[tokio::test]
async fn git_mergetool_opens_three_way_conflict_splits() {
    let dir = init_repo();
    let root = dir.path();
    let file = root.join("conflict.txt");
    std::fs::write(&file, "base\n").unwrap();
    vee_git::run_git(root, &["add", "conflict.txt"]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "base"]).unwrap();

    vee_git::run_git(root, &["checkout", "-b", "theirs"]).unwrap();
    std::fs::write(&file, "theirs_line\n").unwrap();
    vee_git::run_git(root, &["add", "conflict.txt"]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "theirs"]).unwrap();

    vee_git::run_git(root, &["checkout", "-"]).unwrap();
    std::fs::write(&file, "ours_line\n").unwrap();
    vee_git::run_git(root, &["add", "conflict.txt"]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "ours"]).unwrap();

    // Trigger merge conflict
    let _ = vee_git::run_git(root, &["merge", "theirs"]);

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(root.to_path_buf(), cfg, LanguagesConfig::default(), false);
    ed.execute_ex_command("git mergetool").await;

    assert_eq!(ed.windows.window_count(), 3, "expected 3-way merge split");
    let has_ours = ed.buffers.values().any(|b| {
        matches!(&b.kind, BufferKind::GitObject { spec, .. } if spec.contains(":2:"))
            && b.text().contains("ours_line")
    });
    let has_theirs = ed.buffers.values().any(|b| {
        matches!(&b.kind, BufferKind::GitObject { spec, .. } if spec.contains(":3:"))
            && b.text().contains("theirs_line")
    });
    assert!(has_ours, "expected :2: (ours) split buffer");
    assert!(has_theirs, "expected :3: (theirs) split buffer");
}
