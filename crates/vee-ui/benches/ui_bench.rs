use criterion::{Criterion, criterion_group, criterion_main};
use std::hint::black_box;
use vee_core::{
    Buffer, BufferId, BufferKind, Cursor, CursorSet, DiffEmphasisSpan, DiffLineKind, GitSignKind,
    HighlightSpan,
};
use vee_ui::{Surface, Theme, ViewportOptions, render_buffer};

fn generate_rust_source(lines: usize) -> String {
    let mut s = String::with_capacity(lines * 64);
    for i in 0..lines {
        s.push_str(&format!(
            "pub fn compute_{i}(x: usize, y: usize) -> usize {{ let z = x + y + {i}; z * 2 }}\n"
        ));
    }
    s
}

fn bench_viewport_render(c: &mut Criterion) {
    let mut group = c.benchmark_group("vee_ui/viewport");
    let src = generate_rust_source(10_000);
    let mut buf = Buffer::new(BufferId(1), BufferKind::Scratch("bench.rs".into()), &src);

    // Populate realistic highlight spans across the 10k-line file
    let mut spans = Vec::with_capacity(50_000);
    for line in 0..10_000 {
        let start = buf.rope.line_to_byte(line);
        spans.push(HighlightSpan {
            start_byte: start,
            end_byte: start + 3,
            capture: "keyword".into(),
        });
        spans.push(HighlightSpan {
            start_byte: start + 4,
            end_byte: start + 6,
            capture: "keyword".into(),
        });
        spans.push(HighlightSpan {
            start_byte: start + 7,
            end_byte: start + 18,
            capture: "function".into(),
        });
        if line % 5 == 0 {
            buf.git_signs.insert(line, GitSignKind::Modified);
        }
    }
    buf.highlights = spans;
    buf.scroll_line = 5_000;

    let theme = Theme::default();
    let opts = ViewportOptions::default();

    group.bench_function("render_120x40_1_cursor_mid_10k_file", |b| {
        let mut surface = Surface::new(120, 40);
        let mut out = Vec::with_capacity(64 * 1024);
        b.iter(|| {
            surface.clear(theme.normal);
            let pos = render_buffer(&mut surface, &buf, &theme, &opts);
            out.clear();
            surface.flush(&mut out).unwrap();
            black_box((pos, out.len()))
        });
    });

    // 1,000 simultaneous cursors
    let cursors: Vec<Cursor> = (0..1_000)
        .map(|i| Cursor::point(buf.rope.line_to_char(i * 10)))
        .collect();
    buf.cursors = CursorSet::from_cursors(cursors, 500);

    group.bench_function("render_200x60_1000_cursors_mid_10k_file", |b| {
        let mut surface = Surface::new(200, 60);
        let mut out = Vec::with_capacity(128 * 1024);
        b.iter(|| {
            surface.clear(theme.normal);
            let pos = render_buffer(&mut surface, &buf, &theme, &opts);
            out.clear();
            surface.flush(&mut out).unwrap();
            black_box((pos, out.len()))
        });
    });

    // 1 MiB single-line minified file: virtual wrapped & unwrapped viewport renders mid-line
    let giant_line = "pub fn compute(x:usize)->usize{x+1};".repeat(30_000);
    let mut giant_buf = Buffer::new(
        BufferId(2),
        BufferKind::Scratch("minified.rs".into()),
        &giant_line,
    );
    giant_buf.scroll_line = 0;
    giant_buf.scroll_sub_row = 4_000;
    let wrap_opts = ViewportOptions {
        wrap: true,
        ..Default::default()
    };

    group.bench_function("render_120x40_wrapped_mid_1mb_oneliner", |b| {
        let mut surface = Surface::new(120, 40);
        let mut out = Vec::with_capacity(64 * 1024);
        b.iter(|| {
            surface.clear(theme.normal);
            let pos = render_buffer(&mut surface, &giant_buf, &theme, &wrap_opts);
            out.clear();
            surface.flush(&mut out).unwrap();
            black_box((pos, out.len()))
        });
    });

    giant_buf.scroll_sub_row = 0;
    giant_buf.scroll_col = 500_000;
    let nowrap_opts = ViewportOptions {
        wrap: false,
        ..Default::default()
    };

    group.bench_function("render_120x40_nowrap_mid_1mb_oneliner", |b| {
        let mut surface = Surface::new(120, 40);
        let mut out = Vec::with_capacity(64 * 1024);
        b.iter(|| {
            surface.clear(theme.normal);
            let pos = render_buffer(&mut surface, &giant_buf, &theme, &nowrap_opts);
            out.clear();
            surface.flush(&mut out).unwrap();
            black_box((pos, out.len()))
        });
    });

    // GitHub-style diff viewport (syntax highlights + full-line alpha bg + intraline emphasis)
    let mut diff_src = String::with_capacity(1000 * 64);
    for i in 0..250 {
        diff_src.push_str(&format!("@@ -{0},4 +{0},4 @@ fn compute_{i}\n", i * 4 + 1));
        diff_src.push_str(&format!(" pub fn compute_{i}(x: usize) -> usize {{\n"));
        diff_src.push_str(&format!("-    let val = x + {i};\n"));
        diff_src.push_str(&format!("+    let val = x * {};\n", i + 1));
    }
    let mut diff_buf = Buffer::new(
        BufferId(3),
        BufferKind::GitDiff {
            title: "bench.rs".into(),
            repo_root: std::path::PathBuf::from("."),
        },
        &diff_src,
    );
    let mut diff_spans = Vec::with_capacity(4_000);
    let mut diff_emph = Vec::with_capacity(500);
    for line in 0..diff_buf.line_count() {
        let lb = diff_buf.rope.line_to_byte(line);
        match line % 4 {
            0 => {
                diff_buf.diff_lines.insert(line, DiffLineKind::HunkHeader);
                diff_spans.push(HighlightSpan {
                    start_byte: lb,
                    end_byte: lb + 15,
                    capture: "diff.hunk".into(),
                });
            }
            2 => {
                diff_buf.diff_lines.insert(line, DiffLineKind::Deleted);
                diff_spans.push(HighlightSpan {
                    start_byte: lb,
                    end_byte: lb + 1,
                    capture: "diff.minus".into(),
                });
                diff_spans.push(HighlightSpan {
                    start_byte: lb + 5,
                    end_byte: lb + 8,
                    capture: "keyword".into(),
                });
                diff_emph.push(DiffEmphasisSpan {
                    start_byte: lb + 17,
                    end_byte: lb + 18,
                    kind: DiffLineKind::Deleted,
                });
            }
            3 => {
                diff_buf.diff_lines.insert(line, DiffLineKind::Added);
                diff_spans.push(HighlightSpan {
                    start_byte: lb,
                    end_byte: lb + 1,
                    capture: "diff.plus".into(),
                });
                diff_spans.push(HighlightSpan {
                    start_byte: lb + 5,
                    end_byte: lb + 8,
                    capture: "keyword".into(),
                });
                diff_emph.push(DiffEmphasisSpan {
                    start_byte: lb + 17,
                    end_byte: lb + 18,
                    kind: DiffLineKind::Added,
                });
            }
            _ => {
                diff_spans.push(HighlightSpan {
                    start_byte: lb + 1,
                    end_byte: lb + 4,
                    capture: "keyword".into(),
                });
            }
        }
    }
    diff_buf.highlights = diff_spans;
    diff_buf.diff_emphasis = diff_emph;
    diff_buf.scroll_line = 200;

    group.bench_function("render_120x40_github_diff_with_syntax_and_emphasis", |b| {
        let mut surface = Surface::new(120, 40);
        let mut out = Vec::with_capacity(64 * 1024);
        b.iter(|| {
            surface.clear(theme.normal);
            let pos = render_buffer(&mut surface, &diff_buf, &theme, &opts);
            out.clear();
            surface.flush(&mut out).unwrap();
            black_box((pos, out.len()))
        });
    });

    group.finish();
}

criterion_group!(benches, bench_viewport_render);
criterion_main!(benches);
