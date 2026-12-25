use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use ropey::Rope;
use serde::{Deserialize, Serialize};

use crate::selection::CursorSet;
use crate::transaction::Transaction;

const UNDO_MAGIC: &[u8; 5] = b"VEEU\x01";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UndoNodeId(pub usize);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UndoNode {
    pub id: UndoNodeId,
    pub parent: Option<UndoNodeId>,
    pub children: Vec<UndoNodeId>,
    pub active_child: Option<UndoNodeId>,
    pub timestamp_secs: u64,
    pub forward: Transaction,
    pub inverse: Transaction,
    #[serde(default)]
    pub extra_steps: Vec<(Transaction, Transaction)>,
    pub cursors_before: CursorSet,
    pub cursors_after: CursorSet,
    pub label: String,
}

impl UndoNode {
    fn apply_forward(&self, rope: &mut Rope) {
        self.forward.apply(rope);
        for (fwd, _) in &self.extra_steps {
            fwd.apply(rope);
        }
    }

    fn apply_inverse(&self, rope: &mut Rope) {
        for (_, inv) in self.extra_steps.iter().rev() {
            inv.apply(rope);
        }
        self.inverse.apply(rope);
    }
}

/// Non-linear branching buffer history (undotree).
/// Preserves every historical branch so edits after `undo` never destroy old timelines.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UndoTree {
    nodes: Vec<UndoNode>,
    current: UndoNodeId,
    saved_node: UndoNodeId,
    #[serde(skip)]
    in_group: bool,
    #[serde(skip)]
    active_group: Option<UndoNodeId>,
}

#[derive(Debug, Serialize, Deserialize)]
struct PersistedUndo {
    content_len: usize,
    content_hash: u128,
    tree: UndoTree,
}

impl Default for UndoTree {
    fn default() -> Self {
        Self::new()
    }
}

impl UndoTree {
    pub fn new() -> Self {
        let root = UndoNode {
            id: UndoNodeId(0),
            parent: None,
            children: Vec::new(),
            active_child: None,
            timestamp_secs: now_secs(),
            forward: Transaction::empty(),
            inverse: Transaction::empty(),
            extra_steps: Vec::new(),
            cursors_before: CursorSet::default(),
            cursors_after: CursorSet::default(),
            label: "initial".to_string(),
        };
        Self {
            nodes: vec![root],
            current: UndoNodeId(0),
            saved_node: UndoNodeId(0),
            in_group: false,
            active_group: None,
        }
    }

    /// Starts an undo block (e.g. entering Insert mode). All subsequent edits
    /// until `end_group()` or `break_group()` coalesce into a single `UndoNode`.
    pub fn begin_group(&mut self) {
        self.in_group = true;
        self.active_group = None;
    }

    /// Breaks the current undo block (e.g. `<C-g>u` or insert-mode cursor move)
    /// while remaining in group mode so the next edit starts a fresh `UndoNode`.
    pub fn break_group(&mut self) {
        self.active_group = None;
    }

    /// Ends the current undo block (e.g. leaving Insert mode).
    pub fn end_group(&mut self) {
        self.in_group = false;
        self.active_group = None;
    }

    /// Overrides `cursors_before` on the current node (e.g. for `o` which temporarily
    /// repositions the cursor to EOL before inserting the newline).
    pub fn set_current_cursors_before(&mut self, cursors: CursorSet) {
        if let Some(node) = self.nodes.get_mut(self.current.0) {
            node.cursors_before = cursors;
        }
    }

    pub fn current_id(&self) -> UndoNodeId {
        self.current
    }

    pub fn saved_id(&self) -> UndoNodeId {
        self.saved_node
    }

    pub fn mark_saved(&mut self) {
        self.saved_node = self.current;
    }

    pub fn is_at_saved(&self) -> bool {
        self.current == self.saved_node
    }

    pub fn nodes(&self) -> &[UndoNode] {
        &self.nodes
    }

    pub fn node(&self, id: UndoNodeId) -> Option<&UndoNode> {
        self.nodes.get(id.0)
    }

