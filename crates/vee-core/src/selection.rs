use serde::{Deserialize, Serialize};

use crate::transaction::{Assoc, Transaction};

/// A single cursor (possibly with a visual selection anchor).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cursor {
    /// Active moving end of the cursor/selection (char index).
    pub head: usize,
    /// Stationary anchor (equals `head` when not selecting).
    pub anchor: usize,
    /// Sticky display column for vertical j/k movement.
    pub sticky_col: Option<usize>,
}

impl Cursor {
    pub fn point(pos: usize) -> Self {
        Self {
            head: pos,
            anchor: pos,
            sticky_col: None,
        }
    }

    pub fn selection(anchor: usize, head: usize) -> Self {
        Self {
            head,
            anchor,
            sticky_col: None,
        }
    }

    pub fn range(&self) -> (usize, usize) {
        if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        }
    }

    pub fn is_collapsed(&self) -> bool {
        self.head == self.anchor
    }

    pub fn collapse(&mut self) {
        self.anchor = self.head;
    }

    pub fn clamp(&mut self, max_pos: usize) {
        self.head = self.head.min(max_pos);
        self.anchor = self.anchor.min(max_pos);
    }
}

/// Ordered, deduplicated set of cursors supporting simultaneous multi-cursor editing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CursorSet {
    cursors: Vec<Cursor>,
    primary: usize,
}

impl Default for CursorSet {
    fn default() -> Self {
        Self::single(Cursor::point(0))
    }
}

impl CursorSet {
    pub fn single(cursor: Cursor) -> Self {
        Self {
            cursors: vec![cursor],
            primary: 0,
        }
    }

    pub fn from_cursors(cursors: Vec<Cursor>, primary: usize) -> Self {
        if cursors.is_empty() {
            return Self::default();
        }
        let mut set = Self {
            cursors,
            primary: primary.min(0),
        };
        let target_primary = set.cursors.get(primary).copied().unwrap_or(set.cursors[0]);
        set.normalize(target_primary);
        set
    }

    pub fn cursors(&self) -> &[Cursor] {
        &self.cursors
    }

    pub fn cursors_mut(&mut self) -> &mut [Cursor] {
        &mut self.cursors
    }

    pub fn len(&self) -> usize {
        self.cursors.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cursors.is_empty()
    }

    pub fn is_multi(&self) -> bool {
        self.cursors.len() > 1
    }

    pub fn primary_index(&self) -> usize {
        self.primary
    }

    pub fn primary(&self) -> &Cursor {
        &self.cursors[self.primary]
    }

    pub fn primary_mut(&mut self) -> &mut Cursor {
        &mut self.cursors[self.primary]
    }

    /// Adds a new cursor and makes it the primary cursor, merging overlaps.
    pub fn add_cursor(&mut self, cursor: Cursor) {
        self.cursors.push(cursor);
        self.normalize(cursor);
    }

    /// Selects the previous cursor in the set as primary (wraps around).
    pub fn select_prev_primary(&mut self) {
        if self.cursors.len() > 1 {
            self.primary = if self.primary == 0 {
                self.cursors.len() - 1
            } else {
                self.primary - 1
            };
        }
    }

    /// Selects the next cursor in the set as primary (wraps around).
    pub fn select_next_primary(&mut self) {
        if self.cursors.len() > 1 {
            self.primary = (self.primary + 1) % self.cursors.len();
        }
    }

    /// Removes the primary cursor when multiple cursors exist.
    pub fn remove_primary(&mut self) {
        if self.cursors.len() > 1 {
            self.cursors.remove(self.primary);
            if self.primary >= self.cursors.len() {
                self.primary = self.cursors.len() - 1;
            }
        }
    }

    /// Collapses back to the single primary cursor.
    pub fn collapse_to_primary(&mut self) {
        let mut p = *self.primary();
        p.collapse();
        self.cursors.clear();
        self.cursors.push(p);
        self.primary = 0;
    }

    /// Collapses all cursors' selections to their heads while preserving multi-cursor count.
    pub fn collapse_selections(&mut self) {
        for c in &mut self.cursors {
            c.collapse();
        }
        let p = *self.primary();
        self.normalize(p);
    }

