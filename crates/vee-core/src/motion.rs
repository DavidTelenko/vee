use ropey::Rope;

/// Character classification matching Vim/Neovim word motion rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Whitespace,
    Word,
    Punct,
}

fn classify(c: char, big_word: bool) -> CharClass {
    if c.is_whitespace() {
        CharClass::Whitespace
    } else if big_word || c.is_alphanumeric() || c == '_' {
        CharClass::Word
    } else {
        CharClass::Punct
    }
}

/// Returns the number of logical lines in `rope`, matching Vim/Neovim semantics:
/// a trailing `\n` terminates the last line rather than creating a phantom empty line.
pub fn effective_line_count(rope: &Rope) -> usize {
    let n = rope.len_lines();
    let len = rope.len_chars();
    if n > 1 && len > 0 && rope.char(len - 1) == '\n' {
        n - 1
    } else {
        n.max(1)
    }
}

/// Returns the char index of the start of `line_idx`.
pub fn line_start_char(rope: &Rope, line_idx: usize) -> usize {
    let clamped = line_idx.min(rope.len_lines().saturating_sub(1));
    rope.line_to_char(clamped)
}

/// Returns the char index of the last non-newline character on `line_idx`
/// (or line start if the line is empty).
pub fn line_last_char(rope: &Rope, line_idx: usize, inclusive_eof: bool) -> usize {
    let clamped = line_idx.min(rope.len_lines().saturating_sub(1));
    let start = rope.line_to_char(clamped);
    let line = rope.line(clamped);
    let mut len = line.len_chars();
    if len > 0 && line.char(len - 1) == '\n' {
        len -= 1;
        if len > 0 && line.char(len - 1) == '\r' {
            len -= 1;
        }
    }
    if len == 0 {
        start
    } else if inclusive_eof {
        start + len
    } else {
        start + len - 1
    }
}

/// Returns the first non-whitespace char on `line_idx` (`^` motion).
pub fn line_first_non_blank(rope: &Rope, line_idx: usize) -> usize {
    let clamped = line_idx.min(rope.len_lines().saturating_sub(1));
    let start = rope.line_to_char(clamped);
    let line = rope.line(clamped);
    for (i, ch) in line.chars().enumerate() {
        if ch == '\n' || ch == '\r' {
            return start;
        }
        if !ch.is_whitespace() {
            return start + i;
        }
    }
    start
}

/// Returns the last non-whitespace char on `line_idx` (`g_` motion).
pub fn line_last_non_blank(rope: &Rope, line_idx: usize) -> usize {
    let clamped = line_idx.min(rope.len_lines().saturating_sub(1));
    let start = rope.line_to_char(clamped);
    let line = rope.line(clamped);
    let mut last_non_ws = None;
    for (i, ch) in line.chars().enumerate() {
        if ch == '\n' || ch == '\r' {
            break;
        }
        if !ch.is_whitespace() {
            last_non_ws = Some(start + i);
        }
    }
    last_non_ws.unwrap_or(start)
}

/// Returns true if `line_idx` contains no characters other than line terminators (`\n`/`\r`).
fn is_empty_line(rope: &Rope, line_idx: usize) -> bool {
    if line_idx >= rope.len_lines() {
        return true;
    }
    let line = rope.line(line_idx);
    line.chars().all(|c| c == '\n' || c == '\r')
}

/// Move left (`h`) within the current line.
pub fn move_left(rope: &Rope, pos: usize, count: usize) -> usize {
    let line = rope.char_to_line(pos.min(rope.len_chars()));
    let start = rope.line_to_char(line);
    pos.saturating_sub(count).max(start)
}

/// Move right (`l`) within the current line.
pub fn move_right(rope: &Rope, pos: usize, count: usize, allow_past_end: bool) -> usize {
    let line = rope.char_to_line(pos.min(rope.len_chars()));
    let end = line_last_char(rope, line, allow_past_end);
    (pos + count).min(end)
}

/// If `line` is hidden inside a closed fold `(s, e)` (`s < line <= e`), returns the fold header `s`.
#[inline]
pub fn snap_line_visible(folds: &[(usize, usize)], line: usize) -> usize {
    if folds.is_empty() {
        return line;
    }
    for &(s, e) in folds {
        if s < line && line <= e {
            return s;
        }
        if s >= line {
            break;
        }
    }
    line
}

/// Returns the next visible (not fold-hidden) line strictly after `line` up to `max_line`.
#[inline]
pub fn next_visible_line(folds: &[(usize, usize)], line: usize, max_line: usize) -> Option<usize> {
    let mut cand = line.saturating_add(1);
    if cand > max_line {
        return None;
    }
    if !folds.is_empty() {
        for &(s, e) in folds {
            if s < cand && cand <= e {
                cand = e.saturating_add(1);
                break;
            }
            if s >= cand {
                break;
            }
        }
    }
    (cand <= max_line).then_some(cand)
}

/// Returns the previous visible (not fold-hidden) line strictly before `line`.
#[inline]
pub fn prev_visible_line(folds: &[(usize, usize)], line: usize) -> Option<usize> {
    if line == 0 {
        return None;
    }
    let cand = line - 1;
    Some(snap_line_visible(folds, cand))
}

/// Steps `start_line` down by `steps` visible lines, clamping at `max_line`.
pub fn step_visible_lines_down(
    folds: &[(usize, usize)],
    start_line: usize,
    steps: usize,
    max_line: usize,
) -> usize {
    if folds.is_empty() {
        return start_line.saturating_add(steps).min(max_line);
    }
    let mut line = start_line.min(max_line);
    for _ in 0..steps {
        match next_visible_line(folds, line, max_line) {
            Some(next) => line = next,
            None => break,
        }
    }
    snap_line_visible(folds, line)
}

/// Steps `start_line` up by `steps` visible lines, clamping at `0`.
pub fn step_visible_lines_up(folds: &[(usize, usize)], start_line: usize, steps: usize) -> usize {
    if folds.is_empty() {
        return start_line.saturating_sub(steps);
    }
    let mut line = snap_line_visible(folds, start_line);
    for _ in 0..steps {
        match prev_visible_line(folds, line) {
            Some(prev) => line = prev,
            None => break,
        }
    }
    line
}

/// Counts visible (non-hidden) line steps from `from_line` to `to_line`.
pub fn visible_lines_between(folds: &[(usize, usize)], from_line: usize, to_line: usize) -> usize {
    if to_line <= from_line {
        return 0;
    }
    let raw = to_line - from_line;
    if folds.is_empty() {
        return raw;
    }
    let mut hidden = 0usize;
    for &(s, e) in folds {
        let lo = (s + 1).max(from_line + 1);
        let hi = e.min(to_line);
        if lo <= hi {
            hidden += hi - lo + 1;
        }
        if s >= to_line {
            break;
        }
    }
    raw.saturating_sub(hidden)
}

/// Exclusive end line covering `visible_rows` visible lines starting at `start_line`.
pub fn end_line_for_visible_rows(
    folds: &[(usize, usize)],
    start_line: usize,
    visible_rows: usize,
    total_lines: usize,
) -> usize {
    if total_lines == 0 || start_line >= total_lines || visible_rows == 0 {
        return start_line.min(total_lines);
    }
    if folds.is_empty() {
        return start_line.saturating_add(visible_rows).min(total_lines);
    }
    let max_line = total_lines - 1;
    let mut line = snap_line_visible(folds, start_line);
    for _ in 1..visible_rows {
        match next_visible_line(folds, line, max_line) {
            Some(next) => line = next,
            None => return total_lines,
        }
    }
    (line + 1).min(total_lines)
}

/// Move up (`k`) preserving sticky column.
pub fn move_up(
    rope: &Rope,
    pos: usize,
    count: usize,
    sticky_col: &mut Option<usize>,
    allow_past_end: bool,
) -> usize {
    move_up_folded(rope, pos, count, sticky_col, allow_past_end, &[])
}

/// Move up (`k`) by `count` visible lines (skipping closed `folds`), preserving sticky column.
pub fn move_up_folded(
    rope: &Rope,
    pos: usize,
    count: usize,
    sticky_col: &mut Option<usize>,
    allow_past_end: bool,
    folds: &[(usize, usize)],
) -> usize {
    let cur_line = rope.char_to_line(pos.min(rope.len_chars()));
    let cur_col = pos - rope.line_to_char(cur_line);
    let target_col = *sticky_col.get_or_insert(cur_col);
    let target_line = step_visible_lines_up(folds, cur_line, count);
    let start = rope.line_to_char(target_line);
    let end = line_last_char(rope, target_line, allow_past_end);
    (start + target_col).min(end)
}

/// Move down (`j`) preserving sticky column.
pub fn move_down(
    rope: &Rope,
    pos: usize,
    count: usize,
    sticky_col: &mut Option<usize>,
    allow_past_end: bool,
) -> usize {
    move_down_folded(rope, pos, count, sticky_col, allow_past_end, &[])
}

/// Move down (`j`) by `count` visible lines (skipping closed `folds`), preserving sticky column.
pub fn move_down_folded(
    rope: &Rope,
    pos: usize,
    count: usize,
    sticky_col: &mut Option<usize>,
    allow_past_end: bool,
    folds: &[(usize, usize)],
) -> usize {
    let cur_line = rope.char_to_line(pos.min(rope.len_chars()));
    let cur_col = pos - rope.line_to_char(cur_line);
    let target_col = *sticky_col.get_or_insert(cur_col);
    let max_line = effective_line_count(rope).saturating_sub(1);
    let target_line = step_visible_lines_down(folds, cur_line, count, max_line);
    let start = rope.line_to_char(target_line);
    let end = line_last_char(rope, target_line, allow_past_end);
    (start + target_col).min(end)
}

/// Terminal display column width of a buffer character (matching `viewport.rs`).
#[inline]
pub fn char_display_width(ch: char) -> usize {
    if ch == '\t' {
        1
    } else {
        unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0)
    }
}

/// Number of non-newline characters on a `RopeSlice` line.
#[inline]
pub fn line_slice_visible_len(line: ropey::RopeSlice<'_>) -> usize {
    let mut n = line.len_chars();
    if n > 0 && line.char(n - 1) == '\n' {
        n -= 1;
    }
    if n > 0 && line.char(n - 1) == '\r' {
        n -= 1;
    }
    n
}

#[inline]
fn row_display_width(line: ropey::RopeSlice<'_>, start: usize, end: usize) -> usize {
    if start >= end {
        return 0;
    }
    line.chars_at(start)
        .take(end - start)
        .map(char_display_width)
        .sum()
}

/// Lines longer than this char threshold switch from word-boundary `Vec<usize>` break tables
/// to O(1) arithmetic virtual wrapping, treating a giant single line like a virtual multi-line
/// buffer for wrapping, navigation, scrolling, rendering, and highlighting.
pub const VIRTUAL_WRAP_LINE_THRESHOLD: usize = 4_096;

/// Unified visual-row layout for a single buffer line wrapped to `wrap_width` columns.
/// - `WordBreaks`: exact word-boundary wrapping for normal lines (`<= VIRTUAL_WRAP_LINE_THRESHOLD`).
/// - `VirtualFixed`: zero-allocation O(1) arithmetic virtual rows for giant lines.
#[derive(Debug, Clone)]
pub enum LineWrapLayout {
    WordBreaks {
        vis_len: usize,
        breaks: Vec<usize>,
    },
    VirtualFixed {
        vis_len: usize,
        row_chars: usize,
        row_count: usize,
    },
}

impl LineWrapLayout {
    /// Computes the visual-row wrap layout for `line` at `wrap_width`.
    /// Normal lines use word-boundary wrapping; giant lines (> 4,096 chars) use O(1) virtual wrapping.
    pub fn for_line(line: ropey::RopeSlice<'_>, wrap_width: usize) -> Self {
        let vis_len = line_slice_visible_len(line);
        if wrap_width == 0 || vis_len == 0 {
            return Self::WordBreaks {
                vis_len,
                breaks: Vec::new(),
            };
        }
        if vis_len > VIRTUAL_WRAP_LINE_THRESHOLD {
            let row_chars = if line.len_bytes() == line.len_chars() {
                wrap_width
            } else {
                let has_wide = line.chars().take(256).any(|ch| char_display_width(ch) > 1);
                if has_wide {
                    (wrap_width / 2).max(1)
                } else {
                    wrap_width
                }
            };
            let row_count = vis_len.div_ceil(row_chars).max(1);
            return Self::VirtualFixed {
                vis_len,
                row_chars,
                row_count,
            };
        }
        Self::WordBreaks {
            vis_len,
            breaks: wrap_line_row_starts(line, wrap_width),
        }
    }

    #[inline]
    pub fn is_virtual(&self) -> bool {
        matches!(self, Self::VirtualFixed { .. })
    }

    #[inline]
    pub fn vis_len(&self) -> usize {
        match *self {
            Self::WordBreaks { vis_len, .. } | Self::VirtualFixed { vis_len, .. } => vis_len,
        }
    }

    /// Number of visual wrapped rows occupied by the line's characters (always >= 1).
    #[inline]
    pub fn row_count(&self) -> usize {
        match self {
            Self::WordBreaks { breaks, .. } => breaks.len() + 1,
            Self::VirtualFixed { row_count, .. } => *row_count,
        }
    }

    /// Number of continuation rows after row 0 (`row_count() - 1`).
    #[inline]
    pub fn continuation_count(&self) -> usize {
        self.row_count().saturating_sub(1)
    }

    /// Char offset within the line where visual row `row` begins.
    #[inline]
    pub fn row_start(&self, row: usize) -> usize {
        match self {
            Self::WordBreaks { vis_len, breaks } => {
                if row == 0 {
                    0
                } else if row <= breaks.len() {
                    breaks[row - 1]
                } else {
                    *vis_len
                }
            }
            Self::VirtualFixed {
                vis_len, row_chars, ..
            } => row.saturating_mul(*row_chars).min(*vis_len),
        }
    }