    /// Records a new edit as a child of `self.current`, preserving any existing sibling branches.
    /// When an undo group is active (`begin_group()`), edits after the first coalesce into the
    /// active group node until `break_group()` or `end_group()` is called.
    pub fn record(
        &mut self,
        forward: Transaction,
        inverse: Transaction,
        cursors_before: CursorSet,
        cursors_after: CursorSet,
        label: impl Into<String>,
    ) -> UndoNodeId {
        if self.in_group
            && let Some(group_id) = self.active_group
            && group_id == self.current
        {
            let node = &mut self.nodes[group_id.0];
            node.extra_steps.push((forward, inverse));
            node.cursors_after = cursors_after;
            node.timestamp_secs = now_secs();
            return group_id;
        }

        let new_id = UndoNodeId(self.nodes.len());
        let parent_id = self.current;

        let node = UndoNode {
            id: new_id,
            parent: Some(parent_id),
            children: Vec::new(),
            active_child: None,
            timestamp_secs: now_secs(),
            forward,
            inverse,
            extra_steps: Vec::new(),
            cursors_before,
            cursors_after,
            label: label.into(),
        };

        self.nodes.push(node);
        let parent = &mut self.nodes[parent_id.0];
        parent.children.push(new_id);
        parent.active_child = Some(new_id);
        self.current = new_id;
        if self.in_group {
            self.active_group = Some(new_id);
        }
        new_id
    }

    /// Standard Neovim `u`: steps up to parent node.
    pub fn undo(&mut self, rope: &mut Rope) -> Option<CursorSet> {
        self.active_group = None;
        let cur = &self.nodes[self.current.0];
        let parent = cur.parent?;
        let cursors = cur.cursors_before.clone();
        cur.apply_inverse(rope);
        self.current = parent;
        Some(cursors)
    }

    /// Standard Neovim `<C-r>`: steps down to active child node.
    pub fn redo(&mut self, rope: &mut Rope) -> Option<CursorSet> {
        self.active_group = None;
        let child_id = self.nodes[self.current.0].active_child?;
        let child = &self.nodes[child_id.0];
        let cursors = child.cursors_after.clone();
        child.apply_forward(rope);
        self.current = child_id;
        Some(cursors)
    }

    /// Neovim `g-`: jump chronologically backward across branches by `count` sequence numbers.
    pub fn earlier(&mut self, rope: &mut Rope, count: usize) -> Option<CursorSet> {
        if self.current.0 == 0 {
            return None;
        }
        let target = UndoNodeId(self.current.0.saturating_sub(count.max(1)));
        self.jump_to(rope, target)
    }

    /// Neovim `g+`: jump chronologically forward across branches by `count` sequence numbers.
    pub fn later(&mut self, rope: &mut Rope, count: usize) -> Option<CursorSet> {
        let max_id = self.nodes.len().saturating_sub(1);
        if self.current.0 >= max_id {
            return None;
        }
        let target = UndoNodeId((self.current.0 + count.max(1)).min(max_id));
        self.jump_to(rope, target)
    }

    /// Jumps from `self.current` to any `target` node in the tree via Lowest Common Ancestor.
    pub fn jump_to(&mut self, rope: &mut Rope, target: UndoNodeId) -> Option<CursorSet> {
        self.active_group = None;
        if target.0 >= self.nodes.len() || target == self.current {
            return None;
        }

        let path_cur = self.path_from_root(self.current);
        let path_tgt = self.path_from_root(target);

        let mut lca_idx = 0;
        while lca_idx < path_cur.len()
            && lca_idx < path_tgt.len()
            && path_cur[lca_idx] == path_tgt[lca_idx]
        {
            lca_idx += 1;
        }
        let lca_pos = lca_idx - 1;

        let mut final_cursors = None;

        // Undo from current up to LCA
        for &node_id in path_cur[lca_pos + 1..].iter().rev() {
            let node = &self.nodes[node_id.0];
            node.apply_inverse(rope);
            final_cursors = Some(node.cursors_before.clone());
        }

        // Redo from LCA down to target, updating active_child along the way
        for window in path_tgt[lca_pos..].windows(2) {
            let parent_id = window[0];
            let child_id = window[1];
            self.nodes[parent_id.0].active_child = Some(child_id);
            let child = &self.nodes[child_id.0];
            child.apply_forward(rope);
            final_cursors = Some(child.cursors_after.clone());
        }

        self.current = target;
        final_cursors
    }

