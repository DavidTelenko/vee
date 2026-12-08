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

use std::time::Duration;
use vee_finder::PickerKind;

fn bench_finder_cursor_move(c: &mut Criterion) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let dir = tempdir().unwrap();
    for i in 0..200 {
        let p = dir.path().join(format!("mod_{i:03}.rs"));
        std::fs::write(&p, generate_rust_source(200)).unwrap();
    }

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        true,
    );
    if let Some(fff) = &ed.fff {
        fff.wait_for_initial_scan(Duration::from_secs(5));
    }

    let mut surface = Surface::new(140, 40);
    let mut group = c.benchmark_group("vee_editor/finder_cursor_move");
    group.sample_size(20);

    // 1. FindFiles cursor navigation (Up/Down across different Rust files + preview + render)
    ed.open_finder(PickerKind::FindFiles);
    let _ = ed.render(&mut surface);
    group.bench_function("find_files_200_rust_files_move_and_render", |b| {
        let mut step = 0usize;
        b.iter(|| {
            let k = if step % 10 < 5 {
                KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)
            } else {
                KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)
            };
            step += 1;
            rt.block_on(ed.handle_key(k));
            let pos = ed.render(&mut surface);
            black_box(pos)
        });
    });

    // 2. LiveGrep cursor navigation (query "compute" across 200 Rust files)
    ed.open_finder_with_query(PickerKind::LiveGrep, "compute");
    let _ = ed.render(&mut surface);
    group.bench_function("live_grep_200_rust_files_move_and_render", |b| {
        let mut step = 0usize;
        b.iter(|| {
            let k = if step % 10 < 5 {
                KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)
            } else {
                KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)
            };
            step += 1;
            rt.block_on(ed.handle_key(k));
            let pos = ed.render(&mut surface);
            black_box(pos)
        });
    });

    group.finish();
}

criterion_group!(benches, bench_e2e_keystroke_to_frame, bench_finder_cursor_move);
criterion_main!(benches);
