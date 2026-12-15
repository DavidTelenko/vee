use ropey::Rope;
use serde::{Deserialize, Serialize};

/// Association bias when mapping a cursor position through an insertion at that exact offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Assoc {
    /// Cursor stays before newly inserted text (e.g., anchor at start).
    Before,
    /// Cursor moves after newly inserted text (e.g., typing in Insert mode).
    After,
}

/// A single atomic replacement in char offsets `[from, to)` with `insert`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub from: usize,
    pub to: usize,
    pub insert: String,
}

impl Change {
    pub fn new(from: usize, to: usize, insert: impl Into<String>) -> Self {
        assert!(
            from <= to,
            "Change::new requires from ({from}) <= to ({to})"
        );
        Self {
            from,
            to,
            insert: insert.into(),
        }
    }

    pub fn insert(at: usize, text: impl Into<String>) -> Self {
        Self::new(at, at, text)
    }

    pub fn delete(from: usize, to: usize) -> Self {
        Self::new(from, to, String::new())
    }

    pub fn insert_char_len(&self) -> usize {
        self.insert.chars().count()
    }
}

/// Byte-level edit metadata produced when applying a `Transaction`,
/// used for incremental Tree-sitter re-parsing and LSP incremental sync.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ByteEdit {
    pub start_byte: usize,
    pub old_end_byte: usize,
    pub new_end_byte: usize,
    pub start_row: usize,
    pub start_col_byte: usize,
    pub old_end_row: usize,
    pub old_end_col_byte: usize,
    pub new_end_row: usize,
    pub new_end_col_byte: usize,
}

/// An ordered, non-overlapping set of changes applied atomically to a `Rope`.
/// Enables simultaneous synced multi-cursor edits and exact undo/redo inversion.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transaction {
    changes: Vec<Change>,
}

impl Transaction {
    pub fn empty() -> Self {
        Self {
            changes: Vec::new(),
        }
    }

    /// Creates a normalized transaction from arbitrary changes.
    /// Sorts by `(from, to)` and merges overlapping ranges deterministically.
    pub fn from_changes(mut changes: Vec<Change>) -> Self {
        changes.retain(|c| c.from != c.to || !c.insert.is_empty());
        changes.sort_by_key(|c| (c.from, c.to));

        let mut merged: Vec<Change> = Vec::with_capacity(changes.len());
        for c in changes {
            if let Some(last) = merged.last_mut() {
                if c.from < last.to || (c.from == last.to && c.from == last.from) {
                    // Overlapping or identical-point insertions: combine cleanly.
                    last.to = last.to.max(c.to);
                    last.insert.push_str(&c.insert);
                    continue;
                }
            }
            merged.push(c);
        }

        Self { changes: merged }
    }

    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// Applies all changes atomically to `rope`, returning `(inverse_tx, byte_edits)`.
    pub fn apply(&self, rope: &mut Rope) -> (Transaction, Vec<ByteEdit>) {
        if self.changes.is_empty() {
            return (Transaction::empty(), Vec::new());
        }

        let mut inverse_changes = Vec::with_capacity(self.changes.len());
        let mut byte_edits = Vec::with_capacity(self.changes.len());

        // Track cumulative char delta so we can apply forward in order,
        // producing forward-ordered byte edits for Tree-sitter and exact inverse offsets.
        let mut delta: isize = 0;

        for change in &self.changes {
            let cur_from = (change.from as isize + delta) as usize;
            let cur_to = (change.to as isize + delta) as usize;
            let cur_from = cur_from.min(rope.len_chars());
            let cur_to = cur_to.min(rope.len_chars());

            let start_byte = rope.char_to_byte(cur_from);
            let old_end_byte = rope.char_to_byte(cur_to);
            let start_row = rope.char_to_line(cur_from);
            let start_col_byte = start_byte - rope.line_to_byte(start_row);
            let old_end_row = rope.char_to_line(cur_to);
            let old_end_col_byte = old_end_byte - rope.line_to_byte(old_end_row);

            let removed_text = if cur_from < cur_to {
                let s = rope.slice(cur_from..cur_to).to_string();
                rope.remove(cur_from..cur_to);
                s
            } else {
                String::new()
            };
            if !change.insert.is_empty() {
                rope.insert(cur_from, &change.insert);
            }

            let ins_chars = change.insert_char_len();
            let new_end_char = cur_from + ins_chars;
            let new_end_byte = rope.char_to_byte(new_end_char);
            let new_end_row = rope.char_to_line(new_end_char);
            let new_end_col_byte = new_end_byte - rope.line_to_byte(new_end_row);

            byte_edits.push(ByteEdit {
                start_byte,
                old_end_byte,
                new_end_byte,
                start_row,
                start_col_byte,
                old_end_row,
                old_end_col_byte,
                new_end_row,
                new_end_col_byte,
            });

            inverse_changes.push(Change::new(cur_from, new_end_char, removed_text));

            let removed_len = (cur_to - cur_from) as isize;
            delta += ins_chars as isize - removed_len;
        }

        (Transaction::from_changes(inverse_changes), byte_edits)
    }