    /// Serializes and zlib-compresses this undo tree along with a content hash of `file_text`.
    pub fn to_compressed_bytes(&self, file_text: &str) -> std::io::Result<Vec<u8>> {
        let payload = PersistedUndo {
            content_len: file_text.len(),
            content_hash: fnv1a_128(file_text.as_bytes()),
            tree: self.clone(),
        };
        let json_bytes = serde_json::to_vec(&payload)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let mut out = Vec::with_capacity(UNDO_MAGIC.len() + json_bytes.len() / 3);
        out.extend_from_slice(UNDO_MAGIC);
        let mut encoder = ZlibEncoder::new(out, Compression::default());
        encoder.write_all(&json_bytes)?;
        encoder.finish()
    }

    /// Deserializes a compressed undo tree and validates it against `file_text`.
    /// Returns `None` if the header is invalid, data is corrupt, or the file was modified externally.
    pub fn from_compressed_bytes(bytes: &[u8], file_text: &str) -> Option<Self> {
        if bytes.len() <= UNDO_MAGIC.len() || &bytes[..UNDO_MAGIC.len()] != UNDO_MAGIC {
            return None;
        }
        let mut decoder = ZlibDecoder::new(&bytes[UNDO_MAGIC.len()..]);
        let mut json_bytes = Vec::new();
        decoder.read_to_end(&mut json_bytes).ok()?;
        let persisted: PersistedUndo = serde_json::from_slice(&json_bytes).ok()?;
        if persisted.content_len != file_text.len()
            || persisted.content_hash != fnv1a_128(file_text.as_bytes())
        {
            return None;
        }
        let tree = persisted.tree;
        if tree.nodes.is_empty()
            || tree.current.0 >= tree.nodes.len()
            || tree.saved_node.0 >= tree.nodes.len()
        {
            return None;
        }
        Some(tree)
    }

    /// Persists the compressed undo tree atomically to `undo_path`.
    pub fn save_compressed(&self, undo_path: &Path, file_text: &str) -> std::io::Result<()> {
        if let Some(parent) = undo_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let bytes = self.to_compressed_bytes(file_text)?;
        let tmp_name = format!(
            ".{}.tmp.{}",
            undo_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("undo"),
            std::process::id()
        );
        let tmp_path = undo_path.with_file_name(tmp_name);
        std::fs::write(&tmp_path, &bytes)?;
        std::fs::rename(&tmp_path, undo_path)?;
        Ok(())
    }

    /// Loads a persisted compressed undo tree if present and matching `file_text`.
    pub fn load_compressed(undo_path: &Path, file_text: &str) -> std::io::Result<Option<Self>> {
        let bytes = match std::fs::read(undo_path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => {
                tracing::warn!(
                    target: "vee_core::undotree",
                    path = %undo_path.display(),
                    error = %e,
                    "failed to read undo file"
                );
                return Err(e);
            }
        };
        let tree = Self::from_compressed_bytes(&bytes, file_text);
        if tree.is_none() {
            tracing::warn!(
                target: "vee_core::undotree",
                path = %undo_path.display(),
                "discarded invalid or stale persisted undo tree"
            );
        }
        Ok(tree)
    }

    fn path_from_root(&self, mut id: UndoNodeId) -> Vec<UndoNodeId> {
        let mut path = Vec::new();
        loop {
            path.push(id);
            match self.nodes[id.0].parent {
                Some(p) => id = p,
                None => break,
            }
        }
        path.reverse();
        path
    }

    /// Renders an ASCII history tree for the `:Undotree` buffer and returns
    /// `(rendered_text, line_to_node_id)`.
    ///
    /// Linear chains (nodes with a single child) stay at the same column; branch
    /// connectors (`├─` / `└─`) and indentation are only introduced when a node
    /// actually forks into multiple children.
    pub fn render_tree(&self) -> (String, Vec<Option<UndoNodeId>>) {
        let mut lines = Vec::new();
        let mut mapping = Vec::new();

        lines.push("Undotree (j/k: navigate, <CR>: jump, q: close)".to_string());
        mapping.push(None);
        lines.push("──────────────────────────────────────────────".to_string());
        mapping.push(None);

        self.render_subtree(UndoNodeId(0), "", None, &mut lines, &mut mapping);

        (lines.join("\n"), mapping)
    }

