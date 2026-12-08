use std::io::Write;

use anyhow::Result;
use crossterm::{
    cursor, queue,
    style::{Attribute, SetAttribute, SetBackgroundColor, SetForegroundColor},
};
use unicode_width::UnicodeWidthChar;

use crate::theme::Style;

/// Box border character set for floating overlays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BorderStyle {
    #[default]
    Rounded,
    Plain,
    Double,
    None,
}

impl BorderStyle {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "plain" | "single" => Self::Plain,
            "double" => Self::Double,
            "none" => Self::None,
            _ => Self::Rounded,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub style: Style,
}

impl Default for Cell {
    fn default() -> Self {
        Self {
            ch: ' ',
            style: Style::default(),
        }
    }
}

/// Double-buffered terminal cell grid for flicker-free diffed rendering.
#[derive(Debug, Clone)]
pub struct Surface {
    pub width: u16,
    pub height: u16,
    current: Vec<Cell>,
    previous: Vec<Cell>,
}

impl Surface {
    pub fn new(width: u16, height: u16) -> Self {
        let len = (width as usize) * (height as usize);
        Self {
            width,
            height,
            current: vec![Cell::default(); len],
            previous: vec![
                Cell {
                    ch: '\0',
                    style: Style::default(),
                };
                len
            ],
        }
    }

    pub fn resize(&mut self, width: u16, height: u16) {
        if self.width == width && self.height == height {
            return;
        }
        *self = Self::new(width, height);
    }

    pub fn clear(&mut self, style: Style) {
        let blank = Cell { ch: ' ', style };
        for cell in &mut self.current {
            *cell = blank;
        }
    }

    pub fn set(&mut self, x: u16, y: u16, ch: char, style: Style) {
        if x < self.width && y < self.height {
            let w = self.width as usize;
            let idx = (y as usize) * w + (x as usize);
            // `'\0'` is reserved as the internal right-half continuation sentinel for 2-column glyphs.
            // Any other control character (e.g. `\r`, `\x1b`, `\x7f`) must never be written raw.
            let safe_ch = if ch != '\0' && ch.is_control() {
                ' '
            } else {
                ch
            };
            if safe_ch != '\0' {
                // Overwriting the right half of a 2-col glyph: clear its orphaned left half.
                if self.current[idx].ch == '\0' && x > 0 {
                    self.current[idx - 1].ch = ' ';
                }
                // Overwriting the left half of a 2-col glyph: clear its orphaned continuation cell.
                if (x as usize) + 1 < w && self.current[idx + 1].ch == '\0' {
                    self.current[idx + 1].ch = ' ';
                }
            }
            self.current[idx] = Cell { ch: safe_ch, style };
        }
    }

    pub fn put_str(&mut self, x: u16, y: u16, text: &str, style: Style, max_x: u16) -> u16 {
        let limit = max_x.min(self.width);
        let mut col = x;
        for ch in text.chars() {
            if col >= limit {
                break;
            }
            if ch == '\n' || ch == '\r' {
                break;
            }
            let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
            if cw == 0 {
                continue;
            }
            if cw == 2 {
                if col + 1 >= limit {
                    break;
                }
                self.set(col, y, ch, style);
                self.set(col + 1, y, '\0', style);
                col += 2;
            } else {
                self.set(col, y, ch, style);
                col += 1;
            }
        }
        col
    }