    /// Exclusive char offset within the line where visual row `row` ends.
    #[inline]
    pub fn row_end(&self, row: usize) -> usize {
        match self {
            Self::WordBreaks { vis_len, breaks } => {
                if row < breaks.len() {
                    breaks[row]
                } else {
                    *vis_len
                }
            }
            Self::VirtualFixed {
                vis_len, row_chars, ..
            } => row
                .saturating_add(1)
                .saturating_mul(*row_chars)
                .min(*vis_len),
        }
    }

    /// Char offset bounds `(start, end)` of visual row `row`.
    #[inline]
    pub fn row_bounds(&self, row: usize) -> (usize, usize) {
        (self.row_start(row), self.row_end(row))
    }

    /// Returns the char offset of the next wrap break at index `break_idx` (0-based continuation row),
    /// or `None` if `break_idx >= continuation_count()`.
    #[inline]
    pub fn break_at(&self, break_idx: usize) -> Option<usize> {
        match self {
            Self::WordBreaks { breaks, .. } => breaks.get(break_idx).copied(),
            Self::VirtualFixed {
                row_chars,
                row_count,
                ..
            } => {
                if break_idx + 1 < *row_count {
                    Some((break_idx + 1).saturating_mul(*row_chars))
                } else {
                    None
                }
            }
        }
    }

    /// Returns the 0-based visual sub-row for `col` (including extra Insert-mode EOL row if `allow_past_end`).
    pub fn row_for_col(
        &self,
        line: ropey::RopeSlice<'_>,
        col: usize,
        wrap_width: usize,
        allow_past_end: bool,
    ) -> usize {
        if wrap_width == 0 {
            return 0;
        }
        match self {
            Self::WordBreaks { vis_len, breaks } => {
                if allow_past_end {
                    wrapped_cursor_row(line, col, breaks, wrap_width)
                } else {
                    breaks.partition_point(|&b| b <= col.min(*vis_len))
                }
            }
            Self::VirtualFixed {
                vis_len,
                row_chars,
                row_count,
            } => {
                let clamped = col.min(*vis_len);
                if clamped == *vis_len {
                    if *vis_len == 0 {
                        0
                    } else if allow_past_end && (*vis_len).is_multiple_of(*row_chars) {
                        *row_count
                    } else {
                        (*row_count).saturating_sub(1)
                    }
                } else {
                    clamped / *row_chars
                }
            }
        }
    }

    /// Total navigable visual rows on this line (including extra Insert-mode EOL row when applicable).
    pub fn row_count_for_mode(
        &self,
        line: ropey::RopeSlice<'_>,
        wrap_width: usize,
        allow_past_end: bool,
    ) -> usize {
        match self {
            Self::WordBreaks { vis_len, breaks } => {
                wrapped_row_count(line, *vis_len, breaks, wrap_width, allow_past_end)
            }
            Self::VirtualFixed {
                vis_len,
                row_chars,
                row_count,
            } => {
                if allow_past_end && *vis_len > 0 && (*vis_len).is_multiple_of(*row_chars) {
                    *row_count + 1
                } else {
                    *row_count
                }
            }
        }
    }
}

/// Computes the char-offset starts of continuation visual rows for `line` wrapped to
/// `wrap_width` terminal display columns, breaking after whitespace so words are kept
/// intact whenever possible.
///
/// Returns an empty `Vec` when the line fits on a single visual row.
pub fn wrap_line_row_starts(line: ropey::RopeSlice<'_>, wrap_width: usize) -> Vec<usize> {
    if wrap_width == 0 {
        return Vec::new();
    }
    let vis_len = line_slice_visible_len(line);
    // O(1) fast path: pure-ASCII lines with `vis_len <= wrap_width` (all chars width <= 1)
    // and any line with `vis_len * 2 <= wrap_width` (max unicode char width is 2) never wrap.
    if (line.len_bytes() == line.len_chars() && vis_len <= wrap_width)
        || vis_len.saturating_mul(2) <= wrap_width
    {
        return Vec::new();
    }

    let mut breaks = Vec::new();
    let mut row_start = 0usize;

    while row_start < vis_len {
        let mut row_cols = 0usize;
        let mut hard_end = None;

        for (offset, ch) in line
            .chars_at(row_start)
            .take(vis_len - row_start)
            .enumerate()
        {
            let cw = char_display_width(ch);
            if row_cols + cw > wrap_width && offset > 0 {
                hard_end = Some(row_start + offset);
                break;
            }
            row_cols += cw;
        }

        let Some(hard_end) = hard_end else {
            break;
        };

        // Scan backward from `hard_end` to find the latest whitespace boundary `b`
        // (where `line.char(b - 1)` is whitespace) so we don't split a word mid-word.
        let mut chosen_break = None;
        for b in ((row_start + 1)..=hard_end).rev() {
            if line.char(b - 1).is_whitespace() {
                // Avoid creating a whitespace-only row if the following word still exceeds
                // `wrap_width` anyway (in that case hard-breaking is cleaner).
                let has_non_ws_before = line
                    .chars_at(row_start)
                    .take(b - row_start)
                    .any(|c| !c.is_whitespace());
                if has_non_ws_before {
                    chosen_break = Some(b);
                    break;
                }
                let mut next_word_cols = 0usize;
                for c in line.chars_at(b).take(vis_len - b) {
                    if c.is_whitespace() {
                        break;
                    }
                    next_word_cols += char_display_width(c);
                    if next_word_cols > wrap_width {
                        break;
                    }
                }
                if next_word_cols <= wrap_width {
                    chosen_break = Some(b);
                    break;
                }
            }
        }
        let next_start = chosen_break.unwrap_or(hard_end);
        breaks.push(next_start);
        row_start = next_start;
    }

    breaks
}

/// Returns the 0-based wrapped visual sub-row index of `col` on `line`.
/// Includes the extra Insert-mode EOL row when `col == vis_len` on a full-width last row.
pub fn wrapped_cursor_row(
    line: ropey::RopeSlice<'_>,
    col: usize,
    breaks: &[usize],
    wrap_width: usize,
) -> usize {
    if wrap_width == 0 {
        return 0;
    }
    let vis_len = line_slice_visible_len(line);
    let clamped_col = col.min(vis_len);
    let mut vrow = breaks.partition_point(|&b| b <= clamped_col);
    let row_start = if vrow == 0 { 0 } else { breaks[vrow - 1] };
    if clamped_col == vis_len
        && vis_len > 0
        && row_display_width(line, row_start, vis_len) >= wrap_width
    {
        vrow += 1;
    }
    vrow
}

/// Steps `(line, sub_row)` backward by `steps` visual wrapped rows, clamping at `(0, 0)`.
pub fn step_visual_back(
    rope: &Rope,
    line: usize,
    sub_row: usize,
    steps: usize,
    wrap_width: usize,
) -> (usize, usize) {
    step_visual_back_folded(rope, line, sub_row, steps, wrap_width, &[])
}

/// Fold-aware version of `step_visual_back`: skips hidden lines in `folds`.
pub fn step_visual_back_folded(
    rope: &Rope,
    mut line: usize,
    mut sub_row: usize,
    mut steps: usize,
    wrap_width: usize,
    folds: &[(usize, usize)],
) -> (usize, usize) {
    if wrap_width == 0 {
        return (step_visible_lines_up(folds, line, steps), 0);
    }
    let snapped = snap_line_visible(folds, line);
    if snapped != line {
        line = snapped;
        sub_row = 0;
    }
    while steps > 0 {
        if steps <= sub_row {
            sub_row -= steps;
            break;
        }
        steps -= sub_row + 1;
        let Some(prev) = prev_visible_line(folds, line) else {
            return (0, 0);
        };
        line = prev;
        let layout = LineWrapLayout::for_line(rope.line(line), wrap_width);
        sub_row = layout.continuation_count();
    }
    (line, sub_row)
}

/// Counts visual rows from `(from_line, from_sub)` to `(to_line, to_sub)`,
/// short-circuiting as soon as the count exceeds `limit` (keeping cost `O(limit)`).
pub fn visual_rows_between(
    rope: &Rope,
    from_line: usize,
    from_sub: usize,
    to_line: usize,
    to_sub: usize,
    wrap_width: usize,
    limit: usize,
) -> usize {
    visual_rows_between_folded(
        rope,
        from_line,
        from_sub,
        to_line,
        to_sub,
        wrap_width,
        limit,
        &[],
    )
}

/// Fold-aware version of `visual_rows_between`: skips hidden lines in `folds`.
#[allow(clippy::too_many_arguments)]
pub fn visual_rows_between_folded(
    rope: &Rope,
    from_line: usize,
    from_sub: usize,
    to_line: usize,
    to_sub: usize,
    wrap_width: usize,
    limit: usize,
    folds: &[(usize, usize)],
) -> usize {
    if wrap_width == 0 {
        return visible_lines_between(folds, from_line, to_line).min(limit + 1);
    }
    if from_line == to_line {
        return to_sub.saturating_sub(from_sub);
    }
    if from_line > to_line {
        return 0;
    }
    let first_rows = LineWrapLayout::for_line(rope.line(from_line), wrap_width).row_count();
    let mut dist = first_rows.saturating_sub(from_sub);
    if dist > limit {
        return dist;
    }
    let mut cur = from_line;
    while let Some(next) = next_visible_line(folds, cur, to_line) {
        if next >= to_line {
            break;
        }
        dist += LineWrapLayout::for_line(rope.line(next), wrap_width).row_count();
        if dist > limit {
            return dist;
        }
        cur = next;
    }
    dist + to_sub
}

fn wrapped_row_count(
    line: ropey::RopeSlice<'_>,
    vis_len: usize,
    breaks: &[usize],
    wrap_width: usize,
    allow_past_end: bool,
) -> usize {
    let base = breaks.len() + 1;
    if allow_past_end && vis_len > 0 {
        let last_start = breaks.last().copied().unwrap_or(0);
        if row_display_width(line, last_start, vis_len) >= wrap_width {
            return base + 1;
        }
    }
    base
}

fn char_offset_for_display_col(
    line: ropey::RopeSlice<'_>,
    r_start: usize,
    r_end: usize,
    target_vis_col: usize,
    allow_at_r_end: bool,
) -> usize {
    let mut cols = 0usize;
    let mut best = r_start;
    for (idx, ch) in line.chars_at(r_start).take(r_end - r_start).enumerate() {
        let c_pos = r_start + idx;
        if cols > target_vis_col {
            return best;
        }
        best = c_pos;
        if cols == target_vis_col {
            return c_pos;
        }
        cols += char_display_width(ch);
    }
    if allow_at_r_end && cols <= target_vis_col {
        r_end
    } else {
        best
    }
}

/// Move down by visual wrapped display lines (width `wrap_width`), preserving sticky visual column.
pub fn move_down_wrapped(
    rope: &Rope,
    pos: usize,
    count: usize,
    sticky_col: &mut Option<usize>,
    wrap_width: usize,
    allow_past_end: bool,
) -> usize {
    move_down_wrapped_folded(
        rope,
        pos,
        count,
        sticky_col,
        wrap_width,
        allow_past_end,
        &[],
    )
}

/// Move down by visual wrapped display lines (width `wrap_width`), skipping closed `folds`.
pub fn move_down_wrapped_folded(
    rope: &Rope,
    pos: usize,
    count: usize,
    sticky_col: &mut Option<usize>,
    wrap_width: usize,
    allow_past_end: bool,
    folds: &[(usize, usize)],
) -> usize {
    if wrap_width == 0 {
        return move_down_folded(rope, pos, count, sticky_col, allow_past_end, folds);
    }
    let total_lines = effective_line_count(rope);
    let mut cur_line = rope
        .char_to_line(pos.min(rope.len_chars()))
        .min(total_lines.saturating_sub(1));
    let cur_col = pos.saturating_sub(rope.line_to_char(cur_line));

    let cur_slice = rope.line(cur_line);
    let mut layout = LineWrapLayout::for_line(cur_slice, wrap_width);
    let mut sub_row = layout.row_for_col(cur_slice, cur_col, wrap_width, allow_past_end);
    let vis_col = if sub_row > layout.continuation_count() {
        0
    } else {
        let (cur_r_start, _) = layout.row_bounds(sub_row);
        row_display_width(cur_slice, cur_r_start, cur_col.min(layout.vis_len()))
    };
    let target_vis_col = *sticky_col.get_or_insert(vis_col);
    let max_line = total_lines.saturating_sub(1);

    let mut remaining = count;
    while remaining > 0 {
        let num_rows = layout.row_count_for_mode(rope.line(cur_line), wrap_width, allow_past_end);
        let avail_in_line = num_rows.saturating_sub(sub_row + 1);
        if avail_in_line >= remaining {
            sub_row += remaining;
            break;
        }
        remaining -= avail_in_line + 1;
        if let Some(next_line) = next_visible_line(folds, cur_line, max_line) {
            cur_line = next_line;
            sub_row = 0;
            layout = LineWrapLayout::for_line(rope.line(cur_line), wrap_width);
        } else {
            sub_row = num_rows.saturating_sub(1);
            break;
        }
    }

    let start = rope.line_to_char(cur_line);
    let end = line_last_char(rope, cur_line, allow_past_end);
    if sub_row > layout.continuation_count() {
        // Extra Insert-mode EOL row after a full-width last row
        return end;
    }
    let (r_start, r_end) = layout.row_bounds(sub_row);
    let allow_at_r_end = allow_past_end && sub_row == layout.continuation_count();
    let desired_col = char_offset_for_display_col(
        rope.line(cur_line),
        r_start,
        r_end,
        target_vis_col,
        allow_at_r_end,
    );
    (start + desired_col).min(end)
}

