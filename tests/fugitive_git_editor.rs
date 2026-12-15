use std::path::PathBuf;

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

fn init_test_repo() -> tempfile::TempDir {
    let dir = tempdir().unwrap();
    let root = dir.path();
    vee_git::run_git(root, &["init"]).unwrap();
    vee_git::run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
    vee_git::run_git(root, &["config", "user.name", "Vee Test"]).unwrap();
    dir
}

fn new_test_editor(root: PathBuf) -> Editor {
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(root, cfg, LanguagesConfig::default(), false);
    ed.set_git_editor_exe(PathBuf::from(env!("CARGO_BIN_EXE_vee")));
    ed
}

#[tokio::test]
async fn interactive_commit_opens_regular_file_buffer_and_commits_on_x() {
    let dir = init_test_repo();
    let root = dir.path();
    let file = root.join("hello.txt");
    std::fs::write(&file, "hello\n").unwrap();

    let mut ed = new_test_editor(root.to_path_buf());
    ed.open_path(&file).await.unwrap();
    ed.execute_ex_command("Git").await;
    assert!(matches!(ed.active().kind, BufferKind::GitStatus(_)));

    // Stage file with `s` and start interactive commit with `cc`
    send_keys(&mut ed, &[key('s'), key('c'), key('c')]).await;
    assert!(ed.has_active_git_jobs());

    // Wait for `git commit` to invoke `vee --editor-shim` and open COMMIT_EDITMSG
    assert!(ed.wait_for_git_editor_request().await);
    let commit_buf_id = ed.active_buffer;
    assert!(
        matches!(&ed.active().kind, BufferKind::File(p) if p.file_name().and_then(|n| n.to_str()) == Some("COMMIT_EDITMSG")),
        "expected regular COMMIT_EDITMSG file buffer, got {:?}",
        ed.active().kind
    );
    assert!(!ed.active().highlights.is_empty());

    // Type commit message and issue `:x`
    send_keys(&mut ed, &[key('i')]).await;
    for ch in "feat: interactive commit via shim".chars() {
        send_keys(&mut ed, &[key(ch)]).await;
    }
    send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    ed.execute_ex_command("x").await;
    assert!(!ed.should_quit, ":x on COMMIT_EDITMSG must not quit vee");

    // Wait for `git commit` to finish: output split auto-closes on exit 0
    ed.wait_for_git_jobs().await;
    let has_output_win = ed.windows.find_window(|w| {
        ed.buffers
            .get(&w.buffer)
            .is_some_and(|b| matches!(b.kind, BufferKind::GitOutput { .. }))
    });
    assert!(
        has_output_win.is_none(),
        "output split should auto-close on exit 0"
    );
    assert!(
        !ed.buffers.contains_key(&commit_buf_id),
        "COMMIT_EDITMSG buffer should be deleted after successful commit"
    );
    assert!(
        !ed.buffer_order.contains(&commit_buf_id),
        "COMMIT_EDITMSG buffer should be removed from buffer_order after successful commit"
    );
    assert_ne!(ed.previous_buffer, Some(commit_buf_id));

    let log = vee_git::run_git(root, &["log", "-1", "--pretty=%s"]).unwrap();
    assert_eq!(log.trim(), "feat: interactive commit via shim");
}

#[tokio::test]
async fn interactive_commit_q_aborts_empty_and_cq_aborts_amend() {
    let dir = init_test_repo();
    let root = dir.path();
    let file = root.join("hello.txt");
    std::fs::write(&file, "v1\n").unwrap();
    vee_git::run_git(root, &["add", "hello.txt"]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "original subject"]).unwrap();

    let mut ed = new_test_editor(root.to_path_buf());
    ed.open_path(&file).await.unwrap();
    ed.execute_ex_command("Git").await;

    // 1. Modify & stage, open commit, close unmodified with `:q` -> git aborts empty commit & keeps error output split open
    std::fs::write(&file, "v2\n").unwrap();
    send_keys(&mut ed, &[key('R'), key('s'), key('c'), key('c')]).await;
    assert!(ed.wait_for_git_editor_request().await);
    let aborted_commit_buf = ed.active_buffer;
    ed.execute_ex_command("q").await;
    assert!(!ed.should_quit);
    ed.wait_for_git_jobs().await;
    assert!(
        ed.buffers.contains_key(&aborted_commit_buf),
        "COMMIT_EDITMSG buffer should be preserved when commit fails"
    );
    let err_out = ed.windows.find_window(|w| {
        ed.buffers
            .get(&w.buffer)
            .is_some_and(|b| matches!(b.kind, BufferKind::GitOutput { .. }))
    });
    assert!(
        err_out.is_some(),
        "output split must remain open on non-zero git exit"
    );

    // 2. Amend (`ca`) and abort with `:cq` -> sends exit 1 so original commit message is untouched
    send_keys(&mut ed, &[key('c'), key('a')]).await;
    assert!(ed.wait_for_git_editor_request().await);
    ed.execute_ex_command("cq").await;
    assert!(
        !ed.should_quit,
        ":cq on GIT_EDITOR buffer must not quit vee"
    );
    ed.wait_for_git_jobs().await;

    let log = vee_git::run_git(root, &["log", "-1", "--pretty=%s"]).unwrap();
    assert_eq!(log.trim(), "original subject");
}

