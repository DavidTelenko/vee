//! Ported test suite from `oil.nvim/tests/` (`parser_spec.lua`, `mutator_spec.lua`,
//! `files_spec.lua`, `regression_spec.lua`) verifying 1:1 parity and filesystem safety.

use std::fs;
use std::path::PathBuf;

use tempfile::tempdir;
use vee_oil::{
    EntryKind, FsOp, OilCache, OilDiff, OilView, create_actions_from_diffs, enforce_action_order,
    execute_operations, parse_buffer,
};

fn synthetic_view(cache: &OilCache, dir: PathBuf) -> OilView {
    let mut entries: Vec<_> = cache
        .list_dir(&dir)
        .map(|m| m.values().cloned().collect())
        .unwrap_or_default();
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    OilView {
        dir,
        show_hidden: true,
        entries,
        id_width: cache.id_width(),
    }
}

// ============================================================================
// Ported from `tests/parser_spec.lua`
// ============================================================================

#[test]
fn parser_detects_new_files_dirs_and_links() {
    let cache = OilCache::new();
    let dir = PathBuf::from("/virtual/foo");
    let view = synthetic_view(&cache, dir);

    let (diffs, errs) = parse_buffer(&cache, &view, "a.txt");
    assert!(errs.is_empty());
    assert_eq!(
        diffs,
        vec![OilDiff::New {
            name: "a.txt".into(),
            kind: EntryKind::File,
            id: None,
            link_target: None,
        }]
    );

    let (diffs, errs) = parse_buffer(&cache, &view, "foo/");
    assert!(errs.is_empty());
    assert_eq!(
        diffs,
        vec![OilDiff::New {
            name: "foo".into(),
            kind: EntryKind::Dir,
            id: None,
            link_target: None,
        }]
    );

    let (diffs, errs) = parse_buffer(&cache, &view, "a.txt -> b.txt");
    assert!(errs.is_empty());
    assert_eq!(
        diffs,
        vec![OilDiff::New {
            name: "a.txt".into(),
            kind: EntryKind::Symlink,
            id: None,
            link_target: Some("b.txt".into()),
        }]
    );
}

#[test]
fn parser_detects_deleted_files_dirs_and_links() {
    let mut cache = OilCache::new();
    let dir = PathBuf::from("/virtual/foo");
    let f = cache.create_and_store_entry(&dir, "a.txt", EntryKind::File, None, false);
    let d = cache.create_and_store_entry(&dir, "bar", EntryKind::Dir, None, false);
    let l = cache.create_and_store_entry(
        &dir,
        "link.txt",
        EntryKind::Symlink,
        Some("b.txt".into()),
        false,
    );
    let view = synthetic_view(&cache, dir);

    let (diffs, errs) = parse_buffer(&cache, &view, "");
    assert!(errs.is_empty());
    assert_eq!(
        diffs,
        vec![
            OilDiff::Delete {
                name: "a.txt".into(),
                id: f.id,
            },
            OilDiff::Delete {
                name: "bar".into(),
                id: d.id,
            },
            OilDiff::Delete {
                name: "link.txt".into(),
                id: l.id,
            },
        ]
    );
}

#[test]
fn parser_ignores_empty_and_whitespace_lines_and_slash_only() {
    let mut cache = OilCache::new();
    let dir = PathBuf::from("/virtual/foo");
    let f = cache.create_and_store_entry(&dir, "a.txt", EntryKind::File, None, false);
    let view = synthetic_view(&cache, dir);

    let text = format!("/{} a.txt\n\n     \n/\n", f.id);
    let (diffs, errs) = parse_buffer(&cache, &view, &text);
    assert!(errs.is_empty());
    assert!(diffs.is_empty());
}

#[test]
fn parser_errors_on_malformed_id_empty_name_unknown_id_leading_slash_and_dupes() {
    let mut cache = OilCache::new();
    let dir = PathBuf::from("/virtual/foo");
    let f = cache.create_and_store_entry(&dir, "a.txt", EntryKind::File, None, false);
    let view = synthetic_view(&cache, dir);

    let (_, errs) = parse_buffer(&cache, &view, "/008");
    assert_eq!(errs.len(), 1);
    assert_eq!(errs[0].message, "Malformed ID at start of line");

    let (_, errs) = parse_buffer(&cache, &view, &format!("/{} /", f.id));
    assert_eq!(errs.len(), 1);
    assert_eq!(errs[0].message, "No filename found");

    let (_, errs) = parse_buffer(&cache, &view, "/999 ghost.txt");
    assert_eq!(errs.len(), 1);
    assert!(errs[0].message.contains("Could not find existing entry"));

    let (_, errs) = parse_buffer(&cache, &view, "/abs.txt");
    assert_eq!(errs.len(), 1);
    assert_eq!(errs[0].message, "Paths cannot start with '/'");

    let (_, errs) = parse_buffer(&cache, &view, "foo\nfoo/");
    assert_eq!(errs.len(), 1);
    assert!(errs[0].message.contains("duplicate filename"));

    let (_, errs) = parse_buffer(&cache, &view, &format!("a.txt\n/{} a.txt", f.id));
    assert_eq!(errs.len(), 1);
    assert!(errs[0].message.contains("duplicate filename"));
}