/// Move up by visual wrapped display lines (width `wrap_width`), preserving sticky visual column.
pub fn move_up_wrapped(
    rope: &Rope,
    pos: usize,
    count: usize,
    sticky_col: &mut Option<usize>,
    wrap_width: usize,
    allow_past_end: bool,
) -> usize {
    move_up_wrapped_folded(
        rope,
        pos,
        count,
        sticky_col,
        wrap_width,
        allow_past_end,
        &[],
    )
}

/// Move up by visual wrapped display lines (width `wrap_width`), skipping closed `folds`.
pub fn move_up_wrapped_folded(
    rope: &Rope,
    pos: usize,
    count: usize,
    sticky_col: &mut Option<usize>,
    wrap_width: usize,
    allow_past_end: bool,
    folds: &[(usize, usize)],
) -> usize {
    if wrap_width == 0 {
        return move_up_folded(rope, pos, count, sticky_col, allow_past_end, folds);
    }
    let total_lines = effective_line_count(rope);
    let mut cur_line = rope
        .char_to_line(pos.min(rope.len_chars()))
        .min(total_lines.saturating_sub(1));
    let cur_col = pos.saturating_sub(rope.line_to_char(cur_line));

    let cur_slice = rope.line(cur_line);
    let mut layout = LineWrapLayout::for_line(cur_slice, wrap_width);
    let mut sub_row = layout.row_for_col(cur_slice, cur_col, wrap_width, allow_past_end);
    let vis_col = if sub_row > layout.continuation_count() {
        0
    } else {
        let (cur_r_start, _) = layout.row_bounds(sub_row);
        row_display_width(cur_slice, cur_r_start, cur_col.min(layout.vis_len()))
    };
    let target_vis_col = *sticky_col.get_or_insert(vis_col);

    let mut remaining = count;
    while remaining > 0 {
        if sub_row >= remaining {
            sub_row -= remaining;
            break;
        }
        remaining -= sub_row + 1;
        if let Some(prev_line) = prev_visible_line(folds, cur_line) {
            cur_line = prev_line;
            let prev_slice = rope.line(cur_line);
            layout = LineWrapLayout::for_line(prev_slice, wrap_width);
            let num_rows = layout.row_count_for_mode(prev_slice, wrap_width, allow_past_end);
            sub_row = num_rows.saturating_sub(1);
        } else {
            sub_row = 0;
            break;
        }
    }

    let start = rope.line_to_char(cur_line);
    let end = line_last_char(rope, cur_line, allow_past_end);
    if sub_row > layout.continuation_count() {
        return end;
    }
    let (r_start, r_end) = layout.row_bounds(sub_row);
    let allow_at_r_end = allow_past_end && sub_row == layout.continuation_count();
    let desired_col = char_offset_for_display_col(
        rope.line(cur_line),
        r_start,
        r_end,
        target_vis_col,
        allow_at_r_end,
    );
    (start + desired_col).min(end)
}

/// Neovim `w` / `W` motion: start of next word (stops on empty lines, matching `:help w`).
/// Streams via `rope.chars_at(pos)` for O(1) amortized char access instead of O(log N) per char.
pub fn move_word_forward(rope: &Rope, mut pos: usize, count: usize, big_word: bool) -> usize {
    let len = rope.len_chars();
    if len == 0 || count == 0 {
        return pos.min(len.saturating_sub(1));
    }
    let last_line = effective_line_count(rope).saturating_sub(1);
    let max_pos = line_last_char(rope, last_line, false);
    if pos >= max_pos {
        return max_pos;
    }

    let mut chars = rope.chars_at(pos);
    let mut cur_ch = chars.next();

    for _ in 0..count {
        if pos >= max_pos {
            return max_pos;
        }
        let Some(ch) = cur_ch else {
            return max_pos;
        };
        if ch == '\n' {
            // Currently on an empty line: step to start of next line, then skip leading spaces
            pos += 1;
            cur_ch = chars.next();
            while let Some(c) = cur_ch {
                if c == '\n' || !c.is_whitespace() {
                    break;
                }
                pos += 1;
                cur_ch = chars.next();
            }
            if pos >= len {
                return max_pos;
            }
            continue;
        }

        let start_class = classify(ch, big_word);
        if start_class != CharClass::Whitespace {
            while let Some(c) = cur_ch {
                if c == '\n' || classify(c, big_word) != start_class {
                    break;
                }
                pos += 1;
                cur_ch = chars.next();
            }
        }
        // Skip whitespace; if we cross a newline into an empty line, stop on that empty line!
        while let Some(c) = cur_ch {
            if classify(c, big_word) != CharClass::Whitespace {
                break;
            }
            if c == '\n' {
                pos += 1;
                cur_ch = chars.next();
                if pos >= len {
                    return max_pos;
                }
                if matches!(cur_ch, Some('\n' | '\r') | None) {
                    break;
                }
            } else {
                pos += 1;
                cur_ch = chars.next();
            }
        }
        if pos >= len {
            return max_pos;
        }
    }
    pos.min(max_pos)
}

/// Neovim operator-pending `w` / `W` motion (handles `dw`/`yw` EOL clamping and `cw` -> `ce`).
pub fn move_word_forward_operator(
    rope: &Rope,
    pos: usize,
    count: usize,
    big_word: bool,
    is_change: bool,
) -> usize {
    let len = rope.len_chars();
    if len == 0 || pos >= len {
        return len;
    }
    if is_change && classify(rope.char(pos), big_word) != CharClass::Whitespace {
        // Neovim special case (:help cw): `cw` on a word behaves like `ce`
        let end = move_word_end(rope, pos, count, big_word);
        return (end + 1).min(len);
    }
    let start_line = rope.char_to_line(pos);
    let start_eol = line_last_char(rope, start_line, true);

    // Run count - 1 normal word steps, then final step clamped to current line's EOL if it crosses lines
    let mut cur = pos;
    for i in 0..count {
        let cur_line = rope.char_to_line(cur.min(len));
        let cur_eol = line_last_char(rope, cur_line, true);
        if cur >= len {
            return len;
        }
        if rope.char(cur) == '\n' {
            cur = move_word_forward(rope, cur, 1, big_word);
            continue;
        }
        let start_class = classify(rope.char(cur), big_word);
        if start_class != CharClass::Whitespace {
            while cur < cur_eol && classify(rope.char(cur), big_word) == start_class {
                cur += 1;
            }
        }
        while cur < cur_eol && classify(rope.char(cur), big_word) == CharClass::Whitespace {
            cur += 1;
        }
        // If we reached EOL on the last repetition, Neovim stops at EOL (doesn't eat the newline)
        if i + 1 == count {
            if cur >= cur_eol && cur_line == start_line {
                return start_eol;
            }
            return cur.min(len);
        }
        // Otherwise cross onto next line if at EOL
        if cur >= cur_eol && cur < len && rope.char(cur) == '\n' {
            cur += 1;
            while cur < len && rope.char(cur) != '\n' && rope.char(cur).is_whitespace() {
                cur += 1;
            }
        }
    }
    cur.min(len)
}

/// Neovim `b` / `B` motion: start of previous word (stops on empty lines, matching `:help b`).
pub fn move_word_backward(rope: &Rope, mut pos: usize, count: usize, big_word: bool) -> usize {
    let len = rope.len_chars();
    if len == 0 {
        return 0;
    }
    pos = pos.min(len - 1);
    for _ in 0..count {
        if pos == 0 {
            return 0;
        }
        pos -= 1;
        // Skip backward over whitespace; stop if we land on an empty line
        while pos > 0 && classify(rope.char(pos), big_word) == CharClass::Whitespace {
            if rope.char(pos) == '\n' {
                let line = rope.char_to_line(pos);
                if is_empty_line(rope, line) {
                    pos = rope.line_to_char(line);
                    break;
                }
            }
            pos -= 1;
        }
        if is_empty_line(rope, rope.char_to_line(pos)) {
            continue;
        }
        if classify(rope.char(pos), big_word) == CharClass::Whitespace {
            return pos;
        }
        let target_class = classify(rope.char(pos), big_word);
        while pos > 0
            && rope.char(pos - 1) != '\n'
            && classify(rope.char(pos - 1), big_word) == target_class
        {
            pos -= 1;
        }
    }
    pos
}

/// Insert-mode delete-word-backward target position (Neovim `i_CTRL-W` / `<C-BS>`):
/// - If `pos` is on a line past column 0, deletes backward within the current line only
///   (skipping horizontal whitespace, then a contiguous word or punctuation run) without
///   crossing the preceding newline.
/// - If `pos` is at column 0 of a line (`pos > 0`), deletes only the preceding newline.
pub fn word_backward_in_line(rope: &Rope, pos: usize) -> usize {
    let pos = pos.min(rope.len_chars());
    if pos == 0 {
        return 0;
    }
    let line = rope.char_to_line(pos);
    let line_start = rope.line_to_char(line);
    if pos == line_start {
        return pos - 1;
    }
    let mut cur = pos;
    while cur > line_start && classify(rope.char(cur - 1), false) == CharClass::Whitespace {
        cur -= 1;
    }
    if cur > line_start {
        let target_class = classify(rope.char(cur - 1), false);
        while cur > line_start && classify(rope.char(cur - 1), false) == target_class {
            cur -= 1;
        }
    }
    cur
}

/// Neovim `e` / `E` motion: end of current/next word.
pub fn move_word_end(rope: &Rope, mut pos: usize, count: usize, big_word: bool) -> usize {
    let len = rope.len_chars();
    if len == 0 {
        return 0;
    }
    let last_line = effective_line_count(rope).saturating_sub(1);
    let max_pos = line_last_char(rope, last_line, false);
    for _ in 0..count {
        if pos >= max_pos {
            return max_pos;
        }
        pos += 1;
        while pos < max_pos && classify(rope.char(pos), big_word) == CharClass::Whitespace {
            pos += 1;
        }
        if pos >= max_pos {
            return max_pos;
        }
        let target_class = classify(rope.char(pos), big_word);
        while pos < max_pos
            && rope.char(pos + 1) != '\n'
            && classify(rope.char(pos + 1), big_word) == target_class
        {
            pos += 1;
        }
    }
    pos.min(max_pos)
}

/// Neovim `ge` / `gE` motion: backward to end of previous word.
pub fn move_word_end_backward(rope: &Rope, mut pos: usize, count: usize, big_word: bool) -> usize {
    let len = rope.len_chars();
    if len == 0 {
        return 0;
    }
    pos = pos.min(len - 1);
    for _ in 0..count {
        if pos == 0 {
            return 0;
        }
        let start_class = classify(rope.char(pos), big_word);
        if start_class != CharClass::Whitespace {
            // Walk back out of the current word
            while pos > 0
                && rope.char(pos - 1) != '\n'
                && classify(rope.char(pos - 1), big_word) == start_class
            {
                pos -= 1;
            }
        }
        if pos == 0 {
            return 0;
        }
        pos -= 1;
        // Skip backward over whitespace to land on the last char of the previous word
        while pos > 0 && classify(rope.char(pos), big_word) == CharClass::Whitespace {
            pos -= 1;
        }
    }
    pos
}

/// Neovim `f`/`t`/`F`/`T` single-line character find.
/// When `repeat` is true (for `;` / `,`) and `till` is true, starts 1 char further so
/// repeating `t`/`T` advances past an adjacent match just like Neovim.
pub fn find_char_on_line(
    rope: &Rope,
    pos: usize,
    target: char,
    forward: bool,
    till: bool,
    count: usize,
) -> Option<usize> {
    find_char_on_line_ex(rope, pos, target, forward, till, count, false)
}

pub fn find_char_on_line_ex(
    rope: &Rope,
    pos: usize,
    target: char,
    forward: bool,
    till: bool,
    count: usize,
    repeat: bool,
) -> Option<usize> {
    let line_idx = rope.char_to_line(pos.min(rope.len_chars()));
    let line_start = rope.line_to_char(line_idx);
    let line_end = line_last_char(rope, line_idx, false);
    let mut found = 0;

    if forward {
        let mut start = pos + 1;
        if repeat && till && start <= line_end && rope.char(start) == target {
            start += 1;
        }
        if start > line_end {
            return None;
        }
        for idx in start..=line_end {
            if rope.char(idx) == target {
                found += 1;
                if found == count {
                    return Some(if till { idx.saturating_sub(1) } else { idx });
                }
            }
        }
    } else {
        let mut end = pos;
        if repeat && till && end > line_start && rope.char(end - 1) == target {
            end -= 1;
        }
        for idx in (line_start..end).rev() {
            if rope.char(idx) == target {
                found += 1;
                if found == count {
                    return Some(if till { idx + 1 } else { idx });
                }
            }
        }
    }
    None
}

/// Bracket pairs supported by `%` / `gm` matching bracket motions.
pub const BRACKET_PAIRS: [(char, char); 4] = [('(', ')'), ('[', ']'), ('{', '}'), ('<', '>')];

/// Match the bracket at `start` within `range`, skipping candidate positions where `skip(idx)` is true.
pub fn match_bracket_at_in_range<F>(
    rope: &Rope,
    start: usize,
    range: std::ops::Range<usize>,
    mut skip: F,
) -> Option<usize>
where
    F: FnMut(usize) -> bool,
{
    let len = rope.len_chars();
    let range_start = range.start.min(len);
    let range_end = range.end.min(len);
    if start < range_start || start >= range_end {
        return None;
    }
    let ch = rope.char(start);
    for &(open, close) in &BRACKET_PAIRS {
        if ch == open {
            let mut depth = 1usize;
            for idx in (start + 1)..range_end {
                let c = rope.char(idx);
                if (c == open || c == close) && skip(idx) {
                    continue;
                }
                if c == open {
                    depth += 1;
                } else if c == close {
                    depth -= 1;
                    if depth == 0 {
                        return Some(idx);
                    }
                }
            }
            return None;
        } else if ch == close {
            let mut depth = 1usize;
            for idx in (range_start..start).rev() {
                let c = rope.char(idx);
                if (c == open || c == close) && skip(idx) {
                    continue;
                }
                if c == close {
                    depth += 1;
                } else if c == open {
                    depth -= 1;
                    if depth == 0 {
                        return Some(idx);
                    }
                }
            }
            return None;
        }
    }
    None
}