    /// Maps a char offset from before this transaction to its new char offset after it.
    pub fn map_pos(&self, pos: usize, assoc: Assoc) -> usize {
        let mut delta: isize = 0;
        for c in &self.changes {
            let ins_len = c.insert_char_len() as isize;
            let del_len = (c.to - c.from) as isize;

            if pos < c.from {
                break;
            }
            if pos == c.from {
                if c.from == c.to {
                    // Pure insertion at `pos`
                    match assoc {
                        Assoc::Before => return (pos as isize + delta) as usize,
                        Assoc::After => return (pos as isize + delta + ins_len) as usize,
                    }
                } else {
                    // Replacement/deletion starting at `pos`
                    match assoc {
                        Assoc::Before => return (c.from as isize + delta) as usize,
                        Assoc::After => return (c.from as isize + delta + ins_len) as usize,
                    }
                }
            }
            if pos > c.from && pos < c.to {
                // Inside deleted/replaced span
                return match assoc {
                    Assoc::Before => (c.from as isize + delta) as usize,
                    Assoc::After => (c.from as isize + delta + ins_len) as usize,
                };
            }
            // pos >= c.to
            delta += ins_len - del_len;
        }
        ((pos as isize + delta).max(0)) as usize
    }

    /// Maps a slice of positions that are sorted in non-decreasing order in `O(positions + changes)` time.
    pub fn map_positions_sorted(&self, positions: &mut [usize], assoc: Assoc, max_pos: usize) {
        if self.changes.is_empty() || positions.is_empty() {
            for p in positions {
                *p = (*p).min(max_pos);
            }
            return;
        }

        let mut ci = 0usize;
        let mut delta: isize = 0;
        let n_changes = self.changes.len();

        for pos in positions.iter_mut() {
            let p = *pos;
            while ci < n_changes && self.changes[ci].to <= p {
                let c = &self.changes[ci];
                if c.from == c.to && c.from == p {
                    break;
                }
                delta += c.insert_char_len() as isize - (c.to - c.from) as isize;
                ci += 1;
            }

            let mapped = if ci < n_changes {
                let c = &self.changes[ci];
                let ins_len = c.insert_char_len() as isize;
                if p < c.from {
                    (p as isize + delta).max(0) as usize
                } else if p == c.from {
                    match assoc {
                        Assoc::Before => (c.from as isize + delta).max(0) as usize,
                        Assoc::After => (c.from as isize + delta + ins_len).max(0) as usize,
                    }
                } else {
                    // c.from < p < c.to
                    match assoc {
                        Assoc::Before => (c.from as isize + delta).max(0) as usize,
                        Assoc::After => (c.from as isize + delta + ins_len).max(0) as usize,
                    }
                }
            } else {
                (p as isize + delta).max(0) as usize
            };

            *pos = mapped.min(max_pos);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multicursor_simultaneous_insert_and_inverse() {
        let mut rope = Rope::from_str("foo bar foo baz foo");
        // Insert "!" simultaneously after all three "foo"s (at 3, 11, 19)
        let tx = Transaction::from_changes(vec![
            Change::insert(3, "!"),
            Change::insert(11, "!"),
            Change::insert(19, "!"),
        ]);
        let (inv, edits) = tx.apply(&mut rope);
        assert_eq!(rope.to_string(), "foo! bar foo! baz foo!");
        assert_eq!(edits.len(), 3);

        // Verify cursor position mapping
        assert_eq!(tx.map_pos(3, Assoc::After), 4);
        assert_eq!(tx.map_pos(11, Assoc::After), 13);
        assert_eq!(tx.map_pos(19, Assoc::After), 22);

        // Apply inverse to restore exact original rope
        let _ = inv.apply(&mut rope);
        assert_eq!(rope.to_string(), "foo bar foo baz foo");
    }

    #[test]
    fn multicursor_simultaneous_replace_different_lengths() {
        let mut rope = Rope::from_str("a = 1\nb = 1\nc = 1\n");
        let tx = Transaction::from_changes(vec![
            Change::new(4, 5, "100"),
            Change::new(10, 11, "2000"),
            Change::new(16, 17, "3"),
        ]);
        let (inv, _) = tx.apply(&mut rope);
        assert_eq!(rope.to_string(), "a = 100\nb = 2000\nc = 3\n");
        let _ = inv.apply(&mut rope);
        assert_eq!(rope.to_string(), "a = 1\nb = 1\nc = 1\n");
    }
}