#[test]
fn parser_parses_rename_and_feat_rename_move_into_new_directories() {
    let mut cache = OilCache::new();
    let dir = PathBuf::from("/virtual/foo");
    let file = cache.create_and_store_entry(&dir, "a.txt", EntryKind::File, None, false);
    let sub = cache.create_and_store_entry(&dir, "0.7", EntryKind::Dir, None, false);
    let view = synthetic_view(&cache, dir);

    // Rename file in-place -> delete + new
    let (diffs, errs) = parse_buffer(
        &cache,
        &view,
        &format!("/{} b.txt\n/{} 0.7/", file.id, sub.id),
    );
    assert!(errs.is_empty());
    assert_eq!(
        diffs,
        vec![
            OilDiff::New {
                name: "b.txt".into(),
                kind: EntryKind::File,
                id: Some(file.id),
                link_target: None,
            },
            OilDiff::Delete {
                name: "a.txt".into(),
                id: file.id,
            },
        ]
    );

    // Move file into a new directory by renaming (`feat/rename-move`)
    let (diffs, errs) = parse_buffer(
        &cache,
        &view,
        &format!("/{} new/a.txt\n/{} 0.7/", file.id, sub.id),
    );
    assert!(errs.is_empty());
    assert_eq!(
        diffs,
        vec![
            OilDiff::New {
                name: "new".into(),
                kind: EntryKind::Dir,
                id: None,
                link_target: None,
            },
            OilDiff::New {
                name: "new/a.txt".into(),
                kind: EntryKind::File,
                id: Some(file.id),
                link_target: None,
            },
            OilDiff::Delete {
                name: "a.txt".into(),
                id: file.id,
            },
        ]
    );

    // Move directory into a new directory by renaming
    let (diffs, errs) = parse_buffer(
        &cache,
        &view,
        &format!("/{} a.txt\n/{} exercises/0.7/", file.id, sub.id),
    );
    assert!(errs.is_empty());
    assert_eq!(
        diffs,
        vec![
            OilDiff::New {
                name: "exercises".into(),
                kind: EntryKind::Dir,
                id: None,
                link_target: None,
            },
            OilDiff::New {
                name: "exercises/0.7".into(),
                kind: EntryKind::Dir,
                id: Some(sub.id),
                link_target: None,
            },
            OilDiff::Delete {
                name: "0.7".into(),
                id: sub.id,
            },
        ]
    );

    // Move file into nested new directories by renaming
    let (diffs, errs) = parse_buffer(
        &cache,
        &view,
        &format!("/{} one/two/a.txt\n/{} 0.7/", file.id, sub.id),
    );
    assert!(errs.is_empty());
    assert_eq!(
        diffs,
        vec![
            OilDiff::New {
                name: "one/two".into(),
                kind: EntryKind::Dir,
                id: None,
                link_target: None,
            },
            OilDiff::New {
                name: "one/two/a.txt".into(),
                kind: EntryKind::File,
                id: Some(file.id),
                link_target: None,
            },
            OilDiff::Delete {
                name: "a.txt".into(),
                id: file.id,
            },
        ]
    );
}

#[test]
fn parser_detects_trailing_slash_type_change_and_link_target_slash_equivalence() {
    let mut cache = OilCache::new();
    let dir = PathBuf::from("/virtual/foo");
    let file = cache.create_and_store_entry(&dir, "foo", EntryKind::File, None, false);
    let link =
        cache.create_and_store_entry(&dir, "mydir", EntryKind::Symlink, Some("dir/".into()), true);
    let view = synthetic_view(&cache, dir);

    // Adding trailing slash to file -> delete + create dir; link target trailing slash unchanged -> no diff
    let (diffs, errs) = parse_buffer(
        &cache,
        &view,
        &format!("/{} foo/\n/{} mydir/ -> dir/", file.id, link.id),
    );
    assert!(errs.is_empty());
    assert_eq!(
        diffs,
        vec![
            OilDiff::New {
                name: "foo".into(),
                kind: EntryKind::Dir,
                id: None,
                link_target: None,
            },
            OilDiff::Delete {
                name: "foo".into(),
                id: file.id,
            },
        ]
    );
}