#[tokio::test]
async fn readonly_git_command_keeps_output_split_open_and_unfocused() {
    let dir = init_test_repo();
    let root = dir.path();
    let file = root.join("a.txt");
    std::fs::write(&file, "hello\n").unwrap();
    vee_git::run_git(root, &["add", "a.txt"]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "first"]).unwrap();

    let mut ed = new_test_editor(root.to_path_buf());
    ed.open_path(&file).await.unwrap();
    let orig_buf = ed.active_buffer;

    ed.execute_ex_command("Git branch").await;
    // Focus must stay in the original buffer while output streams
    assert_eq!(ed.active_buffer, orig_buf);

    ed.wait_for_git_jobs().await;
    assert_eq!(ed.active_buffer, orig_buf);

    let out_win = ed.windows.find_window(|w| {
        ed.buffers
            .get(&w.buffer)
            .is_some_and(|b| matches!(b.kind, BufferKind::GitOutput { .. }))
    });
    assert!(
        out_win.is_some(),
        "read-only `:Git branch` must keep bottom output split open"
    );

    // Focusing the output split and pressing `q` closes it via GitOutputSpecialBuffer overlay
    ed.window_focus_next();
    assert!(matches!(ed.active().kind, BufferKind::GitOutput { .. }));
    send_keys(&mut ed, &[key('q')]).await;
    assert_eq!(ed.windows.window_count(), 1);
}

#[tokio::test]
async fn interactive_rebase_opens_git_rebase_todo_via_shim_and_completes_on_x() {
    let dir = init_test_repo();
    let root = dir.path();
    let f = root.join("file.txt");
    std::fs::write(&f, "one\n").unwrap();
    vee_git::run_git(root, &["add", "file.txt"]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "first"]).unwrap();

    std::fs::write(&f, "two\n").unwrap();
    vee_git::run_git(root, &["add", "file.txt"]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "second"]).unwrap();

    std::fs::write(&f, "three\n").unwrap();
    vee_git::run_git(root, &["add", "file.txt"]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "third"]).unwrap();

    let mut ed = new_test_editor(root.to_path_buf());
    ed.open_path(&f).await.unwrap();
    ed.execute_ex_command("Git rebase -i HEAD~2").await;

    // Wait for `git rebase -i` to invoke `GIT_SEQUENCE_EDITOR` -> `git-rebase-todo`
    assert!(ed.wait_for_git_editor_request().await);
    assert!(
        matches!(&ed.active().kind, BufferKind::File(p) if p.file_name().and_then(|n| n.to_str()) == Some("git-rebase-todo")),
        "expected git-rebase-todo file buffer, got {:?}",
        ed.active().kind
    );
    assert!(!ed.active().highlights.is_empty());

    // Close with `:x` to proceed with the rebase; output split auto-closes on exit 0
    ed.execute_ex_command("x").await;
    assert!(!ed.should_quit);
    ed.wait_for_git_jobs().await;
    let out_win = ed.windows.find_window(|w| {
        ed.buffers
            .get(&w.buffer)
            .is_some_and(|b| matches!(b.kind, BufferKind::GitOutput { .. }))
    });
    assert!(
        out_win.is_none(),
        "successful rebase should auto-close output split"
    );
}

#[tokio::test]
async fn subdirectory_staging_and_detached_head_status_and_error_output() {
    let dir = init_repo_with_nested();
    let root = dir.path();
    let nested = root.join("src").join("nested").join("mod.rs");

    let mut ed = new_test_editor(root.to_path_buf());
    ed.open_path(&nested).await.unwrap();
    ed.execute_ex_command("Git").await;
    assert!(matches!(ed.active().kind, BufferKind::GitStatus(_)));
    assert!(ed.active().text().contains("src/nested/mod.rs"));

    // Stage nested file and commit via `-m`
    send_keys(&mut ed, &[key('s')]).await;
    assert!(ed.active().text().contains("Staged (1)"));
    ed.execute_ex_command("Git commit -m \"nested update\"")
        .await;
    ed.wait_for_git_jobs().await;

    // Detach HEAD and verify status renders cleanly
    let head = vee_git::run_git(root, &["rev-parse", "HEAD"]).unwrap();
    vee_git::run_git(root, &["checkout", head.trim()]).unwrap();
    send_keys(&mut ed, &[key('R')]).await;
    assert!(ed.active().text().contains("Head:"));

    // Non-zero command keeps output split open (unfocused)
    let status_buf = ed.active_buffer;
    ed.execute_ex_command("Git checkout nonexistent-ref-xyz")
        .await;
    ed.wait_for_git_jobs().await;
    assert_eq!(ed.active_buffer, status_buf);
    let err_win = ed.windows.find_window(|w| {
        ed.buffers
            .get(&w.buffer)
            .is_some_and(|b| matches!(b.kind, BufferKind::GitOutput { .. }))
    });
    assert!(
        err_win.is_some(),
        "failed command must keep output split open"
    );
}

fn init_repo_with_nested() -> tempfile::TempDir {
    let dir = init_test_repo();
    let root = dir.path();
    let nested_dir = root.join("src").join("nested");
    std::fs::create_dir_all(&nested_dir).unwrap();
    let nested = nested_dir.join("mod.rs");
    std::fs::write(&nested, "pub fn a() {}\n").unwrap();
    vee_git::run_git(root, &["add", "."]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "initial"]).unwrap();
    std::fs::write(&nested, "pub fn a() {}\npub fn b() {}\n").unwrap();
    dir
}
