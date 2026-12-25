use super::*;
use tempfile::tempdir;

mod buffers_and_windows;
mod command_and_search;
mod git_and_plugins;
mod lsp;
mod motions_and_editing;
mod oil_and_finder;
mod spell_and_syntax;
mod visual_and_multicursor;

pub(super) fn key(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
}

pub(super) fn ctrl(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
}

pub(super) async fn send_keys(ed: &mut Editor, keys: &[KeyEvent]) {
    for &k in keys {
        ed.handle_key(k).await;
    }
}

pub(super) fn alt(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::ALT)
}

/// Rewrites `path` with `text` and bumps its mtime so external-change detection is deterministic.
pub(super) fn write_externally(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    let f = std::fs::File::options().write(true).open(path).unwrap();
    f.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5))
        .unwrap();
}

pub(super) async fn dirty_file_editor(text: &str) -> (tempfile::TempDir, PathBuf, Editor) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.txt");
    std::fs::write(&file, text).unwrap();
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    ed.open_path(&file).await.unwrap();
    send_keys(&mut ed, &[key('A'), key('!'), KeyEvent::from(KeyCode::Esc)]).await;
    assert!(ed.active().dirty);
    (dir, file, ed)
}