// ============================================================================
// Ported from `tests/mutator_spec.lua`
// ============================================================================

#[test]
fn mutator_builds_create_delete_copy_move_and_orders_move_plus_create() {
    let mut cache = OilCache::new();
    let dir = PathBuf::from("/virtual/nonexistent_oil_dir");
    let file = cache.create_and_store_entry(&dir, "a.txt", EntryKind::File, None, false);

    // Empty diffs -> empty ops
    let ops = create_actions_from_diffs(&cache, &[(&dir, vec![])]).unwrap();
    assert!(ops.is_empty());

    // MOVE + CREATE same path (`a.txt` moved to `b.txt`, new `a.txt` created) -> MOVE must run first!
    let ops = create_actions_from_diffs(
        &cache,
        &[(
            &dir,
            vec![
                OilDiff::Delete {
                    name: "a.txt".into(),
                    id: file.id,
                },
                OilDiff::New {
                    name: "b.txt".into(),
                    kind: EntryKind::File,
                    id: Some(file.id),
                    link_target: None,
                },
                OilDiff::New {
                    name: "a.txt".into(),
                    kind: EntryKind::File,
                    id: None,
                    link_target: None,
                },
            ],
        )],
    )
    .unwrap();
    assert_eq!(
        ops,
        vec![
            FsOp::Rename {
                from: dir.join("a.txt"),
                to: dir.join("b.txt"),
            },
            FsOp::CreateFile(dir.join("a.txt")),
        ]
    );
}

#[test]
fn mutator_resolves_move_loops_via_temp_path() {
    let mut cache = OilCache::new();
    let dir = PathBuf::from("/virtual/nonexistent_oil_loop");
    let a = cache.create_and_store_entry(&dir, "a.txt", EntryKind::File, None, false);
    let b = cache.create_and_store_entry(&dir, "b.txt", EntryKind::File, None, false);

    let ops = create_actions_from_diffs(
        &cache,
        &[(
            &dir,
            vec![
                OilDiff::Delete {
                    name: "a.txt".into(),
                    id: a.id,
                },
                OilDiff::New {
                    name: "b.txt".into(),
                    kind: EntryKind::File,
                    id: Some(a.id),
                    link_target: None,
                },
                OilDiff::Delete {
                    name: "b.txt".into(),
                    id: b.id,
                },
                OilDiff::New {
                    name: "a.txt".into(),
                    kind: EntryKind::File,
                    id: Some(b.id),
                    link_target: None,
                },
            ],
        )],
    )
    .unwrap();
    assert_eq!(ops.len(), 3);
    assert!(
        matches!(&ops[0], FsOp::Rename { from, to } if *from == dir.join("a.txt") && to.to_string_lossy().contains("__oil_tmp_"))
    );
    assert_eq!(
        ops[1],
        FsOp::Rename {
            from: dir.join("b.txt"),
            to: dir.join("a.txt"),
        }
    );
    assert!(
        matches!(&ops[2], FsOp::Rename { from, to } if from.to_string_lossy().contains("__oil_tmp_") && *to == dir.join("b.txt"))
    );
}

#[test]
fn mutator_enforces_parent_child_dependency_order() {
    // 1. Creates files inside dir before move: CREATE /a/hi.txt BEFORE MOVE /a -> /b
    let move_ab = FsOp::Rename {
        from: PathBuf::from("/a"),
        to: PathBuf::from("/b"),
    };
    let create_hi = FsOp::CreateFile(PathBuf::from("/a/hi.txt"));
    let ordered = enforce_action_order(vec![move_ab.clone(), create_hi.clone()]).unwrap();
    assert_eq!(ordered, vec![create_hi, move_ab]);

    // 2. Moves file out of parent before deleting parent: MOVE /a/b.txt -> /b.txt BEFORE DELETE /a
    let move_out = FsOp::Rename {
        from: PathBuf::from("/a/b.txt"),
        to: PathBuf::from("/b.txt"),
    };
    let del_a = FsOp::Delete {
        path: PathBuf::from("/a"),
        is_dir: true,
    };
    let ordered = enforce_action_order(vec![del_a.clone(), move_out.clone()]).unwrap();
    assert_eq!(ordered, vec![move_out, del_a]);

    // 3. Parent-child move ordering: MOVE /a/b -> /b BEFORE MOVE /a -> /b/a
    let move1 = FsOp::Rename {
        from: PathBuf::from("/a/b"),
        to: PathBuf::from("/b"),
    };
    let move2 = FsOp::Rename {
        from: PathBuf::from("/a"),
        to: PathBuf::from("/b/a"),
    };
    let ordered = enforce_action_order(vec![move2.clone(), move1.clone()]).unwrap();
    assert_eq!(ordered, vec![move1, move2]);

    // 4. Delete inside moved folder: DELETE /a/b.txt BEFORE MOVE /a -> /b
    let del_child = FsOp::Delete {
        path: PathBuf::from("/a/b.txt"),
        is_dir: false,
    };
    let move_dir = FsOp::Rename {
        from: PathBuf::from("/a"),
        to: PathBuf::from("/b"),
    };
    let ordered = enforce_action_order(vec![move_dir.clone(), del_child.clone()]).unwrap();
    assert_eq!(ordered, vec![del_child, move_dir]);
}

