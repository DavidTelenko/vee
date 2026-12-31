use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use anyhow::Result;

use crate::{EntryKind, FsOp, OilCache, OilView};

/// A single parsed diff item from an oil buffer (mirrors `oil.nvim/lua/oil/mutator/parser.lua`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OilDiff {
    New {
        name: String,
        kind: EntryKind,
        id: Option<u32>,
        link_target: Option<String>,
    },
    Delete {
        name: String,
        id: u32,
    },
}

/// Structured parse error with 0-based line/column (mirrors `oil.ParseError`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub lnum: usize,
    pub col: usize,
    pub message: String,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "line {}: {}", self.lnum + 1, self.message)
    }
}

/// Result of parsing a single oil line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedLine {
    pub id: Option<u32>,
    pub name: String,
    pub kind: EntryKind,
    pub link_target: Option<String>,
}

/// Parses a single buffer line in an oil buffer (mirrors `parser.parse_line`).
pub fn parse_line(cache: &OilCache, line: &str) -> std::result::Result<Option<ParsedLine>, String> {
    if let Some(rest) = line.strip_prefix('/') {
        let digit_len = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
        if digit_len > 0 {
            let after_digits = &rest[digit_len..];
            let Some(rem) = after_digits.strip_prefix(' ') else {
                return Err("Malformed ID at start of line".into());
            };
            let id: u32 = rest[..digit_len]
                .parse()
                .map_err(|_| "Malformed ID at start of line".to_string())?;
            if id == 0 {
                // Ignore entries with ID 0 (e.g. "../")
                return Ok(None);
            }
            let raw_body = rem.trim();
            if raw_body.is_empty() {
                return Err("No filename found".into());
            }

            let entry = cache.get_entry_by_id(id);
            let Some(entry) = entry else {
                return Err("Could not find existing entry (was the ID changed?)".into());
            };

            // Parse symlink syntax if original entry is a symlink (or line contains " -> ")
            if entry.kind == EntryKind::Symlink {
                if let Some((lhs, rhs)) = raw_body.split_once(" -> ") {
                    let (name, _is_dir) = parse_dir_suffix(lhs.trim());
                    let target = rhs.trim();
                    if name.is_empty() {
                        return Err("No filename found".into());
                    }
                    return Ok(Some(ParsedLine {
                        id: Some(id),
                        name: normalize_relative_path(name),
                        kind: EntryKind::Symlink,
                        link_target: if target.is_empty() {
                            None
                        } else {
                            Some(target.to_string())
                        },
                    }));
                }
                // User removed ` -> target` from a symlink line: treat as regular file/dir
                let (name, is_dir) = parse_dir_suffix(raw_body);
                let clean = normalize_relative_path(name);
                if clean.is_empty() {
                    return Err("No filename found".into());
                }
                return Ok(Some(ParsedLine {
                    id: Some(id),
                    name: clean,
                    kind: if is_dir {
                        EntryKind::Dir
                    } else {
                        EntryKind::File
                    },
                    link_target: None,
                }));
            }

            let (name, is_dir) = parse_dir_suffix(raw_body);
            let clean = normalize_relative_path(name);
            if clean.is_empty() {
                return Err("No filename found".into());
            }
            let kind = if is_dir {
                EntryKind::Dir
            } else {
                EntryKind::File
            };
            return Ok(Some(ParsedLine {
                id: Some(id),
                name: clean,
                kind,
                link_target: None,
            }));
        }
    }

    // New entry (no numeric ID prefix)
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let (name_raw, is_dir) = parse_dir_suffix(trimmed);
    if name_raw.starts_with('/') {
        return Err("Paths cannot start with '/'".into());
    }
    if name_raw.is_empty() || name_raw == ".." || name_raw == "." {
        return Ok(None);
    }

    if let Some((lhs, rhs)) = name_raw.split_once(" -> ") {
        let (lhs_name, _) = parse_dir_suffix(lhs.trim());
        let clean = normalize_relative_path(lhs_name);
        if clean.is_empty() || clean == ".." || clean == "." {
            return Ok(None);
        }
        let target = rhs.trim();
        return Ok(Some(ParsedLine {
            id: None,
            name: clean,
            kind: EntryKind::Symlink,
            link_target: if target.is_empty() {
                None
            } else {
                Some(target.to_string())
            },
        }));
    }

    let clean = normalize_relative_path(name_raw);
    if clean.is_empty() || clean == ".." || clean == "." {
        return Ok(None);
    }
    Ok(Some(ParsedLine {
        id: None,
        name: clean,
        kind: if is_dir {
            EntryKind::Dir
        } else {
            EntryKind::File
        },
        link_target: None,
    }))
}