/// Neovim `%` matching bracket motion.
pub fn match_bracket(rope: &Rope, pos: usize) -> Option<usize> {
    let len = rope.len_chars();
    if len == 0 || pos >= len {
        return None;
    }
    // Find bracket at or after pos on current line
    let line_idx = rope.char_to_line(pos);
    let line_end = line_last_char(rope, line_idx, false);
    let mut start = None;
    for idx in pos..=line_end {
        let ch = rope.char(idx);
        if BRACKET_PAIRS.iter().any(|&(o, c)| ch == o || ch == c) {
            start = Some(idx);
            break;
        }
    }
    match_bracket_at_in_range(rope, start?, 0..len, |_| false)
}

/// Neovim `{` / `}` paragraph motions.
pub fn move_paragraph(rope: &Rope, pos: usize, forward: bool, count: usize) -> usize {
    let total_lines = rope.len_lines();
    if total_lines == 0 {
        return 0;
    }
    let mut line = rope.char_to_line(pos.min(rope.len_chars()));
    let is_blank = |l: usize| rope.line(l).chars().all(|c| c.is_whitespace());

    for _ in 0..count {
        if forward {
            while line + 1 < total_lines && is_blank(line) {
                line += 1;
            }
            while line + 1 < total_lines && !is_blank(line) {
                line += 1;
            }
        } else {
            while line > 0 && is_blank(line) {
                line -= 1;
            }
            while line > 0 && !is_blank(line) {
                line -= 1;
            }
        }
    }
    rope.line_to_char(line)
}

/// Extracts the word under `pos` (for `*`, `#`, `<C-n>` multicursor).
pub fn word_range_at(rope: &Rope, pos: usize, big_word: bool) -> Option<(usize, usize)> {
    let len = rope.len_chars();
    if len == 0 || pos >= len {
        return None;
    }
    let ch = rope.char(pos);
    let cls = classify(ch, big_word);
    let mut start = pos;
    while start > 0 && classify(rope.char(start - 1), big_word) == cls {
        start -= 1;
    }
    let mut end = pos + 1;
    while end < len && classify(rope.char(end), big_word) == cls {
        end += 1;
    }
    Some((start, end))
}

/// Neovim text objects: `iw`/`aw`, `iW`/`aW`, `is`/`as` (subword), `i"`/`a"`, `i'`/`a'`, `i`/`a`, `i(`/`)`, `i[`/`]`, `i{`/`}`, `i<`/`>`, `ip`/`ap`.
pub fn text_object_range(
    rope: &Rope,
    pos: usize,
    inner: bool,
    obj: char,
) -> Option<(usize, usize)> {
    let len = rope.len_chars();
    if len == 0 {
        return None;
    }
    let pos = pos.min(len - 1);

    match obj {
        'w' | 'W' => {
            let big = obj == 'W';
            let (mut start, mut end) = word_range_at(rope, pos, big)?;
            if !inner {
                let mut trailing_ws = end;
                while trailing_ws < len
                    && rope.char(trailing_ws).is_whitespace()
                    && rope.char(trailing_ws) != '\n'
                {
                    trailing_ws += 1;
                }
                if trailing_ws > end {
                    end = trailing_ws;
                } else {
                    while start > 0
                        && rope.char(start - 1).is_whitespace()
                        && rope.char(start - 1) != '\n'
                    {
                        start -= 1;
                    }
                }
            }
            Some((start, end))
        }
        's' => subword_text_object(rope, pos, inner),
        '"' | '\'' | '`' => quote_text_object(rope, pos, obj, inner),
        'j' | 'q' => any_quote_text_object(rope, pos, inner),
        '(' | ')' | 'b' => pair_text_object(rope, pos, '(', ')', inner),
        '[' | ']' => pair_text_object(rope, pos, '[', ']', inner),
        '{' | '}' | 'B' => pair_text_object(rope, pos, '{', '}', inner),
        '<' | '>' => pair_text_object(rope, pos, '<', '>', inner),
        'p' => paragraph_text_object(rope, pos, inner),
        _ => None,
    }
}

fn quote_text_object(rope: &Rope, pos: usize, quote: char, inner: bool) -> Option<(usize, usize)> {
    let line_idx = rope.char_to_line(pos);
    let line_start = rope.line_to_char(line_idx);
    let line_end = line_last_char(rope, line_idx, true);

    let mut quotes = Vec::new();
    for idx in line_start..line_end {
        if rope.char(idx) == quote && (idx == line_start || rope.char(idx - 1) != '\\') {
            quotes.push(idx);
        }
    }
    for pair in quotes.chunks(2) {
        if pair.len() == 2 {
            let (open, close) = (pair[0], pair[1]);
            if pos <= close {
                return if inner {
                    Some((open + 1, close))
                } else {
                    Some((open, close + 1))
                };
            }
        }
    }
    None
}

/// Selects inside/around any quote (`"`, `'`, or `` ` ``), mirroring `nvim-various-textobjs` `iq`/`aq`
/// and user's `ij`/`aj` mappings. Prefers the innermost enclosing quote pair; otherwise the nearest
/// upcoming quote pair on the current line.
fn any_quote_text_object(rope: &Rope, pos: usize, inner: bool) -> Option<(usize, usize)> {
    let mut best_enclosing: Option<(usize, usize)> = None;
    let mut best_upcoming: Option<(usize, usize)> = None;

    for q in ['"', '\'', '`'] {
        if let Some((open, close_excl)) = quote_text_object(rope, pos, q, false) {
            let close = close_excl.saturating_sub(1);
            if open <= pos && pos <= close {
                let better = best_enclosing
                    .map(|(bo, bc)| (close - open) < (bc - bo))
                    .unwrap_or(true);
                if better {
                    best_enclosing = Some((open, close));
                }
            } else if open > pos {
                let better = best_upcoming.map(|(bo, _)| open < bo).unwrap_or(true);
                if better {
                    best_upcoming = Some((open, close));
                }
            }
        }
    }

    best_enclosing.or(best_upcoming).map(|(open, close)| {
        if inner {
            (open + 1, close)
        } else {
            (open, close + 1)
        }
    })
}

fn pair_text_object(
    rope: &Rope,
    pos: usize,
    open: char,
    close: char,
    inner: bool,
) -> Option<(usize, usize)> {
    let len = rope.len_chars();
    let mut depth = 0usize;
    let mut open_pos = None;

    for idx in (0..=pos).rev() {
        let c = rope.char(idx);
        if c == close && idx != pos {
            depth += 1;
        } else if c == open {
            if depth == 0 {
                open_pos = Some(idx);
                break;
            } else {
                depth -= 1;
            }
        }
    }
    let start = open_pos?;
    let mut depth = 0usize;
    let mut close_pos = None;
    for idx in (start + 1)..len {
        let c = rope.char(idx);
        if c == open {
            depth += 1;
        } else if c == close {
            if depth == 0 {
                close_pos = Some(idx);
                break;
            } else {
                depth -= 1;
            }
        }
    }
    let end = close_pos?;
    if inner {
        Some((start + 1, end))
    } else {
        Some((start, end + 1))
    }
}

/// Returns the inclusive `(start_line, end_line)` for `ip` (`inner = true`) or `ap` (`inner = false`).
pub fn paragraph_line_range(rope: &Rope, pos: usize, inner: bool) -> Option<(usize, usize)> {
    let total_lines = effective_line_count(rope);
    if total_lines == 0 {
        return None;
    }
    let cur_line = rope
        .char_to_line(pos.min(rope.len_chars()))
        .min(total_lines.saturating_sub(1));
    let is_blank = |l: usize| rope.line(l).chars().all(|c| c.is_whitespace());
    let cur_blank = is_blank(cur_line);

    let mut start_line = cur_line;
    while start_line > 0 && is_blank(start_line - 1) == cur_blank {
        start_line -= 1;
    }
    let mut end_line = cur_line;
    while end_line + 1 < total_lines && is_blank(end_line + 1) == cur_blank {
        end_line += 1;
    }
    if !inner && !cur_blank {
        let orig_end = end_line;
        while end_line + 1 < total_lines && is_blank(end_line + 1) {
            end_line += 1;
        }
        if end_line == orig_end {
            while start_line > 0 && is_blank(start_line - 1) {
                start_line -= 1;
            }
        }
    }
    Some((start_line, end_line))
}

fn paragraph_text_object(rope: &Rope, pos: usize, inner: bool) -> Option<(usize, usize)> {
    let (start_line, end_line) = paragraph_line_range(rope, pos, inner)?;
    let start_char = rope.line_to_char(start_line);
    let end_char = if end_line + 1 < rope.len_lines() {
        rope.line_to_char(end_line + 1)
    } else {
        rope.len_chars()
    };
    Some((start_char, end_char))
}

/// Finds all occurrences of `needle` in `rope` without copying the whole rope into a `String`.
/// Returns `(start_char, end_char)` pairs.
pub fn find_all_occurrences(rope: &Rope, needle: &str) -> Vec<(usize, usize)> {
    if needle.is_empty() {
        return Vec::new();
    }
    let needle_bytes = needle.as_bytes();
    let needle_len = needle_bytes.len();
    let needle_chars = needle.chars().count();
    let mut results = Vec::new();

    // Stream rope chunks with a single reused boundary buffer (zero allocs inside loop!)
    let mut chunk_byte_offset = 0usize;
    let mut tail = String::with_capacity(needle_len);
    let mut bridge = String::with_capacity(needle_len * 2);

    for chunk in rope.chunks() {
        // 1. Check cross-chunk boundary matches using `tail + prefix of chunk`
        if !tail.is_empty() && needle_len > 1 {
            let tail_len = tail.len();
            let prefix_len = chunk
                .char_indices()
                .take_while(|&(i, _)| i < needle_len - 1)
                .last()
                .map(|(i, c)| i + c.len_utf8())
                .unwrap_or(0);
            if prefix_len > 0 {
                bridge.clear();
                bridge.push_str(&tail);
                bridge.push_str(&chunk[..prefix_len]);
                let mut pos = 0;
                while let Some(rel) = bridge[pos..].find(needle) {
                    let abs_in_bridge = pos + rel;
                    if abs_in_bridge < tail_len && abs_in_bridge + needle_len > tail_len {
                        let abs_byte = chunk_byte_offset - tail_len + abs_in_bridge;
                        let char_idx = rope.byte_to_char(abs_byte);
                        results.push((char_idx, char_idx + needle_chars));
                    }
                    pos = abs_in_bridge + 1;
                    while pos < bridge.len() && !bridge.is_char_boundary(pos) {
                        pos += 1;
                    }
                }
            }
        }

        // 2. Search directly inside the chunk slice (zero allocation!)
        let mut search_start = 0;
        while let Some(rel_byte) = chunk[search_start..].find(needle) {
            let abs_byte = chunk_byte_offset + search_start + rel_byte;
            let char_idx = rope.byte_to_char(abs_byte);
            results.push((char_idx, char_idx + needle_chars));
            search_start += rel_byte + needle_len;
        }

        // Keep up to `needle_len - 1` trailing bytes for boundary matching with next chunk
        tail.clear();
        if needle_len > 1 {
            let keep_from = chunk.len().saturating_sub(needle_len - 1);
            let mut valid = keep_from;
            while valid < chunk.len() && !chunk.is_char_boundary(valid) {
                valid += 1;
            }
            tail.push_str(&chunk[valid..]);
        }
        chunk_byte_offset += chunk.len();
    }
    results
}

/// Options controlling buffer search (`/` and `?`) behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchOptions {
    /// Ignore case when searching (Neovim `ignorecase`).
    pub ignore_case: bool,
    /// Override `ignore_case` when the pattern contains an uppercase character (Neovim `smartcase`).
    pub smart_case: bool,
    /// Interpret the pattern as a regular expression (when `false`, match literally).
    pub regex: bool,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            ignore_case: true,
            smart_case: true,
            regex: true,
        }
    }
}

/// Escapes all regular expression metacharacters in `s`.
pub fn escape_regex(s: &str) -> String {
    regex::escape(s)
}

fn is_plain_literal(pattern: &str) -> bool {
    !pattern.bytes().any(|b| {
        matches!(
            b,
            b'\\'
                | b'.'
                | b'+'
                | b'*'
                | b'?'
                | b'('
                | b')'
                | b'|'
                | b'['
                | b']'
                | b'{'
                | b'}'
                | b'^'
                | b'$'
        )
    })
}

/// Strips inline Vim `\c` / `\C` case flags, translates `\<`/`\>` word boundaries to `\b`
/// (when `opts.regex` is enabled), and resolves effective `case_insensitive`.
fn preprocess_search_pattern(raw: &str, opts: SearchOptions) -> (String, bool) {
    let mut out = String::with_capacity(raw.len());
    let mut explicit_ci: Option<bool> = None;
    let mut has_unescaped_upper = false;
    let mut chars = raw.chars().peekable();

    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(&next) = chars.peek() {
                match next {
                    'c' => {
                        chars.next();
                        explicit_ci = Some(true);
                        continue;
                    }
                    'C' => {
                        chars.next();
                        explicit_ci = Some(false);
                        continue;
                    }
                    '<' | '>' if opts.regex => {
                        chars.next();
                        out.push_str("\\b");
                        continue;
                    }
                    _ => {
                        chars.next();
                        out.push('\\');
                        out.push(next);
                        continue;
                    }
                }
            }
            out.push('\\');
        } else {
            if c.is_uppercase() {
                has_unescaped_upper = true;
            }
            out.push(c);
        }
    }

    let case_insensitive = match explicit_ci {
        Some(ci) => ci,
        None => opts.ignore_case && !(opts.smart_case && has_unescaped_upper),
    };

    (out, case_insensitive)
}

