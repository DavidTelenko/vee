use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use tempfile::tempdir;
use vee_core::BufferKind;
use vee_editor::config::keymap::KeysConfig;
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
async fn g_alias_status_staging_visual_inline_diff_and_gg_fallthrough() {
    let dir = init_repo();
    let root = dir.path();
    let a = root.join("a.txt");
    let b = root.join("b.txt");
    std::fs::write(&a, "a1\n").unwrap();
    std::fs::write(&b, "b1\n").unwrap();
    vee_git::run_git(root, &["add", "."]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "init"]).unwrap();

    // Modify both files + create an untracked file
    std::fs::write(&a, "a2\n").unwrap();
    std::fs::write(&b, "b2\n").unwrap();
    std::fs::write(root.join("c.txt"), "c1\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.which_key.delay_ms = 0;
    let mut ed = Editor::new(root.to_path_buf(), cfg, LanguagesConfig::default(), false);
    ed.open_path(&a).await.unwrap();

    // `:Git` opens fugitive status buffer
    ed.execute_ex_command("git").await;
    assert!(matches!(ed.active().kind, BufferKind::GitStatus(_)));
    assert!(ed.active().text().contains("Untracked (1)"));
    assert!(ed.active().text().contains("Unstaged (2)"));

    // `gU` jumps to Unstaged section, `=` expands inline diff
    send_keys(&mut ed, &[key('g'), key('U'), key('=')]).await;
    assert!(ed.active().text().contains("+a2"));

    // `<` collapses inline diff
    send_keys(&mut ed, &[key('<')]).await;
    assert!(!ed.active().text().contains("+a2"));

    // Visual-line `V j s` stages both unstaged files at once via Visual overlay
    send_keys(&mut ed, &[key('V'), key('j'), key('s')]).await;
    assert!(ed.active().text().contains("Staged (2)"));
    assert!(!ed.active().text().contains("Unstaged ("));

    // `gg` is NOT bound in FugitiveStatusSpecialBuffer so it falls through to built-in goto-top
    send_keys(&mut ed, &[key('g'), key('g')]).await;
    let line = ed
        .active()
        .cursor_line_col(ed.active().cursors.primary().head)
        .0;
    assert_eq!(line, 0, "gg must fall through to line 0 in GitStatus");

    // `U` unstages all files
    send_keys(&mut ed, &[key('U')]).await;
    assert!(ed.active().text().contains("Unstaged (2)"));
    assert!(!ed.active().text().contains("Staged ("));

    // `c` prefix triggers dynamic which-key `+Fugitive Commit` from SpecialBuffer trie
    send_keys(&mut ed, &[key('c')]).await;
    let wk = ed.active_which_key().expect("c should show which-key");
    assert!(wk.title.contains("+Fugitive Commit"));
    assert!(wk.items.iter().any(|i| i.key == "c"));
}

#[tokio::test]
async fn user_fugitive_keymaps_override_special_buffer_defaults() {
    let dir = init_repo();
    let root = dir.path();
    let f = root.join("file.txt");
    std::fs::write(&f, "v1\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.keys = toml::from_str::<KeysConfig>(
        r#"
        [fugitive]
        "s" = "no_op"
        "#,
    )
    .unwrap();

    let mut ed = Editor::new(PathBuf::from(root), cfg, LanguagesConfig::default(), false);
    ed.open_path(&f).await.unwrap();
    ed.execute_ex_command("git").await;
    assert!(ed.active().text().contains("Untracked (1)"));

    // User `[keys.fugitive]` bound `s = "no_op"`, overriding built-in stage
    send_keys(&mut ed, &[key('s')]).await;
    assert!(ed.active().text().contains("Untracked (1)"));
    assert!(!ed.active().text().contains("Staged ("));
}

