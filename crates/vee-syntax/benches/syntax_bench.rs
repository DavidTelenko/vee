use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use ropey::Rope;
use std::hint::black_box;
use vee_core::{Change, Transaction};
use vee_syntax::{SyntaxRegistry, SyntaxState};

fn generate_rust_source(lines: usize) -> String {
    let mut s = String::with_capacity(lines * 64);
    for i in 0..lines {
        s.push_str(&format!(
            "pub fn compute_{i}(x: usize, y: usize) -> usize {{ let z = x + y + {i}; z * 2 }}\n"
        ));
    }
    s
}

fn bench_registry() -> SyntaxRegistry {
    let mut cfg = vee_syntax::SyntaxConfig::default();
    if let Some(home) = std::env::var_os("HOME") {
        let nvim_parsers = std::path::PathBuf::from(&home).join(".local/share/nvim/site/parser");
        if nvim_parsers.is_dir() && !cfg.parser_dirs.contains(&nvim_parsers) {
            cfg.parser_dirs.push(nvim_parsers);
        }
    }
    SyntaxRegistry::with_config(cfg)
}

fn bench_treesitter_parse(c: &mut Criterion) {
    let reg = bench_registry();
    let mut group = c.benchmark_group("vee_syntax/treesitter_parse");
    group.sample_size(20);

    for &lines in &[1_000usize, 10_000] {
        let src = generate_rust_source(lines);
        let rope = Rope::from_str(&src);

        group.bench_with_input(BenchmarkId::new("full_parse", lines), &lines, |b, _| {
            b.iter(|| {
                let mut st = SyntaxState::new("rust", &reg).unwrap();
                st.parse_full(&rope);
                black_box(&st);
            });
        });

        let mut st = SyntaxState::new("rust", &reg).unwrap();
        st.parse_full(&rope);
        let mid_char = rope.line_to_char(lines / 2) + 7;

        group.bench_with_input(
            BenchmarkId::new("incremental_single_edit", lines),
            &lines,
            |b, _| {
                let mut cur_rope = rope.clone();
                let mut toggle = false;
                b.iter(|| {
                    let tx = if !toggle {
                        Transaction::from_changes(vec![Change::insert(mid_char, "a")])
                    } else {
                        Transaction::from_changes(vec![Change::delete(mid_char, mid_char + 1)])
                    };
                    toggle = !toggle;
                    let (_, edits) = tx.apply(&mut cur_rope);
                    st.apply_edits(&cur_rope, &edits);
                    black_box(cur_rope.len_bytes())
                });
            },
        );

        group.bench_with_input(
            BenchmarkId::new("highlights_query", lines),
            &lines,
            |b, _| {
                b.iter(|| {
                    let spans = st.highlights(&rope, &reg);
                    black_box(spans.len())
                });
            },
        );

        let vis_start = rope.line_to_byte(lines / 2);
        let vis_end = rope.line_to_byte((lines / 2 + 60).min(lines));
        group.bench_with_input(
            BenchmarkId::new("highlights_viewport_60_lines", lines),
            &lines,
            |b, _| {
                b.iter(|| {
                    let spans = st.highlights_in_range(&rope, &reg, vis_start..vis_end);
                    black_box(spans.len())
                });
            },
        );
    }
    group.finish();
}

fn bench_match_bracket(c: &mut Criterion) {
    let reg = bench_registry();
    let Ok(mut st) = SyntaxState::new("rust", &reg) else {
        return;
    };

    // Wrap 10,000 lines inside a single `mod big { ... }` block so matching the closing `}`
    // spans the entire file (mirrors `mod tests { ... }` in `editor.rs`).
    let mut src = String::from("mod big {\n");
    src.push_str(&generate_rust_source(10_000));
    src.push_str("}\n");
    let rope = Rope::from_str(&src);
    st.parse_full(&rope);
    let close_brace = rope.byte_to_char(src.rfind('}').unwrap());

    let mut group = c.benchmark_group("vee_syntax/match_bracket_10k_lines");
    group.bench_function("treesitter_ast", |b| {
        b.iter(|| black_box(st.match_bracket(&rope, close_brace)));
    });
    group.bench_function("plaintext_scan", |b| {
        b.iter(|| black_box(vee_core::motion::match_bracket(&rope, close_brace)));
    });
    group.finish();
}

fn bench_giant_oneliner_syntax(c: &mut Criterion) {
    let reg = bench_registry();
    let Ok(mut st) = SyntaxState::new("json", &reg) else {
        return;
    };
    let mut json = String::with_capacity(1_100_000);
    json.push('[');
    for i in 0..25_000 {
        if i > 0 {
            json.push(',');
        }
        json.push_str(&format!("{{\"id\":{i},\"name\":\"item_{i}\",\"ok\":true}}"));
    }
    json.push(']');
    let rope = Rope::from_str(&json);
    st.parse_full(&rope);

    let mut group = c.benchmark_group("vee_syntax/giant_1mb_oneliner_json");
    group.sample_size(20);

    let mid = rope.len_bytes() / 2;
    group.bench_function("highlights_window_5kb", |b| {
        b.iter(|| {
            let spans = st.highlights_in_range(&rope, &reg, mid..(mid + 5_120));
            black_box(spans.len())
        });
    });

    let mid_char = rope.byte_to_char(mid);
    group.bench_function("incremental_single_edit", |b| {
        let mut cur_rope = rope.clone();
        let mut toggle = false;
        b.iter(|| {
            let tx = if !toggle {
                Transaction::from_changes(vec![Change::insert(mid_char, " ")])
            } else {
                Transaction::from_changes(vec![Change::delete(mid_char, mid_char + 1)])
            };
            toggle = !toggle;
            let (_, edits) = tx.apply(&mut cur_rope);
            st.apply_edits(&cur_rope, &edits);
            black_box(cur_rope.len_bytes())
        });
    });

    group.finish();
}

criterion_group!(
    benches,
    bench_treesitter_parse,
    bench_match_bracket,
    bench_giant_oneliner_syntax
);
criterion_main!(benches);