/// Searches `rope` for all non-overlapping matches of `pattern` according to `opts`.
///
/// Returns `(start_char, end_char)` ranges sorted by start position, or an error string
/// if `opts.regex` is enabled and `pattern` is not a valid regular expression.
pub fn search_rope(
    rope: &Rope,
    pattern: &str,
    opts: SearchOptions,
) -> Result<Vec<(usize, usize)>, String> {
    if pattern.is_empty() {
        return Ok(Vec::new());
    }

    let (processed, case_insensitive) = preprocess_search_pattern(pattern, opts);
    if processed.is_empty() {
        return Ok(Vec::new());
    }

    // Zero-allocation fast path for case-sensitive plain literal searches.
    if !case_insensitive && (!opts.regex || is_plain_literal(&processed)) {
        return Ok(find_all_occurrences(rope, &processed));
    }

    let effective = if opts.regex {
        processed
    } else {
        regex::escape(&processed)
    };

    let re = regex::RegexBuilder::new(&effective)
        .case_insensitive(case_insensitive)
        .multi_line(true)
        .build()
        .map_err(|e| e.to_string())?;

    let full_slice = rope.slice(..);
    let owned;
    let haystack: &str = match full_slice.as_str() {
        Some(s) => s,
        None => {
            owned = rope.to_string();
            &owned
        }
    };

    let mut results = Vec::new();
    for m in re.find_iter(haystack) {
        let start_char = rope.byte_to_char(m.start());
        let end_char = rope.byte_to_char(m.end());
        results.push((start_char, end_char));
    }
    Ok(results)
}

/// Searches for all occurrences of `pattern` strictly within the given half-open char `ranges`
/// of `rope`, returning `(start_char, end_char)` offsets relative to `rope`.
///
/// Only scans the requested slices (O(selection) rather than O(file)) and compiles any regex once.
pub fn search_rope_in_ranges(
    rope: &Rope,
    ranges: &[(usize, usize)],
    pattern: &str,
    opts: SearchOptions,
) -> Result<Vec<(usize, usize)>, String> {
    if pattern.is_empty() || ranges.is_empty() {
        return Ok(Vec::new());
    }

    let (processed, case_insensitive) = preprocess_search_pattern(pattern, opts);
    if processed.is_empty() {
        return Ok(Vec::new());
    }

    let len = rope.len_chars();
    let plain_literal = !case_insensitive && (!opts.regex || is_plain_literal(&processed));
    let re = if plain_literal {
        None
    } else {
        let effective = if opts.regex {
            processed.clone()
        } else {
            regex::escape(&processed)
        };
        Some(
            regex::RegexBuilder::new(&effective)
                .case_insensitive(case_insensitive)
                .multi_line(true)
                .build()
                .map_err(|e| e.to_string())?,
        )
    };

    let mut results = Vec::new();
    let needle_chars = processed.chars().count();
    for &(raw_start, raw_end) in ranges {
        let rs = raw_start.min(len);
        let re_end = raw_end.min(len);
        if rs > re_end {
            continue;
        }
        let slice = rope.slice(rs..re_end);
        let owned;
        let haystack: &str = match slice.as_str() {
            Some(s) => s,
            None => {
                owned = slice.to_string();
                &owned
            }
        };

        if let Some(ref re) = re {
            for m in re.find_iter(haystack) {
                let start_char = rs + slice.byte_to_char(m.start());
                let end_char = rs + slice.byte_to_char(m.end());
                results.push((start_char, end_char));
            }
        } else {
            let mut byte_off = 0usize;
            while let Some(rel) = haystack[byte_off..].find(&processed) {
                let abs_byte = byte_off + rel;
                let start_char = rs + slice.byte_to_char(abs_byte);
                results.push((start_char, start_char + needle_chars));
                byte_off = abs_byte + processed.len();
            }
        }
    }
    Ok(results)
}

/// Converts Vim-style `\1`..`\9` capture references in a replacement string into
/// Rust `regex` `$1`..`$9` syntax while preserving `\\` and `$` references.
fn normalize_substitute_replacement(rep: &str) -> String {
    let mut out = String::with_capacity(rep.len());
    let mut chars = rep.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.peek().copied() {
                Some(d @ '1'..='9') => {
                    chars.next();
                    out.push('$');
                    out.push(d);
                }
                Some('n') => {
                    chars.next();
                    out.push('\n');
                }
                Some('t') => {
                    chars.next();
                    out.push('\t');
                }
                Some('\\') => {
                    chars.next();
                    out.push('\\');
                }
                _ => out.push(ch),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn compile_substitute_regex(
    pattern: &str,
    opts: SearchOptions,
) -> Result<Option<regex::Regex>, String> {
    if pattern.is_empty() {
        return Ok(None);
    }

    let (processed, case_insensitive) = preprocess_search_pattern(pattern, opts);
    if processed.is_empty() {
        return Ok(None);
    }

    let effective = if opts.regex {
        processed
    } else {
        regex::escape(&processed)
    };

    regex::RegexBuilder::new(&effective)
        .case_insensitive(case_insensitive)
        .multi_line(true)
        .build()
        .map(Some)
        .map_err(|e| e.to_string())
}

/// Replaces all regex matches of `pattern` in `text` with `replacement`, returning
/// `(new_text, match_count)` or a regex error string.
pub fn substitute_regex(
    text: &str,
    pattern: &str,
    replacement: &str,
    opts: SearchOptions,
) -> Result<(String, usize), String> {
    let Some(re) = compile_substitute_regex(pattern, opts)? else {
        return Ok((text.to_string(), 0));
    };

    let count = re.find_iter(text).count();
    if count == 0 {
        return Ok((text.to_string(), 0));
    }
    let norm_rep = normalize_substitute_replacement(replacement);
    let replaced = re.replace_all(text, norm_rep.as_str()).into_owned();
    Ok((replaced, count))
}

/// Computes sorted, non-overlapping `(start_char, end_char, expanded_replacement)` preview
/// spans for `pattern` -> `replacement` across `text` (whose first character is at buffer
/// offset `base_char`), honoring the same regex options and backreference rules as
/// [`substitute_regex`].
pub fn substitute_preview_spans(
    text: &str,
    base_char: usize,
    pattern: &str,
    replacement: &str,
    opts: SearchOptions,
) -> Result<Vec<(usize, usize, String)>, String> {
    let Some(re) = compile_substitute_regex(pattern, opts)? else {
        return Ok(Vec::new());
    };

    let norm_rep = normalize_substitute_replacement(replacement);
    let mut out = Vec::new();
    let mut last_byte = 0usize;
    let mut last_char = base_char;

    for caps in re.captures_iter(text) {
        let Some(m) = caps.get(0) else {
            continue;
        };
        if m.start() > last_byte {
            last_char += text[last_byte..m.start()].chars().count();
            last_byte = m.start();
        }
        let start_char = last_char;
        if m.end() > last_byte {
            last_char += text[last_byte..m.end()].chars().count();
            last_byte = m.end();
        }
        let end_char = last_char;
        let mut expanded = String::new();
        caps.expand(&norm_rep, &mut expanded);
        out.push((start_char, end_char, expanded));
    }
    Ok(out)
}

/// Options for Vim-style `:sort[!] [i][n][u]`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SortOptions {
    pub reverse: bool,
    pub ignore_case: bool,
    pub numeric: bool,
    pub unique: bool,
}

/// Extracts the first signed decimal integer (`-?\d+`) from a line for `:sort n`.
fn extract_first_decimal(s: &str) -> Option<i128> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let neg = bytes[i] == b'-' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit();
        if neg || bytes[i].is_ascii_digit() {
            let start = i;
            if neg {
                i += 1;
            }
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if let Ok(val) = s[start..i].parse::<i128>() {
                return Some(val);
            }
        } else {
            i += 1;
        }
    }
    None
}

/// Sorts `lines` according to Vim `:sort[!] [i][n][u]` rules (stable sort).
pub fn sort_lines(lines: &[&str], opts: SortOptions) -> Vec<String> {
    struct Entry<'a> {
        raw: &'a str,
        folded: Option<String>,
        num: Option<i128>,
    }
    impl<'a> Entry<'a> {
        fn key_str(&self) -> &str {
            self.folded.as_deref().unwrap_or(self.raw)
        }
    }

    let mut entries: Vec<Entry<'_>> = lines
        .iter()
        .map(|&raw| Entry {
            raw,
            folded: opts.ignore_case.then(|| raw.to_lowercase()),
            num: if opts.numeric {
                extract_first_decimal(raw)
            } else {
                None
            },
        })
        .collect();

    entries.sort_by(|a, b| {
        let ord = if opts.numeric {
            match (a.num, b.num) {
                (Some(na), Some(nb)) => na.cmp(&nb),
                (None, Some(_)) => std::cmp::Ordering::Less,
                (Some(_), None) => std::cmp::Ordering::Greater,
                (None, None) => a.key_str().cmp(b.key_str()),
            }
        } else {
            a.key_str().cmp(b.key_str())
        };
        if opts.reverse { ord.reverse() } else { ord }
    });

    if opts.unique {
        let mut deduped: Vec<Entry<'_>> = Vec::with_capacity(entries.len());
        for entry in entries {
            let is_dup = deduped.last().is_some_and(|prev| {
                if opts.numeric {
                    match (prev.num, entry.num) {
                        (Some(na), Some(nb)) => na == nb,
                        (None, None) => prev.key_str() == entry.key_str(),
                        _ => false,
                    }
                } else {
                    prev.key_str() == entry.key_str()
                }
            });
            if !is_dup {
                deduped.push(entry);
            }
        }
        deduped.into_iter().map(|e| e.raw.to_string()).collect()
    } else {
        entries.into_iter().map(|e| e.raw.to_string()).collect()
    }
}

/// Case transformation operation for `u`/`gu` (lowercase), `U`/`gU` (uppercase),
/// and `~`/`g~` (toggle/switch case).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseOp {
    Lower,
    Upper,
    Toggle,
}

impl CaseOp {
    pub fn label(self) -> &'static str {
        match self {
            Self::Lower => "lowercase",
            Self::Upper => "uppercase",
            Self::Toggle => "toggle case",
        }
    }
}

/// Applies `op` (`Lower`, `Upper`, or `Toggle`) to `text`, using a fast ASCII path
/// and full Unicode case conversion for non-ASCII characters.
pub fn transform_case(text: &str, op: CaseOp) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_ascii() {
            let mapped = match op {
                CaseOp::Lower => ch.to_ascii_lowercase(),
                CaseOp::Upper => ch.to_ascii_uppercase(),
                CaseOp::Toggle => {
                    if ch.is_ascii_lowercase() {
                        ch.to_ascii_uppercase()
                    } else if ch.is_ascii_uppercase() {
                        ch.to_ascii_lowercase()
                    } else {
                        ch
                    }
                }
            };
            out.push(mapped);
        } else {
            match op {
                CaseOp::Lower => out.extend(ch.to_lowercase()),
                CaseOp::Upper => out.extend(ch.to_uppercase()),
                CaseOp::Toggle => {
                    if ch.is_lowercase() {
                        out.extend(ch.to_uppercase());
                    } else if ch.is_uppercase() {
                        out.extend(ch.to_lowercase());
                    } else {
                        out.push(ch);
                    }
                }
            }
        }
    }
    out
}

/// Options for `nvim-spider` subword motions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpiderOptions {
    pub skip_insignificant_punctuation: bool,
    pub consistent_operator_pending: bool,
    pub subword_movement: bool,
}

impl Default for SpiderOptions {
    fn default() -> Self {
        Self {
            skip_insignificant_punctuation: false,
            consistent_operator_pending: false,
            subword_movement: true,
        }
    }
}

/// Returns the exclusive end index of the alphanumeric subword starting at `start`.
/// Shared between `nvim-spider` subword motions and `is`/`as` subword text objects.
fn next_subword_end(chars: &[char], start: usize) -> usize {
    let n = chars.len();
    let ch = chars[start];
    let mut i = start;
    if ch.is_ascii_digit() {
        while i < n && chars[i].is_ascii_digit() {
            i += 1;
        }
    } else if ch.is_uppercase() {
        let mut upper_end = i;
        while upper_end < n && chars[upper_end].is_uppercase() {
            upper_end += 1;
        }
        let upper_len = upper_end - i;
        if upper_len == 1 {
            i = upper_end;
            while i < n && chars[i].is_lowercase() {
                i += 1;
            }
        } else if upper_end < n && chars[upper_end].is_lowercase() {
            i = upper_end - 1;
        } else {
            i = upper_end;
        }
    } else {
        while i < n && chars[i].is_alphabetic() && !chars[i].is_uppercase() {
            i += 1;
        }
    }
    i
}