    pub fn draw_box(
        &mut self,
        x: u16,
        y: u16,
        w: u16,
        h: u16,
        title: &str,
        bg_style: Style,
        border_style: Style,
    ) {
        self.draw_box_styled(
            x,
            y,
            w,
            h,
            title,
            bg_style,
            border_style,
            border_style.bold(),
            BorderStyle::Rounded,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_box_styled(
        &mut self,
        x: u16,
        y: u16,
        w: u16,
        h: u16,
        title: &str,
        bg_style: Style,
        border_style: Style,
        title_style: Style,
        kind: BorderStyle,
    ) {
        if w < 2 || h < 2 {
            return;
        }
        for row in y..y + h {
            for col in x..x + w {
                self.set(col, row, ' ', bg_style);
            }
        }
        let Some((tl, tr, bl, br, hz, vt)) = (match kind {
            BorderStyle::Rounded => Some(('╭', '╮', '╰', '╯', '─', '│')),
            BorderStyle::Plain => Some(('┌', '┐', '└', '┘', '─', '│')),
            BorderStyle::Double => Some(('╔', '╗', '╚', '╝', '═', '║')),
            BorderStyle::None => None,
        }) else {
            if !title.is_empty() && w > 2 {
                let title_str = format!(" {title} ");
                self.put_str(x + 1, y, &title_str, title_style, x + w - 1);
            }
            return;
        };
        self.set(x, y, tl, border_style);
        self.set(x + w - 1, y, tr, border_style);
        self.set(x, y + h - 1, bl, border_style);
        self.set(x + w - 1, y + h - 1, br, border_style);
        for col in (x + 1)..(x + w - 1) {
            self.set(col, y, hz, border_style);
            self.set(col, y + h - 1, hz, border_style);
        }
        for row in (y + 1)..(y + h - 1) {
            self.set(x, row, vt, border_style);
            self.set(x + w - 1, row, vt, border_style);
        }
        if !title.is_empty() && w > 4 {
            let title_str = format!(" {title} ");
            self.put_str(x + 2, y, &title_str, title_style, x + w - 2);
        }
    }

    /// Flushes only changed cells to `out` and swaps buffers.
    /// Elides redundant `MoveTo` escapes for contiguous runs on the same row,
    /// wraps non-empty updates in DEC synchronized output (`?2026h`/`?2026l`),
    /// and returns `true` if any cell changed.
    pub fn flush<W: Write>(&mut self, out: &mut W) -> Result<bool> {
        let mut last_style: Option<Style> = None;
        let mut last_pos: Option<(u16, u16)> = None;
        let mut any_changed = false;
        let w = self.width as usize;

        for y in 0..self.height {
            let row_off = (y as usize) * w;
            for x in 0..self.width {
                let idx = row_off + (x as usize);
                let cell = self.current[idx];
                let prev = self.previous[idx];
                if cell == prev {
                    continue;
                }
                if !any_changed {
                    // Begin Synchronized Update (DEC 2026) + hide cursor during diff flush
                    out.write_all(b"\x1b[?2026h")?;
                    queue!(out, cursor::Hide)?;
                    any_changed = true;
                }
                // If a previously non-ASCII glyph (e.g. Nerd Font icon or wide Unicode char)
                // changed, invalidate the adjacent right cell so terminals that rendered it
                // across 2 columns cannot leave residual characters behind.
                if !prev.ch.is_ascii() && prev.ch != '\0' && (x as usize) + 1 < w {
                    let next_idx = idx + 1;
                    if self.current[next_idx] == self.previous[next_idx] {
                        self.previous[next_idx].ch = '\0';
                    }
                }
                if cell.ch == '\0' {
                    // Continuation cell of a 2-column wide character (e.g. emoji/CJK).
                    // Never assume cursor position across a continuation sentinel.
                    self.previous[idx] = cell;
                    last_pos = None;
                    continue;
                }
                let need_move = match last_pos {
                    Some((lx, ly)) => ly != y || lx + 1 != x,
                    None => true,
                };
                if need_move {
                    queue!(out, cursor::MoveTo(x, y))?;
                }
                if last_style != Some(cell.style) {
                    queue!(
                        out,
                        SetAttribute(Attribute::Reset),
                        SetForegroundColor(cell.style.fg),
                        SetBackgroundColor(cell.style.bg)
                    )?;
                    if cell.style.bold {
                        queue!(out, SetAttribute(Attribute::Bold))?;
                    }
                    if cell.style.italic {
                        queue!(out, SetAttribute(Attribute::Italic))?;
                    }
                    if cell.style.underline {
                        queue!(out, SetAttribute(Attribute::Underlined))?;
                    }
                    if cell.style.reverse {
                        queue!(out, SetAttribute(Attribute::Reverse))?;
                    }
                    last_style = Some(cell.style);
                }
                write!(out, "{}", cell.ch)?;
                self.previous[idx] = cell;
                // Only elide MoveTo on the next column after printable ASCII not in the
                // rightmost column; non-ASCII glyphs (Nerd Font / wide / ambiguous / combining)
                // and the rightmost column (pending-wrap state) always force an explicit MoveTo.
                if cell.ch.is_ascii() && !cell.ch.is_ascii_control() && x + 1 < self.width {
                    last_pos = Some((x, y));
                } else {
                    last_pos = None;
                }
            }
        }
        if any_changed {
            out.write_all(b"\x1b[?2026l")?;
            out.flush()?;
        }
        Ok(any_changed)
    }

    pub fn cell_at(&self, x: u16, y: u16) -> Option<Cell> {
        if x < self.width && y < self.height {
            Some(self.current[(y as usize) * (self.width as usize) + (x as usize)])
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flush_emits_explicit_moveto_after_non_ascii_so_trailing_chars_never_linger() {
        let mut s = Surface::new(20, 1);
        let st = Style::default();

        // Frame 1: Buffer A line ending with `;` at col 9
        s.clear(st);
        s.put_str(0, 0, "let x = 1;", st, 20);
        let mut out1 = Vec::new();
        assert!(s.flush(&mut out1).unwrap());

        // Frame 2: Buffer B has a non-ASCII Nerd Font / symbol glyph at col 0, followed by shorter text
        // clearing col 9 (`;`) back to `' '`. Even if a terminal rendered col 0 as 2 cells wide,
        // `flush` MUST emit an explicit `MoveTo` (CSI 1;2H) after the non-ASCII glyph so col 9 is
        // overwritten at the exact right column and `;` never lingers.
        s.clear(st);
        s.put_str(0, 0, "➜ ok", st, 20);
        let mut out2 = Vec::new();
        assert!(s.flush(&mut out2).unwrap());
        let ansi = String::from_utf8_lossy(&out2);
        // After writing `➜` at (0, 0), next cell (1, 0) MUST have an explicit CUP `\x1b[1;2H`
        assert!(
            ansi.contains("\x1b[1;2H"),
            "expected explicit MoveTo after non-ASCII glyph, got: {ansi:?}"
        );
    }

    #[test]
    fn changing_non_ascii_cell_invalidates_right_neighbor_and_sanitizes_controls() {
        let mut s = Surface::new(10, 1);
        let st = Style::default();

        // Frame 1: non-ASCII icon at col 0, space at col 1
        s.clear(st);
        s.set(0, 0, '\u{e702}', st);
        let mut out1 = Vec::new();
        s.flush(&mut out1).unwrap();

        // Frame 2: clear col 0 to space; col 1 is still space, but must be re-emitted
        s.clear(st);
        let mut out2 = Vec::new();
        s.flush(&mut out2).unwrap();
        let ansi = String::from_utf8_lossy(&out2);
        assert!(
            ansi.contains("\x1b[1;1H") && ansi.contains("  "),
            "expected both col 0 and neighbor col 1 to be redrawn, got: {ansi:?}"
        );

        // Control characters are sanitized to space
        s.set(3, 0, '\r', st);
        assert_eq!(s.cell_at(3, 0).unwrap().ch, ' ');

        // Wide character in put_str sets continuation sentinel and cleans up on half-overwrite
        s.clear(st);
        let next_col = s.put_str(0, 0, "🔥a", st, 10);
        assert_eq!(next_col, 3);
        assert_eq!(s.cell_at(0, 0).unwrap().ch, '🔥');
        assert_eq!(s.cell_at(1, 0).unwrap().ch, '\0');
        assert_eq!(s.cell_at(2, 0).unwrap().ch, 'a');
        // Overwriting right half (col 1) clears orphaned left half (col 0)
        s.set(1, 0, 'x', st);
        assert_eq!(s.cell_at(0, 0).unwrap().ch, ' ');
        assert_eq!(s.cell_at(1, 0).unwrap().ch, 'x');
    }
}