fn parse_dir_suffix(s: &str) -> (&str, bool) {
    if let Some(stripped) = s.strip_suffix('/') {
        (stripped, true)
    } else {
        (s, false)
    }
}

pub(crate) fn normalize_relative_path(name: &str) -> String {
    let trimmed = name.trim().trim_end_matches('/');
    let mut parts = Vec::new();
    for part in trimmed.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        parts.push(part);
    }
    parts.join("/")
}

pub(crate) fn normalize_link_target(target: &str) -> &str {
    if target.len() > 1 {
        target.trim_end_matches('/')
    } else {
        target
    }
}

pub(crate) fn same_link_target(orig: Option<&str>, parsed: Option<&str>) -> bool {
    match (orig, parsed) {
        (Some(a), Some(b)) => normalize_link_target(a) == normalize_link_target(b),
        (None, None) => true,
        _ => false,
    }
}

/// Parses an oil buffer against the global `OilCache` and the buffer's `OilView` snapshot
/// (mirrors `oil.nvim/lua/oil/mutator/parser.lua:parse`).
pub fn parse_buffer(
    cache: &OilCache,
    view: &OilView,
    buffer_text: &str,
) -> (Vec<OilDiff>, Vec<ParseError>) {
    let mut diffs = Vec::new();
    let mut errors = Vec::new();

    // Map from name -> id for all entries that were originally displayed in this buffer.
    let mut original_entries: BTreeMap<String, u32> = BTreeMap::new();
    for entry in &view.entries {
        original_entries.insert(entry.name.clone(), entry.id);
    }

    let mut seen_names: HashSet<String> = HashSet::new();

    for (lnum, raw_line) in buffer_text.lines().enumerate() {
        let parsed = match parse_line(cache, raw_line) {
            Ok(Some(p)) => p,
            Ok(None) => continue,
            Err(message) => {
                errors.push(ParseError {
                    lnum,
                    col: 0,
                    message,
                });
                continue;
            }
        };

        let dupe_key = if cfg!(any(target_os = "macos", target_os = "windows")) {
            parsed.name.to_lowercase()
        } else {
            parsed.name.clone()
        };
        if !seen_names.insert(dupe_key) {
            errors.push(ParseError {
                lnum,
                col: 0,
                message: format!("duplicate filename '{}'", parsed.name),
            });
            continue;
        }

        if let Some(id) = parsed.id {
            let Some(entry) = cache.get_entry_by_id(id) else {
                errors.push(ParseError {
                    lnum,
                    col: 0,
                    message: "Could not find existing entry (was the ID changed?)".into(),
                });
                continue;
            };

            // Support moving/renaming into a new nested directory:
            // e.g. `/001 new/a.txt` or `/001 one/two/a.txt`
            if let Some((parent_dir, _)) = parsed.name.rsplit_once('/')
                && !parent_dir.is_empty()
            {
                let parent_path = vee_core::path::join_path(&view.dir, parent_dir);
                if !parent_path.is_dir() {
                    diffs.push(OilDiff::New {
                        name: parent_dir.to_string(),
                        kind: EntryKind::Dir,
                        id: None,
                        link_target: None,
                    });
                }
            }

            if original_entries.get(&parsed.name).copied() == Some(id) {
                if entry.kind == EntryKind::Symlink
                    && !same_link_target(
                        entry.link_target.as_deref(),
                        parsed.link_target.as_deref(),
                    )
                {
                    // Symlink target changed in-place: create new (delete emitted below).
                    diffs.push(OilDiff::New {
                        name: parsed.name,
                        kind: parsed.kind,
                        id: None,
                        link_target: parsed.link_target,
                    });
                } else if entry.kind != parsed.kind {
                    // Entry type changed (e.g. file -> dir): create new (delete emitted below).
                    diffs.push(OilDiff::New {
                        name: parsed.name,
                        kind: parsed.kind,
                        id: None,
                        link_target: parsed.link_target,
                    });
                } else {
                    // Unchanged!
                    original_entries.remove(&parsed.name);
                }
            } else if entry.kind == EntryKind::Symlink
                && !same_link_target(entry.link_target.as_deref(), parsed.link_target.as_deref())
            {
                // Renamed/moved symlink with a changed target: create new symlink without ID
                // (original ID will be deleted if absent from original buffer).
                diffs.push(OilDiff::New {
                    name: parsed.name,
                    kind: parsed.kind,
                    id: None,
                    link_target: parsed.link_target,
                });
            } else {
                diffs.push(OilDiff::New {
                    name: parsed.name,
                    kind: parsed.kind,
                    id: Some(id),
                    link_target: parsed.link_target,
                });
            }
        } else {
            diffs.push(OilDiff::New {
                name: parsed.name,
                kind: parsed.kind,
                id: None,
                link_target: parsed.link_target,
            });
        }
    }

    for (name, id) in original_entries {
        diffs.push(OilDiff::Delete { name, id });
    }

    (diffs, errors)
}

