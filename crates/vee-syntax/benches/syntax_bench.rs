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

fn bench_treesitter_parse(c: &mut Criterion) {
    let reg = SyntaxRegistry::new();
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

criterion_group!(benches, bench_treesitter_parse);
criterion_main!(benches);
