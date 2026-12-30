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

fn bench_giant_oneliner(c: &mut Criterion) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let dir = tempdir().unwrap();
    let file = dir.path().join("minified.json");
    let mut json = String::with_capacity(1_100_000);
    json.push('[');
    for i in 0..25_000 {
        if i > 0 {
            json.push(',');
        }
        json.push_str(&format!("{{\"id\":{i},\"name\":\"item_{i}\",\"ok\":true}}"));
    }
    json.push(']');
    std::fs::write(&file, &json).unwrap();

    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    cfg.wrap = true;
    let vendored_queries = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/nvim-treesitter/runtime/queries");
    if vendored_queries.is_dir() {
        cfg.treesitter.query_dirs.push(vendored_queries);
    }
    if let Some(home) = std::env::var_os("HOME") {
        let nvim_parsers = std::path::PathBuf::from(&home).join(".local/share/nvim/site/parser");
        if nvim_parsers.is_dir() {
            cfg.treesitter.parser_dirs.push(nvim_parsers);
        }
    }
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    rt.block_on(ed.open_path(&file)).unwrap();
    // Wait for async background Tree-sitter parse so the benchmark measures real highlighted rendering
    for _ in 0..200 {
        ed.poll_lsp_events();
        if ed
            .syntax_states
            .get(&ed.active_buffer)
            .is_some_and(|s| s.has_tree() || s.is_windowed())
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut surface = Surface::new(120, 40);
    let _ = ed.render(&mut surface);

    let mut group = c.benchmark_group("vee_editor/giant_1mb_oneliner");
    group.sample_size(20);

    // Move cursor to middle of the 1 MiB single line and measure j/k + windowed highlight + render
    let mid = ed.active().rope.len_chars() / 2;
    ed.active_mut().cursors = vee_core::CursorSet::single(vee_core::Cursor::point(mid));
    let _ = ed.render(&mut surface);

    group.bench_function("1mb_json_oneliner_virtual_wrap_jk_and_render", |b| {
        let mut down = true;
        b.iter(|| {
            let k = if down {
                KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE)
            } else {
                KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE)
            };
            down = !down;
            rt.block_on(ed.handle_key(k));
            let pos = ed.render(&mut surface);
            black_box(pos)
        });
    });

    group.bench_function("1mb_json_oneliner_insert_and_render", |b| {
        rt.block_on(ed.handle_key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE)));
        let mut toggle = false;
        b.iter(|| {
            let k = if !toggle {
                KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE)
            } else {
                KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE)
            };
            toggle = !toggle;
            rt.block_on(ed.handle_key(k));
            let pos = ed.render(&mut surface);
            black_box(pos)
        });
        rt.block_on(ed.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
    });

    group.finish();
}

use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use vee_editor::editor::highlight_lsp_hover;
use vee_finder::PickerKind;
use vee_lsp::{LspClient, LspClientKey, LspEvent};
use vee_syntax::SyntaxRegistry;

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

const SAMPLE_RUST_HOVER: &str = "\
```rust
alloc::vec
```
```rust
pub struct Vec<T, A = Global>
where
    A: Allocator,