#[derive(Default)]
struct IdDiffBucket {
    has_delete: bool,
    creates: Vec<(PathBuf, EntryKind)>,
}

/// Plans ordered, validated `FsOp`s across one or more modified oil buffers
/// (mirrors `oil.nvim/lua/oil/mutator/init.lua:create_actions_from_diffs`).
pub fn try_plan_multi_buffer_operations(
    cache: &OilCache,
    buffers: &[(&OilView, &str)],
) -> Result<Vec<FsOp>> {
    let mut all_diffs: Vec<(&Path, Vec<OilDiff>)> = Vec::with_capacity(buffers.len());
    for (view, text) in buffers {
        let (diffs, errors) = parse_buffer(cache, view, text);
        if let Some(first_err) = errors.first() {
            anyhow::bail!("oil: {}", first_err.message);
        }
        all_diffs.push((&view.dir, diffs));
    }

    create_actions_from_diffs(cache, &all_diffs)
}

/// Converts per-directory diffs into validated, dependency-ordered `FsOp`s.
pub fn create_actions_from_diffs(
    cache: &OilCache,
    all_diffs: &[(&Path, Vec<OilDiff>)],
) -> Result<Vec<FsOp>> {
    let mut raw_ops: Vec<FsOp> = Vec::new();
    let mut diff_by_id: BTreeMap<u32, IdDiffBucket> = BTreeMap::new();
    let mut seen_creates: HashSet<PathBuf> = HashSet::new();
    let mut implicit_parent_dirs: HashSet<PathBuf> = HashSet::new();

    for (dir, diffs) in all_diffs {
        for diff in diffs {
            match diff {
                OilDiff::New {
                    name,
                    kind,
                    id: Some(id),
                    ..
                } => {
                    let dest = vee_core::path::join_path(dir, name);
                    diff_by_id
                        .entry(*id)
                        .or_default()
                        .creates
                        .push((dest, *kind));
                }
                OilDiff::New {
                    name,
                    kind,
                    id: None,
                    link_target,
                } => {
                    // Expand nested paths (`foo/bar/baz.txt`) and brace alternations (`foo.{js,test.js}`)
                    let pieces: Vec<&str> = name.split('/').filter(|p| !p.is_empty()).collect();
                    let mut cur_dir = dir.to_path_buf();
                    for (i, piece) in pieces.iter().enumerate() {
                        let is_last = i + 1 == pieces.len();
                        if !is_last {
                            cur_dir = vee_core::path::join_path(&cur_dir, piece);
                            if !cur_dir.is_dir() && seen_creates.insert(cur_dir.clone()) {
                                implicit_parent_dirs.insert(cur_dir.clone());
                                raw_ops.push(FsOp::CreateDir(cur_dir.clone()));
                            }
                        } else if let Some(expanded) = expand_brace_alternation(piece) {
                            for alt in expanded {
                                let dest = vee_core::path::join_path(&cur_dir, alt);
                                if seen_creates.insert(dest.clone()) {
                                    raw_ops.push(make_create_op(
                                        dest,
                                        *kind,
                                        link_target.as_deref(),
                                    ));
                                }
                            }
                        } else {
                            let dest = vee_core::path::join_path(&cur_dir, piece);
                            if seen_creates.insert(dest.clone()) {
                                raw_ops.push(make_create_op(dest, *kind, link_target.as_deref()));
                            }
                        }
                    }
                }
                OilDiff::Delete { id, .. } => {
                    diff_by_id.entry(*id).or_default().has_delete = true;
                }
            }
        }
    }

    for (id, bucket) in diff_by_id {
        let Some(entry) = cache.get_entry_by_id(id) else {
            anyhow::bail!("oil: could not find entry {id}");
        };
        let Some(parent_dir) = cache.get_parent_dir(id) else {
            anyhow::bail!("oil: entry {id} missing parent directory");
        };
        let src = vee_core::path::join_path(parent_dir, &entry.name);

        if bucket.has_delete {
            if bucket.creates.is_empty() {
                raw_ops.push(FsOp::Delete {
                    path: src,
                    is_dir: entry.kind == EntryKind::Dir,
                });
            } else {
                // MOVE (+ optional copies if pasted multiple times)
                let last_idx = bucket.creates.len() - 1;
                for (i, (dest, _)) in bucket.creates.into_iter().enumerate() {
                    if i == last_idx {
                        raw_ops.push(FsOp::Rename {
                            from: src.clone(),
                            to: dest,
                        });
                    } else {
                        raw_ops.push(FsOp::Copy {
                            from: src.clone(),
                            to: dest,
                        });
                    }
                }
            }
        } else {
            // COPY (source entry kept in its original buffer)
            for (dest, _) in bucket.creates {
                raw_ops.push(FsOp::Copy {
                    from: src.clone(),
                    to: dest,
                });
            }
        }
    }

    // Validate destination collisions: reject creating/moving/copying onto an existing path on disk
    // unless that path is vacated by a Delete or Rename in this same batch.
    let mut vacated_paths: HashSet<PathBuf> = HashSet::new();
    for op in &raw_ops {
        match op {
            FsOp::Delete { path, .. } => {
                vacated_paths.insert(path.clone());
            }
            FsOp::Rename { from, .. } => {
                vacated_paths.insert(from.clone());
            }
            _ => {}
        }
    }

    let mut dest_seen: HashSet<PathBuf> = HashSet::new();
    for op in &raw_ops {
        let dst = match op {
            FsOp::CreateFile(p) | FsOp::CreateDir(p) | FsOp::CreateSymlink { path: p, .. } => {
                if implicit_parent_dirs.contains(p) {
                    continue;
                }
                Some(p)
            }
            FsOp::Rename { to, .. } | FsOp::Copy { to, .. } => Some(to),
            FsOp::Delete { .. } => None,
        };
        if let Some(dst) = dst {
            if !dest_seen.insert(dst.clone()) {
                anyhow::bail!("oil: duplicate destination '{}'", dst.display());
            }
            if !vacated_paths.contains(dst) && dst.symlink_metadata().is_ok() {
                anyhow::bail!("oil: '{}' already exists", dst.display());
            }
        }
    }

    enforce_action_order(raw_ops)
}