#[tokio::test]
async fn non_modifiable_fugitive_and_undotree_buffers_block_paste_and_edits() {
    let dir = init_repo();
    let root = dir.path();
    let f = root.join("file.txt");
    std::fs::write(&f, "hello world\n").unwrap();
    vee_git::run_git(root, &["add", "file.txt"]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "init"]).unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(PathBuf::from(root), cfg, LanguagesConfig::default(), false);
    ed.open_path(&f).await.unwrap();

    // Yank a line into the unnamed register so `p` would paste if allowed
    send_keys(&mut ed, &[key('y'), key('y')]).await;

    // 1. GitStatus buffer must reject paste (`p<Esc>`, `p` + unbound), `x`, `dd`, `i`, `a`, `R`
    ed.execute_ex_command("git").await;
    assert!(matches!(ed.active().kind, BufferKind::GitStatus(_)));
    assert!(!ed.active().is_modifiable());
    let before_git = ed.active().text();

    send_keys(
        &mut ed,
        &[
            key('p'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            key('p'),
            key('z'),
            key('x'),
            key('a'),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), before_git);
    assert_eq!(ed.mode, vee_editor::editor::Mode::Normal);

    // 2. UndoTree buffer must also reject paste (`p`, `P`), `x`, `dd`, `i`, `o`, `R`
    send_keys(&mut ed, &[key('q')]).await;
    ed.open_undotree();
    assert!(matches!(ed.active().kind, BufferKind::UndoTree { .. }));
    assert!(!ed.active().is_modifiable());
    let before_ut = ed.active().text();

    send_keys(
        &mut ed,
        &[
            key('p'),
            key('P'),
            key('x'),
            key('d'),
            key('d'),
            key('i'),
            key('o'),
            key('R'),
        ],
    )
    .await;
    assert_eq!(ed.active().text(), before_ut);
    assert_eq!(ed.mode, vee_editor::editor::Mode::Normal);
}