    /// Maps every cursor simultaneously through an applied `Transaction` in `O(cursors + changes)` time.
    pub fn map_through(&mut self, tx: &Transaction, assoc: Assoc, max_pos: usize) {
        if tx.is_empty() {
            self.clamp_all(max_pos);
            return;
        }
        // Fast path when all cursors are collapsed (the common case in Insert/Normal multicursor)
        if self.cursors.iter().all(|c| c.is_collapsed()) {
            let mut heads: Vec<usize> = self.cursors.iter().map(|c| c.head).collect();
            tx.map_positions_sorted(&mut heads, assoc, max_pos);
            for (c, h) in self.cursors.iter_mut().zip(heads) {
                c.head = h;
                c.anchor = h;
                c.sticky_col = None;
            }
        } else {
            let mut heads: Vec<usize> = self.cursors.iter().map(|c| c.head).collect();
            let mut anchors: Vec<usize> = self.cursors.iter().map(|c| c.anchor).collect();
            let heads_sorted = heads.windows(2).all(|w| w[0] <= w[1]);
            let anchors_sorted = anchors.windows(2).all(|w| w[0] <= w[1]);
            if heads_sorted {
                tx.map_positions_sorted(&mut heads, assoc, max_pos);
            } else {
                for h in &mut heads {
                    *h = tx.map_pos(*h, assoc).min(max_pos);
                }
            }
            if anchors_sorted {
                tx.map_positions_sorted(&mut anchors, assoc, max_pos);
            } else {
                for a in &mut anchors {
                    *a = tx.map_pos(*a, assoc).min(max_pos);
                }
            }
            for ((c, h), a) in self.cursors.iter_mut().zip(heads).zip(anchors) {
                c.head = h;
                c.anchor = a;
                c.sticky_col = None;
            }
        }
        let p = *self.primary();
        self.normalize(p);
    }

    pub fn clamp_all(&mut self, max_pos: usize) {
        for c in &mut self.cursors {
            c.clamp(max_pos);
        }
        let p = *self.primary();
        self.normalize(p);
    }

    /// Sorts cursors by start position and merges overlapping/duplicate cursors.
    pub fn normalize(&mut self, preferred_primary: Cursor) {
        // Fast path: already sorted and strictly non-overlapping (common after O(N+M) map_through)
        if self.cursors.len() > 1 {
            let already_clean = self.cursors.windows(2).all(|w| {
                let (a_s, a_e) = w[0].range();
                let (b_s, b_e) = w[1].range();
                if w[0].is_collapsed() && w[1].is_collapsed() {
                    a_s < b_s
                } else {
                    a_e <= b_s && (a_s < b_s || a_e < b_e)
                }
            });
            if already_clean {
                return;
            }
        }

        if !self
            .cursors
            .is_sorted_by_key(|c| (c.range().0, c.range().1))
        {
            self.cursors.sort_by_key(|c| (c.range().0, c.range().1));
        }
        let mut merged: Vec<Cursor> = Vec::with_capacity(self.cursors.len());

        for c in self.cursors.drain(..) {
            if let Some(last) = merged.last_mut() {
                let (l_start, l_end) = last.range();
                let (c_start, c_end) = c.range();
                let overlaps = if last.is_collapsed() && c.is_collapsed() {
                    l_start == c_start
                } else {
                    c_start < l_end || (c_start == l_start && c_end == l_end)
                };
                if overlaps {
                    let new_start = l_start.min(c_start);
                    let new_end = l_end.max(c_end);
                    if last.head >= last.anchor {
                        last.anchor = new_start;
                        last.head = new_end;
                    } else {
                        last.head = new_start;
                        last.anchor = new_end;
                    }
                    continue;
                }
            }
            merged.push(c);
        }

        if merged.is_empty() {
            merged.push(Cursor::point(0));
        }

        let pref_pos = preferred_primary.head;
        self.primary = merged
            .iter()
            .enumerate()
            .min_by_key(|(_, c)| c.head.abs_diff(pref_pos))
            .map(|(i, _)| i)
            .unwrap_or(0);
        self.cursors = merged;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_set_deduplicates_and_merges() {
        let mut set = CursorSet::single(Cursor::point(5));
        set.add_cursor(Cursor::point(10));
        set.add_cursor(Cursor::point(5)); // duplicate
        assert_eq!(set.len(), 2);
        assert_eq!(set.cursors()[0].head, 5);
        assert_eq!(set.cursors()[1].head, 10);
    }
}