/// Subword text object (`is` / `as`), matching `nvim-various-textobjs` `subword`:
/// selects camelCase / PascalCase / snake_case / kebab-case / ACRONYM / digit subwords.
/// For `inner == false` (`as`), includes a trailing `_`/`-` if present, or a leading `_`/`-`
/// when on the final segment of a snake_case or kebab-case identifier.
fn subword_text_object(rope: &Rope, pos: usize, inner: bool) -> Option<(usize, usize)> {
    let line_idx = rope.char_to_line(pos);
    let line_start = rope.line_to_char(line_idx);
    let col = pos.saturating_sub(line_start);

    let slice = rope.line(line_idx);
    let chars: Vec<char> = slice
        .chars()
        .take_while(|&c| c != '\n' && c != '\r')
        .collect();
    let n = chars.len();
    if n == 0 {
        return None;
    }

    let mut i = 0;
    let mut chosen: Option<(usize, usize)> = None;
    while i < n {
        if chars[i].is_alphanumeric() {
            let start = i;
            let end = next_subword_end(&chars, start);
            if col < end {
                chosen = Some((start, end));
                break;
            }
            i = end;
        } else {
            i += 1;
        }
    }

    let (mut start, mut end) = chosen?;
    if !inner {
        let is_sep = |c: char| c == '_' || c == '-';
        if end < n && is_sep(chars[end]) {
            end += 1;
        } else if start > 0 && is_sep(chars[start - 1]) {
            start -= 1;
        }
    }
    Some((line_start + start, line_start + end))
}

/// Tokenizes a single line (without trailing newline) into `(start_col, end_col)` inclusive-exclusive
/// char offsets according to `nvim-spider` rules, reusing `chars` and `tokens` buffers to avoid allocations.
fn spider_line_tokens_into(
    line: &str,
    opts: SpiderOptions,
    chars: &mut Vec<char>,
    tokens: &mut Vec<(usize, usize)>,
) {
    chars.clear();
    chars.extend(line.chars());
    tokens.clear();
    let n = chars.len();
    let mut i = 0;

    while i < n {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if ch.is_alphanumeric() || (!opts.subword_movement && ch == '_') {
            let start = i;
            if opts.subword_movement {
                i = next_subword_end(chars, start);
            } else {
                while i < n && (chars[i].is_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
            }
            tokens.push((start, i));
        } else {
            let start = i;
            if opts.subword_movement && ch == '_' {
                while i < n && chars[i] == '_' {
                    i += 1;
                }
                if !opts.skip_insignificant_punctuation {
                    let prev_ws = start == 0 || chars[start - 1].is_whitespace();
                    let next_ws = i >= n || chars[i].is_whitespace();
                    if prev_ws && next_ws {
                        tokens.push((start, i));
                    }
                }
            } else {
                while i < n
                    && !chars[i].is_whitespace()
                    && !chars[i].is_alphanumeric()
                    && !(opts.subword_movement && chars[i] == '_')
                {
                    i += 1;
                }
                if !opts.skip_insignificant_punctuation {
                    tokens.push((start, i));
                } else {
                    let prev_ws = start == 0 || chars[start - 1].is_whitespace();
                    let next_ws = i >= n || chars[i].is_whitespace();
                    if prev_ws && next_ws {
                        tokens.push((start, i));
                    }
                }
            }
        }
    }
}

fn spider_line_tokens_from_rope(
    rope: &Rope,
    line_idx: usize,
    opts: SpiderOptions,
    chars: &mut Vec<char>,
    tokens: &mut Vec<(usize, usize)>,
) {
    let slice = rope.line(line_idx);
    if let Some(s) = slice.as_str() {
        let trimmed = s.trim_end_matches(['\n', '\r']);
        spider_line_tokens_into(trimmed, opts, chars, tokens);
    } else {
        let owned = slice.to_string();
        let trimmed = owned.trim_end_matches(['\n', '\r']);
        spider_line_tokens_into(trimmed, opts, chars, tokens);
    }
}

/// `nvim-spider` `w` motion: start of next subword/token (caches tokenized line across steps).
pub fn spider_move_w(rope: &Rope, mut pos: usize, count: usize, opts: SpiderOptions) -> usize {
    let total_lines = effective_line_count(rope);
    if rope.len_chars() == 0 || count == 0 {
        return pos;
    }
    let mut chars = Vec::with_capacity(128);
    let mut tokens = Vec::with_capacity(32);
    let mut cached_line: Option<usize> = None;
    let mut cur_line = rope.char_to_line(pos.min(rope.len_chars()));
    let mut line_start = rope.line_to_char(cur_line);

    for _ in 0..count {
        if cached_line != Some(cur_line) {
            spider_line_tokens_from_rope(rope, cur_line, opts, &mut chars, &mut tokens);
            cached_line = Some(cur_line);
        }
        let cur_col = pos.saturating_sub(line_start);
        // Binary search since `tokens` is strictly sorted by start col
        let idx = tokens.partition_point(|&(s, _)| s <= cur_col);
        if idx < tokens.len() {
            pos = line_start + tokens[idx].0;
            continue;
        }
        let mut moved = false;
        for next_line in (cur_line + 1)..total_lines {
            spider_line_tokens_from_rope(rope, next_line, opts, &mut chars, &mut tokens);
            cached_line = Some(next_line);
            if let Some(&(s, _)) = tokens.first() {
                cur_line = next_line;
                line_start = rope.line_to_char(next_line);
                pos = line_start + s;
                moved = true;
                break;
            }
        }
        if !moved {
            pos = line_last_char(rope, total_lines.saturating_sub(1), false);
            break;
        }
    }
    pos
}

/// `nvim-spider` `e` motion: end of current/next subword/token.
pub fn spider_move_e(rope: &Rope, mut pos: usize, count: usize, opts: SpiderOptions) -> usize {
    let total_lines = effective_line_count(rope);
    if rope.len_chars() == 0 || count == 0 {
        return pos;
    }
    let mut chars = Vec::with_capacity(128);
    let mut tokens = Vec::with_capacity(32);
    let mut cached_line: Option<usize> = None;
    let mut cur_line = rope.char_to_line(pos.min(rope.len_chars()));
    let mut line_start = rope.line_to_char(cur_line);

    for _ in 0..count {
        if cached_line != Some(cur_line) {
            spider_line_tokens_from_rope(rope, cur_line, opts, &mut chars, &mut tokens);
            cached_line = Some(cur_line);
        }
        let cur_col = pos.saturating_sub(line_start);
        let idx = tokens.partition_point(|&(_, e)| e <= cur_col + 1);
        if idx < tokens.len() {
            pos = line_start + tokens[idx].1 - 1;
            continue;
        }
        let mut moved = false;
        for next_line in (cur_line + 1)..total_lines {
            spider_line_tokens_from_rope(rope, next_line, opts, &mut chars, &mut tokens);
            cached_line = Some(next_line);
            if let Some(&(_, e)) = tokens.first() {
                cur_line = next_line;
                line_start = rope.line_to_char(next_line);
                pos = line_start + e - 1;
                moved = true;
                break;
            }
        }
        if !moved {
            pos = line_last_char(rope, total_lines.saturating_sub(1), false);
            break;
        }
    }
    pos
}

/// `nvim-spider` `b` motion: start of previous subword/token.
pub fn spider_move_b(rope: &Rope, mut pos: usize, count: usize, opts: SpiderOptions) -> usize {
    if rope.len_chars() == 0 || count == 0 {
        return pos;
    }
    let mut chars = Vec::with_capacity(128);
    let mut tokens = Vec::with_capacity(32);
    let mut cached_line: Option<usize> = None;
    let mut cur_line = rope.char_to_line(pos.min(rope.len_chars()));
    let mut line_start = rope.line_to_char(cur_line);

    for _ in 0..count {
        if cached_line != Some(cur_line) {
            spider_line_tokens_from_rope(rope, cur_line, opts, &mut chars, &mut tokens);
            cached_line = Some(cur_line);
        }
        let cur_col = pos.saturating_sub(line_start);
        let idx = tokens.partition_point(|&(s, _)| s < cur_col);
        if idx > 0 {
            pos = line_start + tokens[idx - 1].0;
            continue;
        }
        let mut moved = false;
        for prev_line in (0..cur_line).rev() {
            spider_line_tokens_from_rope(rope, prev_line, opts, &mut chars, &mut tokens);
            cached_line = Some(prev_line);
            if let Some(&(s, _)) = tokens.last() {
                cur_line = prev_line;
                line_start = rope.line_to_char(prev_line);
                pos = line_start + s;
                moved = true;
                break;
            }
        }
        if !moved {
            pos = 0;
            break;
        }
    }
    pos
}

/// `nvim-spider` `ge` motion: end of previous subword/token.
pub fn spider_move_ge(rope: &Rope, mut pos: usize, count: usize, opts: SpiderOptions) -> usize {
    if rope.len_chars() == 0 || count == 0 {
        return pos;
    }
    let mut chars = Vec::with_capacity(128);
    let mut tokens = Vec::with_capacity(32);
    let mut cached_line: Option<usize> = None;
    let mut cur_line = rope.char_to_line(pos.min(rope.len_chars()));
    let mut line_start = rope.line_to_char(cur_line);

    for _ in 0..count {
        if cached_line != Some(cur_line) {
            spider_line_tokens_from_rope(rope, cur_line, opts, &mut chars, &mut tokens);
            cached_line = Some(cur_line);
        }
        let cur_col = pos.saturating_sub(line_start);
        let idx = tokens.partition_point(|&(_, e)| e > 0 && e - 1 < cur_col);
        if idx > 0 {
            pos = line_start + tokens[idx - 1].1 - 1;
            continue;
        }
        let mut moved = false;
        for prev_line in (0..cur_line).rev() {
            spider_line_tokens_from_rope(rope, prev_line, opts, &mut chars, &mut tokens);
            cached_line = Some(prev_line);
            if let Some(&(_, e)) = tokens.last() {
                cur_line = prev_line;
                line_start = rope.line_to_char(prev_line);
                pos = line_start + e - 1;
                moved = true;
                break;
            }
        }
        if !moved {
            pos = 0;
            break;
        }
    }
    pos
}

/// `nvim-spider` operator-pending `w` range end (respecting `consistent_operator_pending` and `cw` vs `dw`).
pub fn spider_operator_w_end(
    rope: &Rope,
    pos: usize,
    count: usize,
    is_change: bool,
    opts: SpiderOptions,
) -> usize {
    let len = rope.len_chars();
    if len == 0 || pos >= len {
        return len;
    }
    if !opts.consistent_operator_pending && is_change {
        return (spider_move_e(rope, pos, count, opts) + 1).min(len);
    }
    let cur_line = rope.char_to_line(pos);
    let eol = line_last_char(rope, cur_line, true);
    let target = spider_move_w(rope, pos, count, opts);
    if target > eol && cur_line == rope.char_to_line(pos) {
        eol
    } else {
        target
    }
}

/// Finds all camelCase / snake_case / word start positions on `line` (used by `hop.nvim` `hint_camel_case`).
pub fn camel_case_positions(line: &str) -> Vec<usize> {
    let opts = SpiderOptions {
        skip_insignificant_punctuation: true,
        consistent_operator_pending: false,
        subword_movement: true,
    };
    let mut chars = Vec::with_capacity(line.len());
    let mut tokens = Vec::with_capacity(32);
    spider_line_tokens_into(line, opts, &mut chars, &mut tokens);
    tokens.into_iter().map(|(s, _)| s).collect()
}

fn line_indent_width(rope: &Rope, line: usize, tab_size: usize) -> Option<usize> {
    let slice = rope.line(line);
    let mut cols = 0usize;
    let mut has_non_ws = false;
    for ch in slice.chars() {
        match ch {
            ' ' => cols += 1,
            '\t' => cols += tab_size.max(1),
            '\n' | '\r' => break,
            _ => {
                has_non_ws = true;
                break;
            }
        }
    }
    has_non_ws.then_some(cols)
}

fn markdown_heading_level(rope: &Rope, line: usize) -> Option<usize> {
    let s = rope.line(line).to_string();
    let trimmed = s.trim_start();
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) {
        let rest = &trimmed[hashes..];
        if rest.is_empty()
            || rest.starts_with(' ')
            || rest.starts_with('\t')
            || rest.starts_with('\n')
            || rest.starts_with('\r')
        {
            return Some(hashes);
        }
    }
    None
}

fn is_closing_delim_line(rope: &Rope, line: usize) -> bool {
    let s = rope.line(line).to_string();
    let t = s.trim();
    t.starts_with('}')
        || t.starts_with(']')
        || t.starts_with(')')
        || t == "end"
        || t == "fi"
        || t == "done"
}