```
---
# `Vec<T>`

A contiguous growable array type, written as `Vec<T>`, short for **'vector'**.

```rust
let mut vec = Vec::new();
vec.push(1);
vec.push(2);
assert_eq!(vec.len(), 2);
assert_eq!(vec[0], 1);
```

Vectors have `O(1)` indexing, amortized `O(1)` push (to the end) and `O(1)` pop (from the end).
";

fn spawn_bench_mock_lsp(
    rt: &tokio::runtime::Runtime,
) -> (
    Arc<LspClient>,
    tokio::sync::mpsc::UnboundedReceiver<LspEvent>,
) {
    let (client_io, server_io) = tokio::io::duplex(65536);
    let (c_read, c_write) = tokio::io::split(client_io);
    let (s_read, mut s_write) = tokio::io::split(server_io);

    rt.spawn(async move {
        let mut reader = BufReader::new(s_read);
        let mut header = String::new();
        let mut body = Vec::new();
        loop {
            let mut content_len = None;
            loop {
                header.clear();
                let Ok(n) = reader.read_line(&mut header).await else {
                    return;
                };
                if n == 0 {
                    return;
                }
                let trimmed = header.trim();
                if trimmed.is_empty() {
                    break;
                }
                if let Some(rest) = trimmed.strip_prefix("Content-Length:") {
                    content_len = rest.trim().parse::<usize>().ok();
                }
            }
            let Some(len) = content_len else { return };
            body.resize(len, 0);
            if reader.read_exact(&mut body).await.is_err() {
                return;
            }
            let Ok(msg) = serde_json::from_slice::<serde_json::Value>(&body) else {
                return;
            };
            if msg.get("method").and_then(|v| v.as_str()) == Some("textDocument/hover") {
                let id = msg["id"].as_i64().unwrap_or(0);
                let resp = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "contents": { "kind": "markdown", "value": SAMPLE_RUST_HOVER },
                        "range": {
                            "start": { "line": 0, "character": 7 },
                            "end": { "line": 0, "character": 16 }
                        }
                    }
                })
                .to_string();
                let framed = format!("Content-Length: {}\r\n\r\n{}", resp.len(), resp);
                if s_write.write_all(framed.as_bytes()).await.is_err() {
                    return;
                }
                let _ = s_write.flush().await;
            }
        }
    });

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let client =
        rt.block_on(async { Arc::new(LspClient::from_streams("rust", c_write, c_read, tx)) });
    (client, rx)
}

fn bench_lsp_hover(c: &mut Criterion) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let dir = tempdir().unwrap();
    let file = dir.path().join("lib.rs");
    std::fs::write(&file, "pub fn compute_0(x: usize) -> usize { x + 1 }\n").unwrap();

    let registry = SyntaxRegistry::new();
    // Warm the Rust grammar once (editor already has it loaded for the active Rust buffer)
    let _ = registry.get("rust");

    let mut group = c.benchmark_group("vee_editor/lsp_hover");
    group.sample_size(50);

    // 1. Hover Markdown + Tree-sitter fenced code highlighting only
    group.bench_function("highlight_lsp_hover_rust_markdown", |b| {
        b.iter(|| {
            black_box(highlight_lsp_hover(
                SAMPLE_RUST_HOVER,
                Some("rust"),
                &registry,
            ))
        });
    });

    // 2. Raw LspClient::hover JSON-RPC roundtrip over duplex stream
    let (client, _rx) = spawn_bench_mock_lsp(&rt);
    group.bench_function("lsp_client_hover_roundtrip", |b| {
        b.iter(|| {
            let res = rt.block_on(client.hover(&file, 0, 10)).unwrap();
            black_box(res)
        });
    });

    // 3. Full E2E K -> open hover popup -> render -> Esc
    let mut cfg = EditorConfig::default();
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    rt.block_on(ed.open_path(&file)).unwrap();
    ed.lsp_clients.insert(
        LspClientKey::new("rust", std::path::PathBuf::new()),
        client.clone(),
    );
    // Place cursor on `compute_0` (col 7..16)
    rt.block_on(ed.handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::NONE)));
    rt.block_on(ed.handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::NONE)));
    let mut surface = Surface::new(120, 40);
    let _ = ed.render(&mut surface);

    // Warm the hover cache once via async K + poll_lsp_events
    rt.block_on(ed.handle_key(KeyEvent::new(KeyCode::Char('K'), KeyModifiers::SHIFT)));
    for _ in 0..50 {
        ed.poll_lsp_events();
        if ed.cursor_popup.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_micros(100));
    }
    assert!(ed.cursor_popup.is_some(), "expected hover popup to open");
    rt.block_on(ed.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));

    // 3. Pure nanosecond range-aware hover cache lookup (different col inside same symbol range)
    let buf_id = ed.active_buffer;
    let buf_ver = ed.active().version;
    group.bench_function("hover_cache_hit_lookup", |b| {
        b.iter(|| black_box(ed.hover_cache_lookup(buf_id, buf_ver, 0, 12)));
    });

    // 4. Full E2E K -> open hover popup (cached) -> render -> Esc
    group.bench_function("e2e_k_hover_and_render", |b| {
        b.iter(|| {
            rt.block_on(ed.handle_key(KeyEvent::new(KeyCode::Char('K'), KeyModifiers::SHIFT)));
            let pos = ed.render(&mut surface);
            rt.block_on(ed.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
            black_box(pos)
        });
    });

    group.finish();
}

fn bench_format_diff(c: &mut Criterion) {
    let orig = generate_rust_source(5_000);
    let formatted = orig.replacen(
        "compute_2500(x: usize, y: usize)",
        "compute_2500(\n    x: usize,\n    y: usize,\n)",
        1,
    );
    let mut group = c.benchmark_group("vee_editor/format_diff");
    group.sample_size(50);
    group.bench_function("diff_to_transaction_5k_lines_localized", |b| {
        b.iter(|| black_box(vee_format::diff_to_transaction(&orig, &formatted)));
    });
    group.finish();
}

criterion_group!(
    benches,
    bench_e2e_keystroke_to_frame,
    bench_giant_oneliner,
    bench_finder_cursor_move,
    bench_lsp_hover,
    bench_format_diff
);
criterion_main!(benches);
