use criterion::{Criterion, criterion_group, criterion_main};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::hint::black_box;
use tempfile::tempdir;
use vee_editor::config::{EditorConfig, LanguagesConfig};
use vee_editor::editor::Editor;
use vee_ui::Surface;

fn generate_rust_source(lines: usize) -> String {
    let mut s = String::with_capacity(lines * 64);
    for i in 0..lines {
        s.push_str(&format!(
            "pub fn compute_{i}(x: usize, y: usize) -> usize {{ let z = x + y + {i}; z * 2 }}\n"
        ));
    }
    s
}

fn bench_e2e_keystroke_to_frame(c: &mut Criterion) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let dir = tempdir().unwrap();
    let file = dir.path().join("large.rs");
    std::fs::write(&file, generate_rust_source(5_000)).unwrap();

    // Initialize a git repo so git signs are exercised on every keystroke!
    vee_git::run_git(dir.path(), &["init"]).unwrap();
    vee_git::run_git(dir.path(), &["config", "user.email", "bench@vee.dev"]).unwrap();
    vee_git::run_git(dir.path(), &["config", "user.name", "Bench"]).unwrap();
    vee_git::run_git(dir.path(), &["add", "large.rs"]).unwrap();
    vee_git::run_git(dir.path(), &["commit", "-m", "init"]).unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;

    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    rt.block_on(ed.open_path(&file)).unwrap();
    // Enter Insert mode
    rt.block_on(ed.handle_key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE)));

    let mut surface = Surface::new(120, 40);
    let mut group = c.benchmark_group("vee_editor/e2e_keystroke_to_frame");
    group.sample_size(20);

    group.bench_function("5k_line_rust_git_treesitter_insert_and_render", |b| {
        let mut toggle = false;
        b.iter(|| {
            let k = if !toggle {
                KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE)
            } else {
                KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE)
            };
            toggle = !toggle;
            rt.block_on(ed.handle_key(k));
            let pos = ed.render(&mut surface);
            black_box(pos)
        });
    });

    group.finish();
}

criterion_group!(benches, bench_e2e_keystroke_to_frame);
criterion_main!(benches);
