use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use ropey::Rope;
use std::hint::black_box;
use vee_core::motion;
use vee_core::{Assoc, Change, Cursor, CursorSet, Transaction, UndoTree};

fn generate_rust_source(lines: usize) -> String {
    let mut s = String::with_capacity(lines * 48);
    for i in 0..lines {
        s.push_str(&format!(
            "pub fn compute_{i}(x: usize, y: usize) -> usize {{ let z = x + y + {i}; z * 2 }}\n"
        ));
    }
    s
}

fn bench_multicursor_tx(c: &mut Criterion) {
    let mut group = c.benchmark_group("vee_core/multicursor_tx");
    let src = generate_rust_source(10_000);
    let base_rope = Rope::from_str(&src);

    for &cursor_count in &[1usize, 100, 1_000, 5_000] {
        let step = (base_rope.len_lines() / cursor_count).max(1);
        let cursors: Vec<Cursor> = (0..cursor_count)
            .map(|i| {
                let line = (i * step).min(base_rope.len_lines() - 1);
                Cursor::point(base_rope.line_to_char(line) + 7)
            })
            .collect();
        let base_set = CursorSet::from_cursors(cursors, 0);

        group.bench_with_input(
            BenchmarkId::from_parameter(cursor_count),
            &cursor_count,
            |b, _| {
                b.iter(|| {
                    let mut rope = base_rope.clone();
                    let mut cset = base_set.clone();
                    let changes: Vec<Change> = cset
                        .cursors()
                        .iter()
                        .map(|cur| Change::insert(cur.head, "fast_"))
                        .collect();
                    let tx = Transaction::from_changes(changes);
                    let (inv, _) = tx.apply(&mut rope);
                    cset.map_through(&tx, Assoc::After, rope.len_chars());
                    black_box((rope.len_chars(), cset.len(), inv.changes().len()))
                });
            },
        );
    }
    group.finish();
}

fn bench_undotree(c: &mut Criterion) {
    let mut group = c.benchmark_group("vee_core/undotree");
    group.bench_function("500_edits_branch_and_time_travel", |b| {
        b.iter(|| {
            let mut rope = Rope::from_str("seed text\n");
            let mut tree = UndoTree::new();
            for i in 0..250 {
                let pos = rope.len_chars();
                let tx = Transaction::from_changes(vec![Change::insert(pos, "x")]);
                let (inv, _) = tx.apply(&mut rope);
                tree.record(
                    tx,
                    inv,
                    CursorSet::single(Cursor::point(pos)),
                    CursorSet::single(Cursor::point(pos + 1)),
                    format!("e{i}"),
                );
            }
            for _ in 0..100 {
                tree.undo(&mut rope);
            }
            for i in 0..50 {
                let pos = rope.len_chars();
                let tx = Transaction::from_changes(vec![Change::insert(pos, "y")]);
                let (inv, _) = tx.apply(&mut rope);
                tree.record(
                    tx,
                    inv,
                    CursorSet::single(Cursor::point(pos)),
                    CursorSet::single(Cursor::point(pos + 1)),
                    format!("b{i}"),
                );
            }
            tree.earlier(&mut rope, 60);
            tree.later(&mut rope, 60);
            black_box(rope.len_chars())
        });
    });
    group.finish();
}

fn bench_search_and_motions(c: &mut Criterion) {
    let mut group = c.benchmark_group("vee_core/search_and_motions");
    let src = generate_rust_source(10_000);
    let rope = Rope::from_str(&src);

    group.bench_function("find_all_occurrences_10k_lines", |b| {
        b.iter(|| {
            let matches = motion::find_all_occurrences(&rope, "compute_500");
            black_box(matches.len())
        });
    });

    group.bench_function("search_rope_case_insensitive_10k_lines", |b| {
        let opts = motion::SearchOptions::default();
        b.iter(|| {
            let matches = motion::search_rope(&rope, "compute_500", opts).unwrap();
            black_box(matches.len())
        });
    });

    group.bench_function("search_rope_regex_10k_lines", |b| {
        let opts = motion::SearchOptions::default();
        b.iter(|| {
            let matches = motion::search_rope(&rope, r"^pub fn compute_50\d+\(", opts).unwrap();
            black_box(matches.len())
        });
    });

    group.bench_function("search_rope_in_ranges_100_lines_of_10k", |b| {
        let opts = motion::SearchOptions::default();
        let start = rope.line_to_char(5_000);
        let end = motion::line_last_char(&rope, 5_099, true);
        b.iter(|| {
            let matches =
                motion::search_rope_in_ranges(&rope, &[(start, end)], r"compute_\d+", opts)
                    .unwrap();
            black_box(matches.len())
        });
    });

    group.bench_function("transform_case_toggle_10k_lines", |b| {
        b.iter(|| {
            let out = motion::transform_case(&src, motion::CaseOp::Toggle);
            black_box(out.len())
        });
    });

    group.bench_function("word_forward_1000_steps", |b| {
        b.iter(|| {
            let pos = motion::move_word_forward(&rope, 0, 1000, false);
            black_box(pos)
        });
    });

    group.bench_function("spider_word_forward_1000_steps", |b| {
        let opts = motion::SpiderOptions::default();
        b.iter(|| {
            let pos = motion::spider_move_w(&rope, 0, 1000, opts);
            black_box(pos)
        });
    });

    group.bench_function("hop_camel_case_viewport_40_lines", |b| {
        b.iter(|| {
            let mut count = 0usize;
            for line_idx in 0..40 {
                let s = rope.line(line_idx).to_string();
                let trimmed = s.trim_end_matches(['\n', '\r']);
                count += motion::camel_case_positions(trimmed).len();
            }
            black_box(count)
        });
    });

    // 1 MiB single-line minified file virtual wrapping & navigation
    let giant_line = "pub fn compute(x:usize)->usize{x+1};".repeat(30_000); // ~1.08 MiB on 1 line
    let giant_rope = Rope::from_str(&giant_line);
    group.bench_function("giant_1mb_oneliner_virtual_wrap_down_up", |b| {
        let mut pos = 500_000usize;
        let mut sticky = None;
        let mut down = true;
        b.iter(|| {
            pos = if down {
                motion::move_down_wrapped(&giant_rope, pos, 5, &mut sticky, 120, false)
            } else {
                motion::move_up_wrapped(&giant_rope, pos, 5, &mut sticky, 120, false)
            };
            down = !down;
            black_box(pos)
        });
    });
    group.finish();
}

criterion_group!(
    benches,
    bench_multicursor_tx,
    bench_undotree,
    bench_search_and_motions
);
criterion_main!(benches);