#[test]
fn mutator_rejects_moving_or_copying_parent_directory_into_itself() {
    let move_loop = FsOp::Rename {
        from: PathBuf::from("/a"),
        to: PathBuf::from("/a/b"),
    };
    assert!(enforce_action_order(vec![move_loop]).is_err());

    let copy_loop = FsOp::Copy {
        from: PathBuf::from("/a"),
        to: PathBuf::from("/a/b"),
    };
    assert!(enforce_action_order(vec![copy_loop]).is_err());

    let nested_copy_loop = FsOp::Copy {
        from: PathBuf::from("/a"),
        to: PathBuf::from("/a/b/a"),
    };
    assert!(enforce_action_order(vec![nested_copy_loop]).is_err());
}

#[test]
fn mutator_expands_brace_alternations_and_deduplicates_nested_dirs() {
    let cache = OilCache::new();
    let dir = PathBuf::from("/virtual/nonexistent_brace");
    let ops = create_actions_from_diffs(
        &cache,
        &[(
            &dir,
            vec![
                OilDiff::New {
                    name: "foo/bar/mod.{js,test.js}".into(),
                    kind: EntryKind::File,
                    id: None,
                    link_target: None,
                },
                OilDiff::New {
                    name: "foo/bar/extra.js".into(),
                    kind: EntryKind::File,
                    id: None,
                    link_target: None,
                },
            ],
        )],
    )
    .unwrap();
    // `foo` and `foo/bar` each created once, before the 3 files
    assert_eq!(ops.len(), 5);
    assert_eq!(ops[0], FsOp::CreateDir(dir.join("foo")));
    assert_eq!(ops[1], FsOp::CreateDir(dir.join("foo/bar")));
    assert!(ops.contains(&FsOp::CreateFile(dir.join("foo/bar/mod.js"))));
    assert!(ops.contains(&FsOp::CreateFile(dir.join("foo/bar/mod.test.js"))));
    assert!(ops.contains(&FsOp::CreateFile(dir.join("foo/bar/extra.js"))));
}

// ============================================================================
// Ported from `tests/files_spec.lua` & `tests/regression_spec.lua` (real disk!)
// ============================================================================

