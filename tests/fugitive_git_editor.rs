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
    ed.execute_ex_command("q").await;
    assert!(!ed.should_quit);
    ed.wait_for_git_jobs().await;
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
    assert!(!ed.should_quit, ":cq on GIT_EDITOR buffer must not quit vee");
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
}
