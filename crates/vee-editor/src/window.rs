use std::collections::HashMap;

use vee_core::BufferId;
use vee_ui::Rect;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WindowId(pub usize);

#[derive(Debug, Clone)]
pub struct Window {
    pub id: WindowId,
    pub buffer: BufferId,
    pub scroll_line: usize,
    pub scroll_sub_row: usize,
    pub scroll_col: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitDirection {
    /// Stacked top / bottom (`:split`, `<C-w>s`).
    Horizontal,
    /// Side by side left / right (`:vsplit`, `<C-w>v`).
    Vertical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitPlacement {
    /// New window is placed before (left for vertical, top for horizontal).
    Before,
    /// New window is placed after (right for vertical, bottom for horizontal).
    After,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusDir {
    Left,
    Down,
    Up,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SplitSeparator {
    pub x: u16,
    pub y: u16,
    pub len: u16,
    pub vertical: bool,
}

#[derive(Debug, Clone)]
pub enum LayoutNode {
    Leaf(WindowId),
    Split {
        direction: SplitDirection,
        /// Fraction `[0.1, 0.9]` allocated to `first`.
        ratio: f32,
        first: Box<LayoutNode>,
        second: Box<LayoutNode>,
    },
}

/// Binary split tree managing all open editor windows.
#[derive(Debug, Clone)]
pub struct WindowTree {
    pub root: LayoutNode,
    pub windows: HashMap<WindowId, Window>,
    pub active: WindowId,
    next_id: usize,
}

impl WindowTree {
    pub fn new(initial_buffer: BufferId) -> Self {
        let id = WindowId(0);
        let mut windows = HashMap::new();
        windows.insert(
            id,
            Window {
                id,
                buffer: initial_buffer,
                scroll_line: 0,
                scroll_sub_row: 0,
                scroll_col: 0,
            },
        );
        Self {
            root: LayoutNode::Leaf(id),
            windows,
            active: id,
            next_id: 1,
        }
    }

    pub fn window_count(&self) -> usize {
        self.windows.len()
    }

    pub fn active_window(&self) -> &Window {
        &self.windows[&self.active]
    }

    pub fn active_window_mut(&mut self) -> &mut Window {
        self.windows.get_mut(&self.active).unwrap()
    }

    fn alloc_window(
        &mut self,
        buffer: BufferId,
        scroll_line: usize,
        scroll_sub_row: usize,
        scroll_col: usize,
    ) -> WindowId {
        let id = WindowId(self.next_id);
        self.next_id += 1;
        self.windows.insert(
            id,
            Window {
                id,
                buffer,
                scroll_line,
                scroll_sub_row,
                scroll_col,
            },
        );
        id
    }

    /// Splits the active window and focuses the newly created window.
    pub fn split(
        &mut self,
        direction: SplitDirection,
        placement: SplitPlacement,
        buffer: BufferId,
        ratio: f32,
    ) -> WindowId {
        let (sl, ssub, sc) = self
            .windows
            .get(&self.active)
            .map(|w| (w.scroll_line, w.scroll_sub_row, w.scroll_col))
            .unwrap_or((0, 0, 0));
        let new_id = self.alloc_window(buffer, sl, ssub, sc);
        let target = self.active;
        let clamped_ratio = ratio.clamp(0.1, 0.9);
        split_leaf(
            &mut self.root,
            target,
            new_id,
            direction,
            placement,
            clamped_ratio,
        );
        self.active = new_id;
        new_id
    }

    /// Splits at the root of the layout tree (e.g. far-left vertical split for Undotree,
    /// or full-width top horizontal split for Git Fugitive) and focuses the new window.
    pub fn split_root(
        &mut self,
        direction: SplitDirection,
        placement: SplitPlacement,
        buffer: BufferId,
        ratio: f32,
    ) -> WindowId {
        let new_id = self.alloc_window(buffer, 0, 0, 0);
        let clamped_ratio = ratio.clamp(0.1, 0.9);
        let old_root = std::mem::replace(&mut self.root, LayoutNode::Leaf(new_id));
        let (first, second, final_ratio) = match placement {
            SplitPlacement::Before => (
                Box::new(LayoutNode::Leaf(new_id)),
                Box::new(old_root),
                clamped_ratio,
            ),
            SplitPlacement::After => (
                Box::new(old_root),
                Box::new(LayoutNode::Leaf(new_id)),
                1.0 - clamped_ratio,
            ),
        };
        self.root = LayoutNode::Split {
            direction,
            ratio: final_ratio,
            first,
            second,
        };
        self.active = new_id;
        new_id
    }

    /// Closes the active window if more than one window is open. Returns `true` if closed.
    pub fn close_active(&mut self) -> bool {
        self.close_window(self.active)
    }

    /// Closes `target` window if more than one window is open. Returns `true` if closed.
    pub fn close_window(&mut self, target: WindowId) -> bool {
        if self.windows.len() <= 1 || !self.windows.contains_key(&target) {
            return false;
        }
        let Some(new_root) = remove_leaf(self.root.clone(), target) else {
            return false;
        };
        self.root = new_root;
        self.windows.remove(&target);
        if self.active == target || !self.windows.contains_key(&self.active) {
            self.active = first_leaf(&self.root);
        }
        true
    }

    /// Keeps only the active window, closing all other splits (`:only`, `<C-w>o`).
    pub fn only(&mut self) {
        let keep = self.active;
        self.windows.retain(|&id, _| id == keep);
        self.root = LayoutNode::Leaf(keep);
    }

    /// Equalizes all split ratios to 0.5 (`<C-w>=`).
    pub fn equalize(&mut self) {
        equalize_node(&mut self.root);
    }

    /// Adjusts the nearest enclosing split of `direction` containing the active window.
    pub fn resize(&mut self, direction: SplitDirection, delta: f32) -> bool {
        resize_node(&mut self.root, self.active, direction, delta)
    }

    /// Swaps the active window's buffer/scroll with the next window in layout order (`<C-w>x`).
    pub fn swap_next(&mut self) -> bool {
        let order = self.leaf_order();
        if order.len() <= 1 {
            return false;
        }
        let idx = order.iter().position(|&id| id == self.active).unwrap_or(0);
        let next_id = order[(idx + 1) % order.len()];
        let cur_buf = self.windows[&self.active].buffer;
        let cur_sl = self.windows[&self.active].scroll_line;
        let cur_ssub = self.windows[&self.active].scroll_sub_row;
        let cur_sc = self.windows[&self.active].scroll_col;
        let nxt_buf = self.windows[&next_id].buffer;
        let nxt_sl = self.windows[&next_id].scroll_line;
        let nxt_ssub = self.windows[&next_id].scroll_sub_row;
        let nxt_sc = self.windows[&next_id].scroll_col;

        if let Some(w) = self.windows.get_mut(&self.active) {
            w.buffer = nxt_buf;
            w.scroll_line = nxt_sl;
            w.scroll_sub_row = nxt_ssub;
            w.scroll_col = nxt_sc;
        }
        if let Some(w) = self.windows.get_mut(&next_id) {
            w.buffer = cur_buf;
            w.scroll_line = cur_sl;
            w.scroll_sub_row = cur_ssub;
            w.scroll_col = cur_sc;
        }
        true
    }

    pub fn leaf_order(&self) -> Vec<WindowId> {
        let mut out = Vec::new();
        collect_leaves(&self.root, &mut out);
        out
    }

    pub fn focus_next(&mut self) -> bool {
        let order = self.leaf_order();
        if order.len() <= 1 {
            return false;
        }
        let idx = order.iter().position(|&id| id == self.active).unwrap_or(0);
        self.active = order[(idx + 1) % order.len()];
        true
    }

    pub fn focus_prev(&mut self) -> bool {
        let order = self.leaf_order();
        if order.len() <= 1 {
            return false;
        }
        let idx = order.iter().position(|&id| id == self.active).unwrap_or(0);
        self.active = order[(idx + order.len() - 1) % order.len()];
        true
    }

    /// Moves focus geometrically in `dir` within `area`.
    pub fn focus_direction(&mut self, dir: FocusDir, area: Rect) -> bool {
        let (rects, _) = self.layout(area);
        let Some((_, cur)) = rects.iter().find(|&&(id, _)| id == self.active).copied() else {
            return false;
        };
        let cur_cx = cur.x as i32 * 2 + cur.width as i32;
        let cur_cy = cur.y as i32 * 2 + cur.height as i32;

        let mut best: Option<(WindowId, i32)> = None;
        for &(id, r) in &rects {
            if id == self.active {
                continue;
            }
            let r_cx = r.x as i32 * 2 + r.width as i32;
            let r_cy = r.y as i32 * 2 + r.height as i32;
            let (is_candidate, primary_dist, secondary_dist) = match dir {
                FocusDir::Left => {
                    let ok = r.x + r.width <= cur.x;
                    (
                        ok,
                        (cur.x as i32) - (r.x as i32 + r.width as i32),
                        (r_cy - cur_cy).abs(),
                    )
                }
                FocusDir::Right => {
                    let ok = r.x >= cur.x + cur.width;
                    (
                        ok,
                        (r.x as i32) - (cur.x as i32 + cur.width as i32),
                        (r_cy - cur_cy).abs(),
                    )
                }
                FocusDir::Up => {
                    let ok = r.y + r.height <= cur.y;
                    (
                        ok,
                        (cur.y as i32) - (r.y as i32 + r.height as i32),
                        (r_cx - cur_cx).abs(),
                    )
                }
                FocusDir::Down => {
                    let ok = r.y >= cur.y + cur.height;
                    (
                        ok,
                        (r.y as i32) - (cur.y as i32 + cur.height as i32),
                        (r_cx - cur_cx).abs(),
                    )
                }
            };
            if is_candidate {
                let score = primary_dist * 1000 + secondary_dist;
                if best.is_none_or(|(_, best_score)| score < best_score) {
                    best = Some((id, score));
                }
            }
        }
        if let Some((target, _)) = best {
            self.active = target;
            true
        } else {
            false
        }
    }

    pub fn find_window(&self, pred: impl Fn(&Window) -> bool) -> Option<WindowId> {
        self.leaf_order()
            .into_iter()
            .find(|id| self.windows.get(id).is_some_and(&pred))
    }

    pub fn focus_window(&mut self, target: WindowId) -> bool {
        if self.windows.contains_key(&target) {
            self.active = target;
            true
        } else {
            false
        }
    }

    pub fn is_buffer_visible(&self, buffer: BufferId) -> bool {
        self.windows.values().any(|w| w.buffer == buffer)
    }

    /// Computes non-overlapping screen rectangles for all windows plus 1-cell separators.
    pub fn layout(&self, area: Rect) -> (Vec<(WindowId, Rect)>, Vec<SplitSeparator>) {
        let mut rects = Vec::with_capacity(self.windows.len());
        let mut seps = Vec::new();
        layout_node(&self.root, area, &mut rects, &mut seps);
        (rects, seps)
    }
}

fn split_leaf(
    node: &mut LayoutNode,
    target: WindowId,
    new_id: WindowId,
    direction: SplitDirection,
    placement: SplitPlacement,
    ratio: f32,
) -> bool {
    match node {
        LayoutNode::Leaf(id) if *id == target => {
            let existing = *id;
            let (first, second, final_ratio) = match placement {
                SplitPlacement::Before => (
                    Box::new(LayoutNode::Leaf(new_id)),
                    Box::new(LayoutNode::Leaf(existing)),
                    ratio,
                ),
                SplitPlacement::After => (
                    Box::new(LayoutNode::Leaf(existing)),
                    Box::new(LayoutNode::Leaf(new_id)),
                    1.0 - ratio,
                ),
            };
            *node = LayoutNode::Split {
                direction,
                ratio: final_ratio,
                first,
                second,
            };
            true
        }
        LayoutNode::Leaf(_) => false,
        LayoutNode::Split { first, second, .. } => {
            split_leaf(first, target, new_id, direction, placement, ratio)
                || split_leaf(second, target, new_id, direction, placement, ratio)
        }
    }
}

fn remove_leaf(node: LayoutNode, target: WindowId) -> Option<LayoutNode> {
    match node {
        LayoutNode::Leaf(id) => {
            if id == target {
                None
            } else {
                Some(LayoutNode::Leaf(id))
            }
        }
        LayoutNode::Split {
            direction,
            ratio,
            first,
            second,
        } => {
            let f = remove_leaf(*first, target);
            let s = remove_leaf(*second, target);
            match (f, s) {
                (Some(f), Some(s)) => Some(LayoutNode::Split {
                    direction,
                    ratio,
                    first: Box::new(f),
                    second: Box::new(s),
                }),
                (Some(only), None) | (None, Some(only)) => Some(only),
                (None, None) => None,
            }
        }
    }
}

fn first_leaf(node: &LayoutNode) -> WindowId {
    match node {
        LayoutNode::Leaf(id) => *id,
        LayoutNode::Split { first, .. } => first_leaf(first),
    }
}

fn collect_leaves(node: &LayoutNode, out: &mut Vec<WindowId>) {
    match node {
        LayoutNode::Leaf(id) => out.push(*id),
        LayoutNode::Split { first, second, .. } => {
            collect_leaves(first, out);
            collect_leaves(second, out);
        }
    }
}

fn equalize_node(node: &mut LayoutNode) {
    if let LayoutNode::Split {
        ratio,
        first,
        second,
        ..
    } = node
    {
        *ratio = 0.5;
        equalize_node(first);
        equalize_node(second);
    }
}

fn contains_leaf(node: &LayoutNode, target: WindowId) -> bool {
    match node {
        LayoutNode::Leaf(id) => *id == target,
        LayoutNode::Split { first, second, .. } => {
            contains_leaf(first, target) || contains_leaf(second, target)
        }
    }
}

fn resize_node(
    node: &mut LayoutNode,
    target: WindowId,
    direction: SplitDirection,
    delta: f32,
) -> bool {
    match node {
        LayoutNode::Leaf(_) => false,
        LayoutNode::Split {
            direction: d,
            ratio,
            first,
            second,
        } => {
            let in_first = contains_leaf(first, target);
            let in_second = !in_first && contains_leaf(second, target);
            if !in_first && !in_second {
                return false;
            }
            // Try inner split first so resizing affects the most local split of that direction.
            if in_first && resize_node(first, target, direction, delta) {
                return true;
            }
            if in_second && resize_node(second, target, direction, delta) {
                return true;
            }
            if *d == direction {
                let signed = if in_first { delta } else { -delta };
                *ratio = (*ratio + signed).clamp(0.1, 0.9);
                return true;
            }
            false
        }
    }
}

fn layout_node(
    node: &LayoutNode,
    area: Rect,
    rects: &mut Vec<(WindowId, Rect)>,
    seps: &mut Vec<SplitSeparator>,
) {
    match node {
        LayoutNode::Leaf(id) => rects.push((*id, area)),
        LayoutNode::Split {
            direction,
            ratio,
            first,
            second,
        } => match direction {
            SplitDirection::Vertical => {
                if area.width < 3 {
                    layout_node(first, area, rects, seps);
                    return;
                }
                let avail = area.width - 1;
                let w1 = ((avail as f32 * *ratio).round() as u16)
                    .clamp(1, avail.saturating_sub(1).max(1));
                let w2 = avail.saturating_sub(w1);
                let sep_x = area.x + w1;
                seps.push(SplitSeparator {
                    x: sep_x,
                    y: area.y,
                    len: area.height,
                    vertical: true,
                });
                layout_node(
                    first,
                    Rect::new(area.x, area.y, w1, area.height),
                    rects,
                    seps,
                );
                layout_node(
                    second,
                    Rect::new(sep_x + 1, area.y, w2, area.height),
                    rects,
                    seps,
                );
            }
            SplitDirection::Horizontal => {
                if area.height < 3 {
                    layout_node(first, area, rects, seps);
                    return;
                }
                let avail = area.height - 1;
                let h1 = ((avail as f32 * *ratio).round() as u16)
                    .clamp(1, avail.saturating_sub(1).max(1));
                let h2 = avail.saturating_sub(h1);
                let sep_y = area.y + h1;
                seps.push(SplitSeparator {
                    x: area.x,
                    y: sep_y,
                    len: area.width,
                    vertical: false,
                });
                layout_node(
                    first,
                    Rect::new(area.x, area.y, area.width, h1),
                    rects,
                    seps,
                );
                layout_node(
                    second,
                    Rect::new(area.x, sep_y + 1, area.width, h2),
                    rects,
                    seps,
                );
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_layout_and_directional_focus() {
        let mut tree = WindowTree::new(BufferId(1));
        let area = Rect::new(0, 0, 81, 24);
        assert_eq!(tree.window_count(), 1);

        // Vertical split on the left (like Undotree)
        let left = tree.split_root(
            SplitDirection::Vertical,
            SplitPlacement::Before,
            BufferId(2),
            0.25,
        );
        assert_eq!(tree.active, left);
        assert_eq!(tree.window_count(), 2);

        let (rects, seps) = tree.layout(area);
        assert_eq!(rects.len(), 2);
        assert_eq!(seps.len(), 1);
        assert!(seps[0].vertical);
        assert_eq!(rects[0].0, left);
        assert_eq!(rects[0].1.x, 0);
        assert_eq!(rects[1].1.x, rects[0].1.width + 1);

        // Focus right -> moves to original window
        assert!(tree.focus_direction(FocusDir::Right, area));
        assert_eq!(tree.active, WindowId(0));

        // Top horizontal split (like Fugitive)
        let top = tree.split_root(
            SplitDirection::Horizontal,
            SplitPlacement::Before,
            BufferId(3),
            0.35,
        );
        assert_eq!(tree.active, top);
        assert_eq!(tree.window_count(), 3);

        // Focus down from top -> moves into lower split
        assert!(tree.focus_direction(FocusDir::Down, area));
        assert_ne!(tree.active, top);

        // Close top window
        assert!(tree.close_window(top));
        assert_eq!(tree.window_count(), 2);

        // :only collapses back to 1
        tree.only();
        assert_eq!(tree.window_count(), 1);
        assert!(!tree.close_active());
    }
}