#[test]
fn files_cross_dir_move_copy_multi_copy_and_hidden_safety_on_disk() {
    let tmp = tempdir().unwrap();
    let dir_a = tmp.path().join("a");
    let dir_b = tmp.path().join("b");
    let dir_c = tmp.path().join("c");
    fs::create_dir_all(&dir_a).unwrap();
    fs::create_dir_all(dir_b.join("top_dir")).unwrap();
    fs::create_dir_all(&dir_c).unwrap();

    fs::write(dir_a.join("move_me.txt"), "move payload").unwrap();
    fs::write(dir_a.join("copy_me.txt"), "copy payload").unwrap();
    fs::write(dir_a.join("split_me.txt"), "split payload").unwrap();
    fs::write(dir_a.join(".secret"), "do not delete").unwrap();
    fs::write(dir_b.join("top_dir/keep.txt"), "keep").unwrap();

    let mut cache = OilCache::new();
    // Open dir_a with show_hidden = false: `.secret` is hidden and MUST NOT be deleted!
    let view_a = cache.open_view(&dir_a, false).unwrap();
    let view_b = cache.open_view(&dir_b, true).unwrap();
    let view_c = cache.open_view(&dir_c, true).unwrap();

    let move_id = view_a
        .entries
        .iter()
        .find(|e| e.name == "move_me.txt")
        .unwrap()
        .id;
    let copy_id = view_a
        .entries
        .iter()
        .find(|e| e.name == "copy_me.txt")
        .unwrap()
        .id;
    let split_id = view_a
        .entries
        .iter()
        .find(|e| e.name == "split_me.txt")
        .unwrap()
        .id;
    let top_dir_id = view_b
        .entries
        .iter()
        .find(|e| e.name == "top_dir")
        .unwrap()
        .id;

    // Verify zero ID collisions between dir_a and dir_b
    assert_ne!(move_id, top_dir_id);
    assert_ne!(copy_id, top_dir_id);

    // Edit buffers:
    // - dir_a: keep `copy_me.txt`, remove `move_me.txt` and `split_me.txt`
    // - dir_b: keep `top_dir/`, paste `move_me.txt` (MOVE), `copy_me.txt` (COPY),
    //          `copy_me.txt` as `copy_me_2.txt` (multi-COPY), and `split_me.txt` (COPY)
    // - dir_c: paste `split_me.txt` (MOVE)
    let text_a = format!("../\n/{:03} copy_me.txt", copy_id);
    let text_b = format!(
        "../\n/{:03} top_dir/\n/{:03} move_me.txt\n/{:03} copy_me.txt\n/{:03} copy_me_2.txt\n/{:03} split_me.txt",
        top_dir_id, move_id, copy_id, copy_id, split_id
    );
    let text_c = format!("../\n/{:03} split_me.txt", split_id);

    let ops = cache
        .try_plan_multi_buffer_operations(&[
            (&view_a, &text_a),
            (&view_b, &text_b),
            (&view_c, &text_c),
        ])
        .unwrap();
    execute_operations(&ops).unwrap();

    // 1. `move_me.txt`: moved from a -> b (NOT a copy of `top_dir/`)
    assert!(!dir_a.join("move_me.txt").exists());
    assert!(dir_b.join("move_me.txt").is_file());
    assert_eq!(
        fs::read_to_string(dir_b.join("move_me.txt")).unwrap(),
        "move payload"
    );

    // 2. `copy_me.txt`: still in a, copied twice into b
    assert_eq!(
        fs::read_to_string(dir_a.join("copy_me.txt")).unwrap(),
        "copy payload"
    );
    assert_eq!(
        fs::read_to_string(dir_b.join("copy_me.txt")).unwrap(),
        "copy payload"
    );
    assert_eq!(
        fs::read_to_string(dir_b.join("copy_me_2.txt")).unwrap(),
        "copy payload"
    );

    // 3. `split_me.txt`: cut from a, pasted in both b and c -> removed from a, present in both b and c
    assert!(!dir_a.join("split_me.txt").exists());
    assert_eq!(
        fs::read_to_string(dir_b.join("split_me.txt")).unwrap(),
        "split payload"
    );
    assert_eq!(
        fs::read_to_string(dir_c.join("split_me.txt")).unwrap(),
        "split payload"
    );

    // 4. Hidden `.secret` in dir_a was NOT displayed and MUST remain untouched!
    assert_eq!(
        fs::read_to_string(dir_a.join(".secret")).unwrap(),
        "do not delete"
    );

    // 5. `top_dir/keep.txt` in dir_b untouched!
    assert_eq!(
        fs::read_to_string(dir_b.join("top_dir/keep.txt")).unwrap(),
        "keep"
    );
}

#[test]
fn files_rename_move_into_new_nested_dir_and_recursive_dir_copy_on_disk() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir_all(root.join("pkg/sub")).unwrap();
    fs::write(root.join("pkg/sub/lib.rs"), "pub fn hi() {}").unwrap();
    fs::write(root.join("note.md"), "hello").unwrap();

    let mut cache = OilCache::new();
    let view = cache.open_view(root, true).unwrap();
    let pkg_id = view.entries.iter().find(|e| e.name == "pkg").unwrap().id;
    let note_id = view
        .entries
        .iter()
        .find(|e| e.name == "note.md")
        .unwrap()
        .id;

    // Move `note.md` into `docs/archive/note.md` (creating `docs/archive/`) AND copy `pkg/` -> `pkg_backup/`
    let edited = format!(
        "../\n/{:03} pkg/\n/{:03} pkg_backup/\n/{:03} docs/archive/note.md",
        pkg_id, pkg_id, note_id
    );
    let ops = cache
        .try_plan_multi_buffer_operations(&[(&view, &edited)])
        .unwrap();
    execute_operations(&ops).unwrap();

    assert!(!root.join("note.md").exists());
    assert_eq!(
        fs::read_to_string(root.join("docs/archive/note.md")).unwrap(),
        "hello"
    );
    assert_eq!(
        fs::read_to_string(root.join("pkg/sub/lib.rs")).unwrap(),
        "pub fn hi() {}"
    );
    assert_eq!(
        fs::read_to_string(root.join("pkg_backup/sub/lib.rs")).unwrap(),
        "pub fn hi() {}"
    );
}