fn make_create_op(path: PathBuf, kind: EntryKind, link_target: Option<&str>) -> FsOp {
    match (kind, link_target) {
        (EntryKind::Symlink, Some(target)) => FsOp::CreateSymlink {
            path,
            target: PathBuf::from(normalize_link_target(target)),
        },
        (EntryKind::Dir, _) => FsOp::CreateDir(path),
        _ => FsOp::CreateFile(path),
    }
}

fn expand_brace_alternation(piece: &str) -> Option<Vec<String>> {
    let open = piece.find('{')?;
    let close = piece[open + 1..].find('}')? + open + 1;
    let inner = &piece[open + 1..close];
    if !inner.contains(',') {
        return None;
    }
    let prefix = &piece[..open];
    let suffix = &piece[close + 1..];
    Some(
        inner
            .split(',')
            .map(|alt| format!("{prefix}{alt}{suffix}"))
            .collect(),
    )
}

// ============================================================================
// Path-component Trie & Dependency-Ordered Topological Sort
// (mirrors `oil.nvim/lua/oil/mutator/trie.lua` & `enforce_action_order`)
// ============================================================================

#[derive(Default)]
struct TrieNode {
    values: Vec<usize>,
    children: HashMap<String, TrieNode>,
}

#[derive(Default)]
struct PathTrie {
    root: TrieNode,
}