/// Computes an inclusive `(start_line, end_line)` fold range around `line`.
/// - For Markdown (`is_markdown = true`): folds the enclosing ATX heading section (`#`..`######`),
///   or falls back to indentation/paragraph folding when outside headings.
/// - For code/text (`is_markdown = false`): folds based on indentation level (`foldmethod = 'indent'`),
///   including an immediately following closing delimiter line at the header's indent level.
pub fn compute_fold_range(
    rope: &Rope,
    line: usize,
    is_markdown: bool,
    tab_size: usize,
) -> Option<(usize, usize)> {
    let total = effective_line_count(rope);
    if total < 2 || line >= total {
        return None;
    }

    if is_markdown {
        // 1. Enclosing Markdown heading at or above `line`
        let mut h_line = None;
        let mut h_level = 0usize;
        for l in (0..=line).rev() {
            if let Some(lvl) = markdown_heading_level(rope, l) {
                h_line = Some(l);
                h_level = lvl;
                break;
            }
        }
        if let Some(start) = h_line {
            let mut end = total - 1;
            for l in (start + 1)..total {
                if let Some(lvl) = markdown_heading_level(rope, l)
                    && lvl <= h_level
                {
                    end = l - 1;
                    break;
                }
            }
            while end > start && line_indent_width(rope, end, tab_size).is_none() {
                end -= 1;
            }
            if end > start {
                return Some((start, end));
            }
        }

        // 2. Fallback: contiguous non-empty paragraph around `line`
        if line_indent_width(rope, line, tab_size).is_some() {
            let mut start = line;
            while start > 0 && line_indent_width(rope, start - 1, tab_size).is_some() {
                start -= 1;
            }
            let mut end = line;
            while end + 1 < total && line_indent_width(rope, end + 1, tab_size).is_some() {
                end += 1;
            }
            if end > start {
                return Some((start, end));
            }
        }
        return None;
    }

    // Indentation-based fold:
    // If the next non-blank line is strictly more indented than `line`, `line` is the fold header.
    let cur_indent = line_indent_width(rope, line, tab_size);
    let mut header = line;
    let mut base_indent = cur_indent.unwrap_or(0);

    let next_indent = ((line + 1)..total).find_map(|l| line_indent_width(rope, l, tab_size));
    let starts_child_block = cur_indent.is_some() && next_indent.is_some_and(|ni| ni > base_indent);

    if !starts_child_block {
        // Walk upward to find the nearest enclosing line with strictly smaller indent (the header),
        // or the start of the current indented block if cur_indent > 0.
        let target_indent = match cur_indent {
            Some(i) if i > 0 => i,
            _ => return None,
        };
        let mut found_header = None;
        for l in (0..line).rev() {
            if let Some(ind) = line_indent_width(rope, l, tab_size)
                && ind < target_indent
            {
                found_header = Some((l, ind));
                break;
            }
        }
        if let Some((hl, hi)) = found_header {
            header = hl;
            base_indent = hi;
        } else {
            // No parent with smaller indent: fold contiguous block at >= target_indent
            let mut start = line;
            while start > 0 {
                match line_indent_width(rope, start - 1, tab_size) {
                    Some(i) if i >= target_indent => start -= 1,
                    None => {
                        if start >= 2
                            && line_indent_width(rope, start - 2, tab_size)
                                .is_some_and(|i| i >= target_indent)
                        {
                            start -= 1;
                        } else {
                            break;
                        }
                    }
                    _ => break,
                }
            }
            let mut end = line;
            while end + 1 < total {
                match line_indent_width(rope, end + 1, tab_size) {
                    Some(i) if i >= target_indent => end += 1,
                    None => end += 1,
                    _ => break,
                }
            }
            while end > start && line_indent_width(rope, end, tab_size).is_none() {
                end -= 1;
            }
            return (end > start).then_some((start, end));
        }
    }

    // Expand downward from `header` while lines are blank or have indent > `base_indent`.
    let mut end = header;
    let mut l = header + 1;
    while l < total {
        match line_indent_width(rope, l, tab_size) {
            None => {
                end = l;
                l += 1;
            }
            Some(ind) if ind > base_indent => {
                end = l;
                l += 1;
            }
            Some(ind) if ind == base_indent && is_closing_delim_line(rope, l) => {
                end = l;
                break;
            }
            _ => break,
        }
    }
    while end > header && line_indent_width(rope, end, tab_size).is_none() {
        end -= 1;
    }
    (end > header).then_some((header, end))
}