    fn render_subtree(
        &self,
        id: UndoNodeId,
        prefix: &str,
        branch_is_last: Option<bool>,
        lines: &mut Vec<String>,
        mapping: &mut Vec<Option<UndoNodeId>>,
    ) {
        let node = &self.nodes[id.0];
        let connector = match branch_is_last {
            None => "● ",
            Some(true) => "└─● ",
            Some(false) => "├─● ",
        };
        let current_mark = if id == self.current { "▶ " } else { "  " };
        let saved_mark = if id == self.saved_node {
            " [saved]"
        } else {
            ""
        };
        let summary = self.short_summary(id);

        lines.push(format!(
            "{current_mark}{prefix}{connector}#{} {}{}{}",
            id.0, node.label, saved_mark, summary
        ));
        mapping.push(Some(id));

        let next_prefix = match branch_is_last {
            None => prefix.to_string(),
            Some(true) => format!("{prefix}  "),
            Some(false) => format!("{prefix}│ "),
        };

        if node.children.len() == 1 {
            self.render_subtree(node.children[0], &next_prefix, None, lines, mapping);
        } else {
            for (i, &child) in node.children.iter().enumerate() {
                let last_child = i + 1 == node.children.len();
                self.render_subtree(child, &next_prefix, Some(last_child), lines, mapping);
            }
        }
    }