impl PathTrie {
    fn path_pieces(path: &Path) -> Vec<String> {
        path.components()
            .filter_map(|c| match c {
                Component::Prefix(p) => Some(p.as_os_str().to_string_lossy().into_owned()),
                Component::RootDir => Some("/".to_string()),
                Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
                Component::CurDir => None,
                Component::ParentDir => Some("..".to_string()),
            })
            .collect()
    }

    fn insert(&mut self, path: &Path, action_idx: usize) {
        let mut cur = &mut self.root;
        for piece in Self::path_pieces(path) {
            cur = cur.children.entry(piece).or_default();
        }
        cur.values.push(action_idx);
    }

    fn remove(&mut self, path: &Path, action_idx: usize) {
        let mut cur = &mut self.root;
        for piece in Self::path_pieces(path) {
            let Some(next) = cur.children.get_mut(&piece) else {
                return;
            };
            cur = next;
        }
        if let Some(pos) = cur.values.iter().position(|&v| v == action_idx) {
            cur.values.remove(pos);
        }
    }

    /// Accumulates actions at the nearest ancestor of `path` that has actions.
    fn accum_first_parents_of(&self, path: &Path, out: &mut Vec<usize>) {
        let pieces = Self::path_pieces(path);
        let mut nodes: Vec<&TrieNode> = Vec::with_capacity(pieces.len() + 1);
        nodes.push(&self.root);
        for piece in &pieces {
            if let Some(next) = nodes.last().unwrap().children.get(piece) {
                nodes.push(next);
            } else {
                break;
            }
        }
        // Exclude exact path node itself if we matched all pieces
        if nodes.len() == pieces.len() + 1 {
            nodes.pop();
        }
        while let Some(node) = nodes.pop() {
            if !node.values.is_empty() {
                out.extend_from_slice(&node.values);
                break;
            }
        }
    }

    fn dfs(node: &TrieNode, out: &mut Vec<usize>) {
        out.extend_from_slice(&node.values);
        for child in node.children.values() {
            Self::dfs(child, out);
        }
    }

    /// Accumulates all actions strictly under `path`.
    fn accum_children_of(&self, path: &Path, out: &mut Vec<usize>) {
        let mut cur = &self.root;
        for piece in Self::path_pieces(path) {
            let Some(next) = cur.children.get(&piece) else {
                return;
            };
            cur = next;
        }
        for child in cur.children.values() {
            Self::dfs(child, out);
        }
    }

    /// Accumulates actions at exact `path` matching `pred`.
    fn accum_actions_at<F>(&self, path: &Path, out: &mut Vec<usize>, pred: F)
    where
        F: Fn(usize) -> bool,
    {
        let mut cur = &self.root;
        for piece in Self::path_pieces(path) {
            let Some(next) = cur.children.get(&piece) else {
                return;
            };
            cur = next;
        }
        for &idx in &cur.values {
            if pred(idx) {
                out.push(idx);
            }
        }
    }
}

fn is_strict_subpath(child: &Path, parent: &Path) -> bool {
    child != parent && child.starts_with(parent)
}