/// Computes all non-overlapping top-level folds in the buffer (for `zM`).
pub fn compute_top_level_folds(
    rope: &Rope,
    is_markdown: bool,
    tab_size: usize,
) -> Vec<(usize, usize)> {
    let total = effective_line_count(rope);
    let mut out = Vec::new();
    let mut l = 0usize;
    while l < total {
        if let Some((s, e)) = compute_fold_range(rope, l, is_markdown, tab_size)
            && s == l
            && e > s
        {
            out.push((s, e));
            l = e + 1;
        } else {
            l += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_and_text_object_motions() {
        let rope = Rope::from_str("fn foo(bar: \"hello world\") {}");
        assert_eq!(move_word_forward(&rope, 0, 1, false), 3); // "foo"
        assert_eq!(move_word_end(&rope, 3, 1, false), 5); // end of "foo"
        assert_eq!(move_word_backward(&rope, 7, 1, false), 6); // "("

        // Inner quotes ci"
        let (s, e) = text_object_range(&rope, 15, true, '"').unwrap();
        assert_eq!(rope.slice(s..e).to_string(), "hello world");

        // Inner parens ci(
        let (s, e) = text_object_range(&rope, 15, true, '(').unwrap();
        assert_eq!(rope.slice(s..e).to_string(), "bar: \"hello world\"");

        // Match bracket %
        assert_eq!(match_bracket(&rope, 6), Some(25));
        assert_eq!(match_bracket(&rope, 25), Some(6));
    }

    #[test]
    fn spider_subword_motions() {
        let rope = Rope::from_str("let myCamelCase = HTTPServer::foo_bar(123);");
        let opts = SpiderOptions::default(); // subword=true, skip_insig_punct=false

        // w: "let" -> "my" -> "Camel" -> "Case" -> "=" -> "HTTP" -> "Server" -> "::" -> "foo" -> "bar" -> "(" -> "123"
        let p1 = spider_move_w(&rope, 0, 1, opts);
        assert_eq!(&rope.slice(p1..p1 + 2).to_string(), "my");
        let p2 = spider_move_w(&rope, p1, 1, opts);
        assert_eq!(&rope.slice(p2..p2 + 5).to_string(), "Camel");
        let p3 = spider_move_w(&rope, p2, 1, opts);
        assert_eq!(&rope.slice(p3..p3 + 4).to_string(), "Case");
        let p4 = spider_move_w(&rope, p3, 1, opts);
        assert_eq!(&rope.slice(p4..p4 + 1).to_string(), "=");
        let p5 = spider_move_w(&rope, p4, 1, opts);
        assert_eq!(&rope.slice(p5..p5 + 4).to_string(), "HTTP");
        let p6 = spider_move_w(&rope, p5, 1, opts);
        assert_eq!(&rope.slice(p6..p6 + 6).to_string(), "Server");
        let p7 = spider_move_w(&rope, p6, 1, opts);
        assert_eq!(&rope.slice(p7..p7 + 2).to_string(), "::");
        let p8 = spider_move_w(&rope, p7, 1, opts);
        assert_eq!(&rope.slice(p8..p8 + 3).to_string(), "foo");
        let p9 = spider_move_w(&rope, p8, 1, opts);
        assert_eq!(&rope.slice(p9..p9 + 3).to_string(), "bar");

        // b: "bar" -> "foo"
        assert_eq!(spider_move_b(&rope, p9, 1, opts), p8);
        // e: end of "my" is 'y' (p1 + 1), then end of "Camel" is 'l' (p2 + 4)
        assert_eq!(spider_move_e(&rope, p1, 1, opts), p1 + 1);
        assert_eq!(spider_move_e(&rope, p1 + 1, 1, opts), p2 + 4);
        // ge: from "Case" back to end of "Camel"
        assert_eq!(spider_move_ge(&rope, p3, 1, opts), p2 + 4);

        // With skip_insignificant_punctuation = true, "::" is skipped!
        let skip_opts = SpiderOptions {
            skip_insignificant_punctuation: true,
            ..opts
        };
        assert_eq!(spider_move_w(&rope, p6, 1, skip_opts), p8);
    }

    #[test]
    fn word_boundary_wrapping_and_visual_navigation() {
        let rope = Rope::from_str("hello world foo\nsupercalifragilistic\n");
        // Line 0 ("hello world foo", len 15) at width 10 wraps at index 6 ("hello " | "world foo")
        assert_eq!(wrap_line_row_starts(rope.line(0), 10), vec![6]);
        // Line 1 ("supercalifragilistic", len 20) has no spaces -> hard wrap at 10
        assert_eq!(wrap_line_row_starts(rope.line(1), 10), vec![10]);

        // Visual navigation from col 2 ('l' in "hello") down -> col 2 of row 1 ('r' in "world" = char 8)
        let mut sticky = None;
        let p1 = move_down_wrapped(&rope, 2, 1, &mut sticky, 10, false);
        assert_eq!(p1, 8);
        assert_eq!(rope.char(p1), 'r');

        // Down again -> line 1, col 2 ('p' in "supercalif")
        let p2 = move_down_wrapped(&rope, p1, 1, &mut sticky, 10, false);
        assert_eq!(rope.char(p2), 'p');

        // Up -> back to char 8 ('r' in "world")
        let p3 = move_up_wrapped(&rope, p2, 1, &mut sticky, 10, false);
        assert_eq!(p3, 8);

        // Up -> back to char 2 ('l' in "hello")
        let p4 = move_up_wrapped(&rope, p3, 1, &mut sticky, 10, false);
        assert_eq!(p4, 2);
    }

    #[test]
    fn wide_char_wrapping_and_visual_row_helpers() {
        // 6 wide emojis (12 display cols) on width 10 -> wraps after 5th emoji (char index 5)
        // Line 1: 9 ASCII + 1 wide emoji (11 display cols) on width 10 -> emoji wraps to row 1 (index 9)
        // Line 2: short ASCII
        let rope = Rope::from_str("🔥🔥🔥🔥🔥🔥\n123456789🔥\nend\n");
        assert_eq!(wrap_line_row_starts(rope.line(0), 10), vec![5]);
        assert_eq!(wrap_line_row_starts(rope.line(1), 10), vec![9]);
        assert_eq!(wrap_line_row_starts(rope.line(2), 10), Vec::<usize>::new());

        // `visual_rows_between`: line 0 has 2 rows, line 1 has 2 rows, line 2 has 1 row (5 total)
        assert_eq!(visual_rows_between(&rope, 0, 0, 2, 0, 10, 10), 4);
        assert_eq!(visual_rows_between(&rope, 0, 1, 1, 1, 10, 10), 2);
        assert_eq!(visual_rows_between(&rope, 0, 0, 2, 0, 10, 2), 4); // short-circuits once > limit

        // `step_visual_back` walks cleanly across wrapped sub-rows and clamps at (0, 0)
        assert_eq!(step_visual_back(&rope, 2, 0, 1, 10), (1, 1));
        assert_eq!(step_visual_back(&rope, 2, 0, 2, 10), (1, 0));
        assert_eq!(step_visual_back(&rope, 2, 0, 3, 10), (0, 1));
        assert_eq!(step_visual_back(&rope, 2, 0, 4, 10), (0, 0));
        assert_eq!(step_visual_back(&rope, 2, 0, 99, 10), (0, 0));

        // `wrapped_cursor_row` includes Insert-mode EOL extra row when last row fills wrap_width
        let full_wide = Rope::from_str("🔥🔥🔥🔥🔥\n"); // 10 display cols == width 10
        let b = wrap_line_row_starts(full_wide.line(0), 10);
        assert!(b.is_empty());
        assert_eq!(wrapped_cursor_row(full_wide.line(0), 4, &b, 10), 0);
        assert_eq!(wrapped_cursor_row(full_wide.line(0), 5, &b, 10), 1);

        // `wrap_width = 1` with wide chars must still terminate cleanly
        assert_eq!(wrap_line_row_starts(rope.line(0), 1), vec![1, 2, 3, 4, 5]);
    }

    #[test]
    fn search_rope_case_insensitive_and_smartcase() {
        let rope = Rope::from_str("Hello world\nhello WORLD\nHELLO foo\n");
        let opts = SearchOptions {
            ignore_case: true,
            smart_case: true,
            regex: true,
        };

        // Lowercase pattern -> case-insensitive (matches all 3)
        let m = search_rope(&rope, "hello", opts).unwrap();
        assert_eq!(m.len(), 3);
        assert_eq!(&rope.slice(m[0].0..m[0].1).to_string(), "Hello");
        assert_eq!(&rope.slice(m[1].0..m[1].1).to_string(), "hello");
        assert_eq!(&rope.slice(m[2].0..m[2].1).to_string(), "HELLO");

        // Pattern with uppercase -> smartcase makes it case-sensitive
        let m = search_rope(&rope, "Hello", opts).unwrap();
        assert_eq!(m.len(), 1);
        assert_eq!(&rope.slice(m[0].0..m[0].1).to_string(), "Hello");

        // Inline \c forces case-insensitive even with uppercase letters
        let m = search_rope(&rope, r"Hello\c", opts).unwrap();
        assert_eq!(m.len(), 3);

        // Inline \C forces case-sensitive even with all lowercase letters
        let m = search_rope(&rope, r"\Chello", opts).unwrap();
        assert_eq!(m.len(), 1);
        assert_eq!(m[0], (12, 17));

        // ignore_case = false -> case-sensitive
        let cs_opts = SearchOptions {
            ignore_case: false,
            smart_case: true,
            regex: true,
        };
        let m = search_rope(&rope, "hello", cs_opts).unwrap();
        assert_eq!(m.len(), 1);
        assert_eq!(m[0], (12, 17));

        // ignore_case = true, smart_case = false -> always case-insensitive
        let ci_opts = SearchOptions {
            ignore_case: true,
            smart_case: false,
            regex: true,
        };
        let m = search_rope(&rope, "HELLO", ci_opts).unwrap();
        assert_eq!(m.len(), 3);
    }

    #[test]
    fn search_rope_regex_features_and_errors() {
        let rope = Rope::from_str("fn alpha_1() {}\nfn Beta_22() {}\nlet bar = 42;\nfoo_bar\n");
        let opts = SearchOptions::default();

        // Regex anchors (^, $), quantifiers (\d+), alternation
        let m = search_rope(&rope, r"^fn\s+[a-z]+_\d+", opts).unwrap();
        assert_eq!(m.len(), 2);
        assert_eq!(&rope.slice(m[0].0..m[0].1).to_string(), "fn alpha_1");
        assert_eq!(&rope.slice(m[1].0..m[1].1).to_string(), "fn Beta_22");

        // Vim word boundary \< and \>
        let m = search_rope(&rope, r"\<bar\>", opts).unwrap();
        assert_eq!(m.len(), 1);
        assert_eq!(&rope.slice(m[0].0..m[0].1).to_string(), "bar");

        // Escaped uppercase regex class (\S, \D, \W) must NOT trigger smartcase
        let m = search_rope(&rope, r"beta_\S+", opts).unwrap();
        assert_eq!(m.len(), 1);
        assert_eq!(&rope.slice(m[0].0..m[0].1).to_string(), "Beta_22()");

        // Invalid regex returns Err
        assert!(search_rope(&rope, r"[unclosed", opts).is_err());

        // Literal mode escapes regex metacharacters
        let lit_opts = SearchOptions {
            ignore_case: true,
            smart_case: true,
            regex: false,
        };
        let m = search_rope(&rope, "()", lit_opts).unwrap();
        assert_eq!(m.len(), 2);
    }

    #[test]
    fn word_backward_in_line_respects_line_boundary() {
        // Indented empty line inside braces: removes only the spaces on that line
        let rope = Rope::from_str("foo {\n    \n}\n");
        let line1_end = rope.line_to_char(1) + 4; // after 4 spaces
        let line1_start = rope.line_to_char(1);
        assert_eq!(word_backward_in_line(&rope, line1_end), line1_start);
        // At column 0 of line 1: removes only the preceding newline
        assert_eq!(word_backward_in_line(&rope, line1_start), line1_start - 1);

        // Word and trailing spaces on same line stop before leading indentation
        let rope2 = Rope::from_str("foo {\n    bar   \n}\n");
        let pos_after_spaces = rope2.line_to_char(1) + 10;
        assert_eq!(
            word_backward_in_line(&rope2, pos_after_spaces),
            rope2.line_to_char(1) + 4
        );

        // Single-char word at EOF without trailing newline
        let rope3 = Rope::from_str("foo a");
        assert_eq!(word_backward_in_line(&rope3, 5), 4);

        // Punctuation vs word boundary
        let rope4 = Rope::from_str("foo.bar");
        assert_eq!(word_backward_in_line(&rope4, 7), 4);
        assert_eq!(word_backward_in_line(&rope4, 4), 3);
        assert_eq!(word_backward_in_line(&rope4, 3), 0);
    }

    #[test]
    fn subword_text_object_inner_and_around() {
        let slice = |s: &str, pos: usize, inner: bool| -> Option<String> {
            let r = Rope::from_str(s);
            let (a, b) = text_object_range(&r, pos, inner, 's')?;
            Some(r.slice(a..b).to_string())
        };

        // camelCase & PascalCase
        assert_eq!(slice("camelCaseWord", 1, true).as_deref(), Some("camel"));
        assert_eq!(slice("camelCaseWord", 5, true).as_deref(), Some("Case"));
        assert_eq!(slice("camelCaseWord", 10, true).as_deref(), Some("Word"));
        assert_eq!(slice("camelCaseWord", 5, false).as_deref(), Some("Case"));

        // Acronyms
        assert_eq!(slice("XMLHttpRequest", 0, true).as_deref(), Some("XML"));
        assert_eq!(slice("XMLHttpRequest", 3, true).as_deref(), Some("Http"));
        assert_eq!(slice("XMLHttpRequest", 8, true).as_deref(), Some("Request"));

        // snake_case: `as` takes trailing `_`, or leading `_` on final segment
        assert_eq!(slice("snake_case_name", 2, true).as_deref(), Some("snake"));
        assert_eq!(
            slice("snake_case_name", 2, false).as_deref(),
            Some("snake_")
        );
        assert_eq!(slice("snake_case_name", 7, true).as_deref(), Some("case"));
        assert_eq!(slice("snake_case_name", 7, false).as_deref(), Some("case_"));
        assert_eq!(slice("snake_case_name", 12, true).as_deref(), Some("name"));
        assert_eq!(
            slice("snake_case_name", 12, false).as_deref(),
            Some("_name")
        );

        // kebab-case: `as` takes trailing `-`, or leading `-` on final segment
        assert_eq!(slice("kebab-case-id", 1, true).as_deref(), Some("kebab"));
        assert_eq!(slice("kebab-case-id", 1, false).as_deref(), Some("kebab-"));
        assert_eq!(slice("kebab-case-id", 11, true).as_deref(), Some("id"));
        assert_eq!(slice("kebab-case-id", 11, false).as_deref(), Some("-id"));

        // Digits & single-char subwords
        assert_eq!(slice("foo123_bar", 4, true).as_deref(), Some("123"));
        assert_eq!(slice("foo123_bar", 4, false).as_deref(), Some("123_"));
        assert_eq!(slice("xSide", 0, true).as_deref(), Some("x"));

        // Cursor on separator or leading whitespace jumps to upcoming subword
        assert_eq!(slice("snake_case", 5, true).as_deref(), Some("case"));
        assert_eq!(slice("snake_case", 5, false).as_deref(), Some("_case"));
        assert_eq!(slice("   my_var", 0, true).as_deref(), Some("my"));
        assert_eq!(slice("   my_var", 0, false).as_deref(), Some("my_"));

        // Empty / no subwords on line
        assert_eq!(slice("   ---  ", 1, true), None);
    }

    #[test]
    fn substitute_regex_handles_patterns_captures_and_case_options() {
        let opts = SearchOptions::default();
        let (out, count) =
            substitute_regex("foo1 bar foo22", r"foo(\d+)", r"baz_\1", opts).unwrap();
        assert_eq!(out, "baz_1 bar baz_22");
        assert_eq!(count, 2);

        let ci_opts = SearchOptions {
            ignore_case: true,
            smart_case: false,
            regex: true,
        };
        let (out_ci, count_ci) = substitute_regex("Foo foo FOO", "foo", "x", ci_opts).unwrap();
        assert_eq!(out_ci, "x x x");
        assert_eq!(count_ci, 3);

        assert!(substitute_regex("abc", "[unclosed", "x", opts).is_err());
    }

    #[test]
    fn search_rope_in_ranges_scopes_matches_and_handles_regex_utf8_and_zero_width() {
        let rope = Rope::from_str("foo1 café foo2\nfoo3 bar foo4\n");
        let opts = SearchOptions::default();

        // Only search the second line ("foo3 bar foo4")
        let line1_start = rope.line_to_char(1);
        let line1_end = line_last_char(&rope, 1, true);
        let matches =
            search_rope_in_ranges(&rope, &[(line1_start, line1_end)], r"foo\d", opts).unwrap();
        let texts: Vec<String> = matches
            .iter()
            .map(|&(s, e)| rope.slice(s..e).to_string())
            .collect();
        assert_eq!(texts, vec!["foo3", "foo4"]);

        // Multi-range literal fast path with UTF-8 prefix
        let line0_end = line_last_char(&rope, 0, true);
        let lit = search_rope_in_ranges(
            &rope,
            &[(0, line0_end), (line1_start, line1_end)],
            "foo",
            opts,
        )
        .unwrap();
        assert_eq!(lit.len(), 4);
        assert_eq!(rope.slice(lit[1].0..lit[1].1).to_string(), "foo");

        // Zero-width `^` matches start of each line in range
        let anchors = search_rope_in_ranges(&rope, &[(0, line1_end)], "^", opts).unwrap();
        assert_eq!(anchors, vec![(0, 0), (line1_start, line1_start)]);

        // Invalid regex returns Err
        assert!(search_rope_in_ranges(&rope, &[(0, line0_end)], "[bad", opts).is_err());
    }

    #[test]
    fn transform_case_handles_ascii_unicode_and_punctuation() {
        assert_eq!(
            transform_case("Hello, World! 123", CaseOp::Lower),
            "hello, world! 123"
        );
        assert_eq!(
            transform_case("Hello, World! 123", CaseOp::Upper),
            "HELLO, WORLD! 123"
        );
        assert_eq!(
            transform_case("Hello, World! 123", CaseOp::Toggle),
            "hELLO, wORLD! 123"
        );

        // Unicode (Latin accented, Cyrillic, German ß -> SS)
        assert_eq!(
            transform_case("Café Привет ß", CaseOp::Upper),
            "CAFÉ ПРИВЕТ SS"
        );
        assert_eq!(transform_case("CAFÉ ПРИВЕТ", CaseOp::Lower), "café привет");
        assert_eq!(transform_case("Café Привет", CaseOp::Toggle), "cAFÉ пРИВЕТ");
    }

    #[test]
    fn sort_lines_supports_basic_reverse_ignore_case_numeric_and_unique() {
        let basic = ["banana", "apple", "cherry"];
        assert_eq!(
            sort_lines(&basic, SortOptions::default()),
            vec!["apple", "banana", "cherry"]
        );
        assert_eq!(
            sort_lines(
                &basic,
                SortOptions {
                    reverse: true,
                    ..Default::default()
                }
            ),
            vec!["cherry", "banana", "apple"]
        );

        // Ignore case + unique keeps first representative in sorted order
        let mixed = ["b", "A", "a", "B"];
        assert_eq!(
            sort_lines(
                &mixed,
                SortOptions {
                    ignore_case: true,
                    unique: true,
                    ..Default::default()
                }
            ),
            vec!["A", "b"]
        );

        // Numeric handles negatives, embedded digits, hyphenated words, and non-numeric lines
        let nums = ["item 10", "item -2", "no-num", "item 2", "foo-bar 5"];
        assert_eq!(
            sort_lines(
                &nums,
                SortOptions {
                    numeric: true,
                    ..Default::default()
                }
            ),
            vec!["no-num", "item -2", "item 2", "foo-bar 5", "item 10"]
        );

        // Numeric + reverse + unique
        let num_dups = ["a 2", "b 10", "c 2", "d -1"];
        assert_eq!(
            sort_lines(
                &num_dups,
                SortOptions {
                    reverse: true,
                    numeric: true,
                    unique: true,
                    ..Default::default()
                }
            ),
            vec!["b 10", "a 2", "d -1"]
        );
    }

    #[test]
    fn compute_fold_range_supports_indentation_and_markdown_headings() {
        let code = Rope::from_str(
            "fn main() {\n    let a = 1;\n    if a > 0 {\n        println!(\"hi\");\n    }\n}\n\nfn other() {\n    let b = 2;\n}\n",
        );
        // Header line `fn main() {` folds through matching `}` (0..=5)
        assert_eq!(compute_fold_range(&code, 0, false, 4), Some((0, 5)));
        // Inside inner `if` body folds the inner block (2..=4)
        assert_eq!(compute_fold_range(&code, 3, false, 4), Some((2, 4)));
        // Top-level folds (`zM`) finds both functions
        assert_eq!(
            compute_top_level_folds(&code, false, 4),
            vec![(0, 5), (7, 9)]
        );

        let md = Rope::from_str(
            "# Title\nIntro line\n\n## Sub\nSub line 1\nSub line 2\n\n# Second\nBody\n",
        );
        // H1 folds until next H1 (0..=5, trimming trailing blank line 6)
        assert_eq!(compute_fold_range(&md, 0, true, 2), Some((0, 5)));
        // Cursor inside H2 folds only H2 section (3..=5)
        assert_eq!(compute_fold_range(&md, 4, true, 2), Some((3, 5)));
        // Second H1 folds (7..=8)
        assert_eq!(compute_fold_range(&md, 7, true, 2), Some((7, 8)));
    }

    #[test]
    fn substitute_preview_spans_expands_backreferences_and_handles_edge_cases() {
        let text = "foo1 bar foo2\nFOO3 baz\n";
        let spans = substitute_preview_spans(
            text,
            10,
            r"foo(\d+)",
            r"qux_\1",
            SearchOptions {
                ignore_case: true,
                smart_case: false,
                regex: true,
            },
        )
        .unwrap();
        assert_eq!(
            spans,
            vec![
                (10, 14, "qux_1".to_string()),
                (19, 23, "qux_2".to_string()),
                (24, 28, "qux_3".to_string()),
            ]
        );

        // Zero-width start-of-line insertion
        let zw =
            substitute_preview_spans("a\nb\n", 0, "^", "> ", SearchOptions::default()).unwrap();
        assert_eq!(
            zw,
            vec![
                (0, 0, "> ".to_string()),
                (2, 2, "> ".to_string()),
                (4, 4, "> ".to_string()),
            ]
        );

        // Empty replacement previews deletion
        let del =
            substitute_preview_spans("ab cd ab", 0, "ab", "", SearchOptions::default()).unwrap();
        assert_eq!(del, vec![(0, 2, String::new()), (6, 8, String::new())]);
    }

    #[test]
    fn giant_single_line_uses_o1_virtual_wrap_layout_and_navigation() {
        let len = VIRTUAL_WRAP_LINE_THRESHOLD + 20_000;
        let line: String = (0..len).map(|i| (b'a' + (i % 26) as u8) as char).collect();
        let rope = Rope::from_str(&line);

        let layout = LineWrapLayout::for_line(rope.line(0), 100);
        assert!(layout.is_virtual());
        assert_eq!(layout.row_count(), len.div_ceil(100));
        assert_eq!(layout.row_start(0), 0);
        assert_eq!(layout.row_start(50), 5_000);
        assert_eq!(layout.row_end(50), 5_100);
        assert_eq!(layout.break_at(0), Some(100));
        assert_eq!(layout.break_at(49), Some(5_000));
        assert_eq!(layout.row_for_col(rope.line(0), 5_042, 100, false), 50);

        // `move_down_wrapped` and `move_up_wrapped` jump exact virtual rows in O(1)
        let mut sticky = None;
        let p1 = move_down_wrapped(&rope, 42, 50, &mut sticky, 100, false);
        assert_eq!(p1, 5_042);
        assert_eq!(sticky, Some(42));
        let p2 = move_up_wrapped(&rope, p1, 20, &mut sticky, 100, false);
        assert_eq!(p2, 3_042);

        // `step_visual_back` and `visual_rows_between` work accurately on giant lines
        assert_eq!(step_visual_back(&rope, 0, 50, 12, 100), (0, 38));
        assert_eq!(visual_rows_between(&rope, 0, 38, 0, 50, 100, 100), 12);
    }
}