    fn short_summary(&self, id: UndoNodeId) -> String {
        let node = &self.nodes[id.0];
        if id.0 == 0 || (node.forward.is_empty() && node.extra_steps.is_empty()) {
            return String::new();
        }
        let mut ins: usize = node
            .forward
            .changes()
            .iter()
            .map(|c| c.insert_char_len())
            .sum();
        let mut del: usize = node.forward.changes().iter().map(|c| c.to - c.from).sum();
        for (fwd, _) in &node.extra_steps {
            ins += fwd
                .changes()
                .iter()
                .map(|c| c.insert_char_len())
                .sum::<usize>();
            del += fwd.changes().iter().map(|c| c.to - c.from).sum::<usize>();
        }
        format!(" (+{ins}/-{del})")
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::selection::Cursor;
    use crate::transaction::Change;

    #[test]
    fn nonlinear_branching_and_time_travel() {
        let mut rope = Rope::from_str("hello");
        let mut tree = UndoTree::new();

        // Branch 1: "hello" -> "hello world"
        let tx1 = Transaction::from_changes(vec![Change::insert(5, " world")]);
        let (inv1, _) = tx1.apply(&mut rope);
        let n1 = tree.record(
            tx1,
            inv1,
            CursorSet::single(Cursor::point(5)),
            CursorSet::single(Cursor::point(11)),
            "insert world",
        );
        assert_eq!(rope.to_string(), "hello world");

        // Undo back to "hello"
        tree.undo(&mut rope).unwrap();
        assert_eq!(rope.to_string(), "hello");

        // Branch 2: "hello" -> "hello rust"
        let tx2 = Transaction::from_changes(vec![Change::insert(5, " rust")]);
        let (inv2, _) = tx2.apply(&mut rope);
        let n2 = tree.record(
            tx2,
            inv2,
            CursorSet::single(Cursor::point(5)),
            CursorSet::single(Cursor::point(10)),
            "insert rust",
        );
        assert_eq!(rope.to_string(), "hello rust");

        // g- (earlier) jumps chronologically from n2 -> n1 across branches!
        tree.earlier(&mut rope, 1).unwrap();
        assert_eq!(tree.current_id(), n1);
        assert_eq!(rope.to_string(), "hello world");

        // g+ (later) jumps back to n2!
        tree.later(&mut rope, 1).unwrap();
        assert_eq!(tree.current_id(), n2);
        assert_eq!(rope.to_string(), "hello rust");

        // Direct jump to root
        tree.jump_to(&mut rope, UndoNodeId(0)).unwrap();
        assert_eq!(rope.to_string(), "hello");

        // Render tree includes both branches with branch connectors
        let (rendered, mapping) = tree.render_tree();
        assert!(rendered.contains("insert world"));
        assert!(rendered.contains("insert rust"));
        assert!(rendered.contains("├─● #1"));
        assert!(rendered.contains("└─● #2"));
        assert!(mapping.contains(&Some(n1)));
        assert!(mapping.contains(&Some(n2)));
    }

    #[test]
    fn render_tree_is_linear_without_branches_and_only_indents_on_forks() {
        let mut rope = Rope::from_str("a");
        let mut tree = UndoTree::new();

        // 3 linear edits: #0 -> #1 -> #2 -> #3
        for (i, ch) in ["b", "c", "d"].iter().enumerate() {
            let pos = rope.len_chars();
            let tx = Transaction::from_changes(vec![Change::insert(pos, *ch)]);
            let (inv, _) = tx.apply(&mut rope);
            tree.record(
                tx,
                inv,
                CursorSet::single(Cursor::point(pos)),
                CursorSet::single(Cursor::point(pos + 1)),
                format!("edit {}", i + 1),
            );
        }

        let (linear, _) = tree.render_tree();
        assert!(
            !linear.contains("├─"),
            "linear history should not branch:\n{linear}"
        );
        assert!(
            !linear.contains("└─"),
            "linear history should not branch:\n{linear}"
        );
        let node_lines: Vec<&str> = linear.lines().skip(2).collect();
        assert_eq!(node_lines.len(), 4);
        assert!(node_lines[0].starts_with("  ● #0 "));
        assert!(node_lines[1].starts_with("  ● #1 "));
        assert!(node_lines[2].starts_with("  ● #2 "));
        assert!(node_lines[3].starts_with("▶ ● #3 "));

        // Undo back to #1 and create a second branch (#4 -> #5)
        tree.jump_to(&mut rope, UndoNodeId(1)).unwrap();
        for label in ["branch1", "branch2"] {
            let pos = rope.len_chars();
            let tx = Transaction::from_changes(vec![Change::insert(pos, "x")]);
            let (inv, _) = tx.apply(&mut rope);
            tree.record(
                tx,
                inv,
                CursorSet::single(Cursor::point(pos)),
                CursorSet::single(Cursor::point(pos + 1)),
                label,
            );
        }

        let (branched, _) = tree.render_tree();
        let lines: Vec<&str> = branched.lines().skip(2).collect();
        // #0 and #1 stay linear at column 0
        assert!(lines[0].starts_with("  ● #0 "));
        assert!(lines[1].starts_with("  ● #1 "));
        // Fork at #1: #2 is first branch, #3 continues linearly under #2 (`│ ● #3`)
        assert!(lines[2].starts_with("  ├─● #2 "), "got: {}", lines[2]);
        assert!(lines[3].starts_with("  │ ● #3 "), "got: {}", lines[3]);
        // Second branch: #4 is last branch, #5 continues linearly under #4 (`  ● #5`)
        assert!(lines[4].starts_with("  └─● #4 "), "got: {}", lines[4]);
        assert!(lines[5].starts_with("▶   ● #5 "), "got: {}", lines[5]);
    }

    #[test]
    fn compressed_undo_roundtrip_compression_and_hash_validation() {
        let mut rope = Rope::from_str("fn main() {}\n");
        let mut tree = UndoTree::new();

        // Build a branching history with enough repeated text to exercise compression
        for i in 0..25 {
            let pos = rope.len_chars();
            let line = format!("let value_{i} = \"repeated_undo_payload_string\";\n");
            let tx = Transaction::from_changes(vec![Change::insert(pos, line.clone())]);
            let (inv, _) = tx.apply(&mut rope);
            tree.record(
                tx,
                inv,
                CursorSet::single(Cursor::point(pos)),
                CursorSet::single(Cursor::point(pos + line.chars().count())),
                format!("insert line {i}"),
            );
        }
        // Fork a branch
        tree.undo(&mut rope).unwrap();
        let pos = rope.len_chars();
        let branch_txt = "// alternate branch\n";
        let tx = Transaction::from_changes(vec![Change::insert(pos, branch_txt)]);
        let (inv, _) = tx.apply(&mut rope);
        tree.record(
            tx,
            inv,
            CursorSet::single(Cursor::point(pos)),
            CursorSet::single(Cursor::point(pos + branch_txt.chars().count())),
            "branch edit",
        );
        tree.mark_saved();

        let saved_text = rope.to_string();
        let raw_json_len = serde_json::to_vec(&tree).unwrap().len();
        let compressed = tree.to_compressed_bytes(&saved_text).unwrap();
        assert!(
            compressed.len() * 2 < raw_json_len,
            "expected >2x compression: compressed={} raw={}",
            compressed.len(),
            raw_json_len
        );

        // Round-trip on disk via save_compressed / load_compressed
        let tmp_dir = std::env::temp_dir().join(format!("vee_undo_test_{}", std::process::id()));
        let undo_path = undo_file_path_for(&tmp_dir, Path::new("/tmp/project/src/main.rs"));
        tree.save_compressed(&undo_path, &saved_text).unwrap();

        let mut loaded = UndoTree::load_compressed(&undo_path, &saved_text)
            .unwrap()
            .expect("should load matching undo tree");
        assert_eq!(loaded.nodes().len(), tree.nodes().len());
        assert_eq!(loaded.current_id(), tree.current_id());
        assert!(loaded.is_at_saved());

        // Verify undo works on the restored tree
        let mut restored_rope = Rope::from_str(&saved_text);
        loaded.undo(&mut restored_rope).unwrap();
        assert!(!restored_rope.to_string().contains("// alternate branch"));

        // External modification must invalidate the persisted undo file
        let externally_edited = format!("{saved_text}// external edit\n");
        assert!(
            UndoTree::load_compressed(&undo_path, &externally_edited)
                .unwrap()
                .is_none()
        );

        // Corrupt bytes must safely return None
        assert!(UndoTree::from_compressed_bytes(b"corrupt", &saved_text).is_none());

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn undo_grouping_coalesces_edits_and_respects_breaks() {
        let mut rope = Rope::from_str("hi");
        let mut tree = UndoTree::new();

        // Group 1: type " world" one char at a time
        tree.begin_group();
        for ch in " world".chars() {
            let pos = rope.len_chars();
            let tx = Transaction::from_changes(vec![Change::insert(pos, ch.to_string())]);
            let (inv, _) = tx.apply(&mut rope);
            tree.record(
                tx,
                inv,
                CursorSet::single(Cursor::point(pos)),
                CursorSet::single(Cursor::point(pos + 1)),
                "type",
            );
        }
        // Break group mid-session, then type "!"
        tree.break_group();
        let pos = rope.len_chars();
        let tx = Transaction::from_changes(vec![Change::insert(pos, "!")]);
        let (inv, _) = tx.apply(&mut rope);
        tree.record(
            tx,
            inv,
            CursorSet::single(Cursor::point(pos)),
            CursorSet::single(Cursor::point(pos + 1)),
            "type",
        );
        tree.end_group();

        // Empty group creates no node
        let nodes_before_empty = tree.nodes().len();
        tree.begin_group();
        tree.end_group();
        assert_eq!(tree.nodes().len(), nodes_before_empty);

        // Should have root + 2 grouped nodes (not 8!)
        assert_eq!(tree.nodes().len(), 3);
        assert_eq!(rope.to_string(), "hi world!");

        // First undo removes only "!"
        tree.undo(&mut rope).unwrap();
        assert_eq!(rope.to_string(), "hi world");

        // Second undo removes all of " world" in one step
        tree.undo(&mut rope).unwrap();
        assert_eq!(rope.to_string(), "hi");

        // Redo restores " world" then "!"
        tree.redo(&mut rope).unwrap();
        assert_eq!(rope.to_string(), "hi world");
        tree.redo(&mut rope).unwrap();
        assert_eq!(rope.to_string(), "hi world!");

        // Compressed undofile round-trip preserves grouped extra_steps
        let bytes = tree.to_compressed_bytes(&rope.to_string()).unwrap();
        let mut loaded = UndoTree::from_compressed_bytes(&bytes, &rope.to_string()).unwrap();
        let mut rope2 = rope.clone();
        loaded.undo(&mut rope2).unwrap();
        assert_eq!(rope2.to_string(), "hi world");
        loaded.undo(&mut rope2).unwrap();
        assert_eq!(rope2.to_string(), "hi");
    }
}

/// Computes a deterministic flat undo-file path inside `undo_dir` for `file_path`.
pub fn undo_file_path_for(undo_dir: &Path, file_path: &Path) -> PathBuf {
    let canonical = std::fs::canonicalize(file_path).unwrap_or_else(|_| file_path.to_path_buf());
    let path_str = canonical.to_string_lossy();
    let hash = fnv1a_128(path_str.as_bytes());
    let base = canonical
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let safe_base: String = base
        .chars()
        .take(48)
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    undo_dir.join(format!("{hash:032x}-{safe_base}.veeundo.gz"))
}

fn fnv1a_128(bytes: &[u8]) -> u128 {
    const OFFSET_BASIS: u128 = 0x6c62272e07bb014262b821756295c58d;
    const PRIME: u128 = 0x0000000001000000000000000000013b;
    let mut hash = OFFSET_BASIS;
    for &b in bytes {
        hash ^= b as u128;
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}