/// Orders `FsOp`s respecting all parent/child/vacate/copy-before-move dependencies,
/// breaking move cycles via temporary paths and rejecting parent-into-self loops
/// (mirrors `oil.nvim/lua/oil/mutator/init.lua:enforce_action_order`).
pub fn enforce_action_order(mut ops: Vec<FsOp>) -> Result<Vec<FsOp>> {
    // Reject moving or copying a parent directory into itself up front.
    for op in &ops {
        if let FsOp::Rename { from, to } | FsOp::Copy { from, to } = op
            && is_strict_subpath(to, from)
        {
            anyhow::bail!(
                "oil: cannot move or copy parent into itself: {} -> {}",
                from.display(),
                to.display()
            );
        }
    }

    let mut src_trie = PathTrie::default();
    let mut dest_trie = PathTrie::default();
    let mut active: Vec<usize> = Vec::with_capacity(ops.len());

    let insert_op = |idx: usize, op: &FsOp, src: &mut PathTrie, dst: &mut PathTrie| match op {
        FsOp::Delete { path, .. } => src.insert(path, idx),
        FsOp::CreateFile(p) | FsOp::CreateDir(p) | FsOp::CreateSymlink { path: p, .. } => {
            dst.insert(p, idx)
        }
        FsOp::Rename { from, to } | FsOp::Copy { from, to } => {
            src.insert(from, idx);
            dst.insert(to, idx);
        }
    };

    let remove_op = |idx: usize, op: &FsOp, src: &mut PathTrie, dst: &mut PathTrie| match op {
        FsOp::Delete { path, .. } => src.remove(path, idx),
        FsOp::CreateFile(p) | FsOp::CreateDir(p) | FsOp::CreateSymlink { path: p, .. } => {
            dst.remove(p, idx)
        }
        FsOp::Rename { from, to } | FsOp::Copy { from, to } => {
            src.remove(from, idx);
            dst.remove(to, idx);
        }
    };

    for (idx, op) in ops.iter().enumerate() {
        insert_op(idx, op, &mut src_trie, &mut dest_trie);
        active.push(idx);
    }

    let get_deps = |idx: usize, ops: &[FsOp], src_trie: &PathTrie, dest_trie: &PathTrie| {
        let mut deps = Vec::new();
        match &ops[idx] {
            FsOp::Delete { path, .. } => {
                // Children must be moved/deleted/copied out before deleting parent dir.
                src_trie.accum_children_of(path, &mut deps);
            }
            FsOp::CreateFile(p) | FsOp::CreateDir(p) | FsOp::CreateSymlink { path: p, .. } => {
                // Parent dirs must be created first.
                dest_trie.accum_first_parents_of(p, &mut deps);
                // Any delete or move vacating `p` must run before creating `p`.
                src_trie.accum_actions_at(p, &mut deps, |a| {
                    a != idx && matches!(ops[a], FsOp::Rename { .. } | FsOp::Delete { .. })
                });
            }
            FsOp::Rename { from, to } => {
                // Parent dirs of `to` must be created first.
                dest_trie.accum_first_parents_of(to, &mut deps);
                // Any creates/moves/copies/deletes inside `from` must happen before moving `from`.
                dest_trie.accum_children_of(from, &mut deps);
                src_trie.accum_children_of(from, &mut deps);
                // Any Copy reading from `from` must run before `from` is moved away.
                src_trie.accum_actions_at(from, &mut deps, |a| {
                    a != idx && matches!(ops[a], FsOp::Copy { .. })
                });
                // Any delete or move vacating `to` must run before moving into `to`.
                src_trie.accum_actions_at(to, &mut deps, |a| {
                    a != idx && matches!(ops[a], FsOp::Rename { .. } | FsOp::Delete { .. })
                });
            }
            FsOp::Copy { from, to } => {
                // Parent dirs of `to` must be created first.
                dest_trie.accum_first_parents_of(to, &mut deps);
                // Any action populating `from` (e.g. a temp rename) must run before copying `from`.
                dest_trie.accum_actions_at(from, &mut deps, |a| a != idx);
                // Child creates inside `from` must happen before copying `from`.
                dest_trie.accum_children_of(from, &mut deps);
                // Any delete or move vacating `to` must run before copying into `to`.
                src_trie.accum_actions_at(to, &mut deps, |a| {
                    a != idx && matches!(ops[a], FsOp::Rename { .. } | FsOp::Delete { .. })
                });
            }
        }
        deps.retain(|&d| d != idx);
        deps
    };

    fn find_leaf(
        idx: usize,
        ops: &[FsOp],
        src_trie: &PathTrie,
        dest_trie: &PathTrie,
        get_deps: &impl Fn(usize, &[FsOp], &PathTrie, &PathTrie) -> Vec<usize>,
        seen: &mut HashSet<usize>,
    ) -> (Option<usize>, Option<usize>) {
        if !seen.insert(idx) {
            return (None, Some(idx));
        }
        let deps = get_deps(idx, ops, src_trie, dest_trie);
        if deps.is_empty() {
            return (Some(idx), None);
        }
        let mut loop_action: Option<usize> = None;
        for dep in deps {
            let (leaf, cycle) = find_leaf(dep, ops, src_trie, dest_trie, get_deps, seen);
            if leaf.is_some() {
                return (leaf, None);
            }
            if let Some(c) = cycle {
                let prefer_new = match loop_action {
                    None => true,
                    Some(prev) => {
                        !matches!(ops[prev], FsOp::Rename { .. })
                            && matches!(ops[c], FsOp::Rename { .. })
                    }
                };
                if prefer_new {
                    loop_action = Some(c);
                }
            }
        }
        if let Some(prev) = loop_action
            && !matches!(ops[prev], FsOp::Rename { .. })
            && matches!(ops[idx], FsOp::Rename { .. })
        {
            return (None, Some(idx));
        }
        (None, loop_action)
    }

    let mut ordered: Vec<FsOp> = Vec::with_capacity(ops.len());
    let mut after: Vec<FsOp> = Vec::new();
    let mut tmp_counter = 0usize;

    while !active.is_empty() {
        let start = active[0];
        let mut seen = HashSet::new();
        let (selected, loop_action) =
            find_leaf(start, &ops, &src_trie, &dest_trie, &get_deps, &mut seen);

        if let Some(sel) = selected {
            ordered.push(ops[sel].clone());
            remove_op(sel, &ops[sel], &mut src_trie, &mut dest_trie);
            if let Some(pos) = active.iter().position(|&x| x == sel) {
                active.remove(pos);
            }
        } else if let Some(loop_idx) = loop_action {
            match &ops[loop_idx] {
                FsOp::Rename { from, to } => {
                    if is_strict_subpath(to, from) {
                        anyhow::bail!("oil: detected cycle in desired paths");
                    }
                    let from = from.clone();
                    let to = to.clone();
                    let tmp_name = format!(
                        "{}__oil_tmp_{}",
                        from.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "entry".into()),
                        tmp_counter
                    );
                    tmp_counter += 1;
                    let intermediate = from.with_file_name(tmp_name);
                    let move_1 = FsOp::Rename {
                        from,
                        to: intermediate.clone(),
                    };
                    let move_2 = FsOp::Rename {
                        from: intermediate,
                        to,
                    };

                    remove_op(loop_idx, &ops[loop_idx], &mut src_trie, &mut dest_trie);
                    if let Some(pos) = active.iter().position(|&x| x == loop_idx) {
                        active.remove(pos);
                    }

                    let new_idx = ops.len();
                    ops.push(move_1);
                    insert_op(new_idx, &ops[new_idx], &mut src_trie, &mut dest_trie);
                    active.push(new_idx);
                    after.push(move_2);

                    // If any active Copy was reading from `old_from`, redirect it to read from
                    // `intermediate` (which now holds the original file until `move_2` runs in `after`).
                    let old_from = match &ops[new_idx] {
                        FsOp::Rename { from, .. } => from.clone(),
                        _ => unreachable!(),
                    };
                    let new_src = match &ops[new_idx] {
                        FsOp::Rename { to, .. } => to.clone(),
                        _ => unreachable!(),
                    };
                    for &act_idx in &active {
                        if let FsOp::Copy { from: cf, .. } = &ops[act_idx]
                            && *cf == old_from
                        {
                            remove_op(act_idx, &ops[act_idx], &mut src_trie, &mut dest_trie);
                            if let FsOp::Copy { from: cf_mut, .. } = &mut ops[act_idx] {
                                *cf_mut = new_src.clone();
                            }
                            insert_op(act_idx, &ops[act_idx], &mut src_trie, &mut dest_trie);
                        }
                    }
                }
                _ => {
                    anyhow::bail!("oil: detected cycle in desired paths");
                }
            }
        } else {
            anyhow::bail!("oil: detected cycle in desired paths");
        }
    }

    ordered.extend(after);
    Ok(ordered)
}