#[tokio::test]
async fn visual_select_and_stage_partial_hunk_in_status_inline_diff_and_git_diff() {
    let dir = init_repo();
    let root = dir.path();
    let f = root.join("src").join("demo.txt");
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(&f, "line1\nline2\nline3\nline4\nline5\n").unwrap();
    vee_git::run_git(root, &["add", "."]).unwrap();
    vee_git::run_git(root, &["commit", "-m", "init"]).unwrap();

    // Two distinct changes inside a SINGLE hunk
    std::fs::write(&f, "line1\nline2_mod\nline3\nline4\nline4_extra\nline5\n").unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(root.to_path_buf(), cfg, LanguagesConfig::default(), false);
    ed.open_path(&f).await.unwrap();

    // -------------------------------------------------------------------------
    // Part 1: Standalone `:Git diff` (BufferKind::GitDiff) visual partial-hunk staging
    // -------------------------------------------------------------------------
    ed.execute_ex_command("git diff").await;
    assert!(matches!(ed.active().kind, BufferKind::GitDiff { .. }));
    let diff_text = ed.active().text();
    assert!(diff_text.contains("+line2_mod"));
    assert!(diff_text.contains("+line4_extra"));

    // First verify selecting ONLY a context line does not stage anything
    let ctx_line = diff_text
        .lines()
        .position(|l| l == " line3")
        .expect("context line");
    let ctx_pos = ed.active().rope.line_to_char(ctx_line);
    ed.active_mut().cursors = vee_core::CursorSet::single(vee_core::Cursor::point(ctx_pos));
    send_keys(&mut ed, &[key('V'), key('s')]).await;
    assert_eq!(ed.mode, vee_editor::editor::Mode::Normal);
    assert!(
        vee_git::run_git(root, &["diff", "--cached"])
            .unwrap()
            .trim()
            .is_empty(),
        "context-only selection must not stage anything"
    );

    // Now visually select `-line2` and `+line2_mod` and press `s`
    let minus_line = ed
        .active()
        .text()
        .lines()
        .position(|l| l == "-line2")
        .expect("-line2");
    let start_pos = ed.active().rope.line_to_char(minus_line);
    ed.active_mut().cursors = vee_core::CursorSet::single(vee_core::Cursor::point(start_pos));
    send_keys(&mut ed, &[key('V'), key('j'), key('s')]).await;

    assert_eq!(ed.mode, vee_editor::editor::Mode::Normal);
    let staged = vee_git::run_git(root, &["diff", "--cached"]).unwrap();
    let unstaged = vee_git::run_git(root, &["diff"]).unwrap();
    assert!(
        staged.contains("-line2") && staged.contains("+line2_mod"),
        "staged:\n{staged}"
    );
    assert!(!staged.contains("+line4_extra"), "staged:\n{staged}");
    assert!(unstaged.contains("+line4_extra"), "unstaged:\n{unstaged}");
    assert!(!unstaged.contains("+line2_mod"), "unstaged:\n{unstaged}");
    // GitDiff buffer auto-refreshed to show only remaining unstaged diff
    assert!(ed.active().text().contains("+line4_extra"));
    assert!(!ed.active().text().contains("+line2_mod"));

    // Unstage everything to test Part 2 cleanly
    vee_git::run_git(root, &["reset", "HEAD"]).unwrap();

    // -------------------------------------------------------------------------
    // Part 2: Fugitive `:Git` status inline diff (`=`) visual partial-hunk staging
    // -------------------------------------------------------------------------
    ed.execute_ex_command("git").await;
    assert!(matches!(ed.active().kind, BufferKind::GitStatus(_)));
    send_keys(&mut ed, &[key('g'), key('U'), key('=')]).await;
    let status_text = ed.active().text();
    assert!(status_text.contains("-line2"));
    assert!(status_text.contains("+line4_extra"));

    // Visually select ONLY `+line4_extra` inside the inline diff and press `s`
    let extra_line = status_text
        .lines()
        .position(|l| l == "+line4_extra")
        .expect("+line4_extra in inline diff");
    let extra_pos = ed.active().rope.line_to_char(extra_line);
    ed.active_mut().cursors = vee_core::CursorSet::single(vee_core::Cursor::point(extra_pos));
    send_keys(&mut ed, &[key('V'), key('s')]).await;

    assert_eq!(ed.mode, vee_editor::editor::Mode::Normal);
    let staged2 = vee_git::run_git(root, &["diff", "--cached"]).unwrap();
    let unstaged2 = vee_git::run_git(root, &["diff"]).unwrap();
    assert!(staged2.contains("+line4_extra"), "staged2:\n{staged2}");
    assert!(!staged2.contains("+line2_mod"), "staged2:\n{staged2}");
    assert!(unstaged2.contains("+line2_mod"), "unstaged2:\n{unstaged2}");
    assert!(
        !unstaged2.contains("+line4_extra"),
        "unstaged2:\n{unstaged2}"
    );

    // -------------------------------------------------------------------------
    // Part 3: `:Git diff --cached` visual unstage (`u`) unstages only selected lines
    // -------------------------------------------------------------------------
    ed.execute_ex_command("git diff --cached").await;
    assert!(matches!(ed.active().kind, BufferKind::GitDiff { .. }));
    let cached_extra_line = ed
        .active()
        .text()
        .lines()
        .position(|l| l == "+line4_extra")
        .expect("+line4_extra in staged diff");
    let cached_pos = ed.active().rope.line_to_char(cached_extra_line);
    ed.active_mut().cursors = vee_core::CursorSet::single(vee_core::Cursor::point(cached_pos));
    send_keys(&mut ed, &[key('V'), key('u')]).await;

    assert_eq!(ed.mode, vee_editor::editor::Mode::Normal);
    assert!(
        vee_git::run_git(root, &["diff", "--cached"])
            .unwrap()
            .trim()
            .is_empty(),
        "expected staged diff to be empty after visually unstaging +line4_extra"
    );
}
