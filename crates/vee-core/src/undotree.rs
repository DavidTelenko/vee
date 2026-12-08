use std::time::{SystemTime, UNIX_EPOCH};

use ropey::Rope;

use crate::selection::CursorSet;
use crate::transaction::Transaction;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct UndoNodeId(pub usize);

#[derive(Debug, Clone)]
pub struct UndoNode {
    pub id: UndoNodeId,
    pub parent: Option<UndoNodeId>,
    pub children: Vec<UndoNodeId>,
    pub active_child: Option<UndoNodeId>,
    pub timestamp_secs: u64,
    pub forward: Transaction,
    pub inverse: Transaction,
    pub cursors_before: CursorSet,
    pub cursors_after: CursorSet,
    pub label: String,
}

/// Non-linear branching buffer history (undotree).
/// Preserves every historical branch so edits after `undo` never destroy old timelines.
#[derive(Debug, Clone)]
pub struct UndoTree {
    nodes: Vec<UndoNode>,
    current: UndoNodeId,
    saved_node: UndoNodeId,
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
            cursors_before: CursorSet::default(),
            cursors_after: CursorSet::default(),
            label: "initial".to_string(),
        };
        Self {
            nodes: vec![root],
            current: UndoNodeId(0),
            saved_node: UndoNodeId(0),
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
    pub fn record(
        &mut self,
        forward: Transaction,
        inverse: Transaction,
        cursors_before: CursorSet,
        cursors_after: CursorSet,
        label: impl Into<String>,
    ) -> UndoNodeId {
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
            cursors_before,
            cursors_after,
            label: label.into(),
        };

        self.nodes.push(node);
        let parent = &mut self.nodes[parent_id.0];
        parent.children.push(new_id);
        parent.active_child = Some(new_id);
        self.current = new_id;
        new_id
    }

    /// Standard Neovim `u`: steps up to parent node.
    pub fn undo(&mut self, rope: &mut Rope) -> Option<CursorSet> {
        let cur = &self.nodes[self.current.0];
        let parent = cur.parent?;
        let inv = cur.inverse.clone();
        let cursors = cur.cursors_before.clone();
        inv.apply(rope);
        self.current = parent;
        Some(cursors)
    }

    /// Standard Neovim `<C-r>`: steps down to active child node.
    pub fn redo(&mut self, rope: &mut Rope) -> Option<CursorSet> {
        let child_id = self.nodes[self.current.0].active_child?;
        let child = &self.nodes[child_id.0];
        let fwd = child.forward.clone();
        let cursors = child.cursors_after.clone();
        fwd.apply(rope);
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
            node.inverse.apply(rope);
            final_cursors = Some(node.cursors_before.clone());
        }

        // Redo from LCA down to target, updating active_child along the way
        for window in path_tgt[lca_pos..].windows(2) {
            let parent_id = window[0];
            let child_id = window[1];
            self.nodes[parent_id.0].active_child = Some(child_id);
            let child = &self.nodes[child_id.0];
            child.forward.apply(rope);
            final_cursors = Some(child.cursors_after.clone());
        }

        self.current = target;
        final_cursors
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

    /// Renders an ASCII branching tree for the `:Undotree` buffer and returns
    /// `(rendered_text, line_to_node_id)`.
    pub fn render_tree(&self) -> (String, Vec<Option<UndoNodeId>>) {
        let mut lines = Vec::new();
        let mut mapping = Vec::new();

        lines.push("Undotree (j/k: navigate, <CR>: jump, q: close)".to_string());
        mapping.push(None);
        lines.push("──────────────────────────────────────────────".to_string());
        mapping.push(None);

        self.render_subtree(UndoNodeId(0), "", true, &mut lines, &mut mapping);

        (lines.join("\n"), mapping)
    }

    fn render_subtree(
        &self,
        id: UndoNodeId,
        prefix: &str,
        is_last: bool,
        lines: &mut Vec<String>,
        mapping: &mut Vec<Option<UndoNodeId>>,
    ) {
        let node = &self.nodes[id.0];
        let connector = if id.0 == 0 {
            ""
        } else if is_last {
            "└─ "
        } else {
            "├─ "
        };
        let current_mark = if id == self.current { "▶ " } else { "  " };
        let saved_mark = if id == self.saved_node { " [saved]" } else { "" };
        let summary = self.short_summary(id);

        lines.push(format!(
            "{current_mark}{prefix}{connector}#{} {}{}{}",
            id.0, node.label, saved_mark, summary
        ));
        mapping.push(Some(id));

        let child_prefix = if id.0 == 0 {
            String::new()
        } else if is_last {
            format!("{prefix}   ")
        } else {
            format!("{prefix}│  ")
        };

        for (i, &child) in node.children.iter().enumerate() {
            let last_child = i + 1 == node.children.len();
            self.render_subtree(child, &child_prefix, last_child, lines, mapping);
        }
    }

    fn short_summary(&self, id: UndoNodeId) -> String {
        let node = &self.nodes[id.0];
        if id.0 == 0 || node.forward.is_empty() {
            return String::new();
        }
        let ins: usize = node.forward.changes().iter().map(|c| c.insert_char_len()).sum();
        let del: usize = node.forward.changes().iter().map(|c| c.to - c.from).sum();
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

        // Render tree includes both branches
        let (rendered, mapping) = tree.render_tree();
        assert!(rendered.contains("insert world"));
        assert!(rendered.contains("insert rust"));
        assert!(mapping.contains(&Some(n1)));
        assert!(mapping.contains(&Some(n2)));
    }
}
