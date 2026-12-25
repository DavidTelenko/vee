use std::io::Write;

use anyhow::Result;
use crossterm::{
    cursor, queue,
    style::{Attribute, SetAttribute, SetBackgroundColor, SetForegroundColor, SetUnderlineColor},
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

    /// Writes changed cells to `out`, opening a DEC 2026 synchronized update (`?2026h`)
    /// and hiding the hardware cursor on the first diff. Caller is responsible for closing
    /// `?2026l` and calling `out.flush()` when `true` is returned.
    fn write_diff_cells<W: Write>(&mut self, out: &mut W) -> Result<bool> {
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
                    if let Some(uc) = cell.style.undercurl_color {
                        queue!(
                            out,
                            SetAttribute(Attribute::Undercurled),
                            SetUnderlineColor(uc)
                        )?;
                    } else if cell.style.underline {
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
        Ok(any_changed)
    }

    /// Flushes only changed cells to `out` and swaps buffers.
    /// Elides redundant `MoveTo` escapes for contiguous runs on the same row,
    /// wraps non-empty updates in DEC synchronized output (`?2026h`/`?2026l`),
    /// and returns `true` if any cell changed.
    pub fn flush<W: Write>(&mut self, out: &mut W) -> Result<bool> {
        let any_changed = self.write_diff_cells(out)?;
        if any_changed {
            out.write_all(b"\x1b[?2026l")?;
            out.flush()?;
        }
        Ok(any_changed)
    }

    /// Flushes changed cells together with hardware cursor shape, position, and visibility
    /// inside a single DEC 2026 synchronized update (`?2026h`..`?2026l`) and a single `flush()`.
    /// Prevents intermediate cursor-hidden frames on terminals like `foot`.
    /// Returns `true` if any output was written.
    pub fn flush_with_cursor<W: Write>(
        &mut self,
        out: &mut W,
        cursor_pos: Option<(u16, u16)>,
        cursor_shape: Option<cursor::SetCursorStyle>,
        update_cursor_pos: bool,
    ) -> Result<bool> {
        self.flush_with_cursor_and_graphics(
            out,
            cursor_pos,
            cursor_shape,
            update_cursor_pos,
            true,
            |_, _| Ok(false),
        )
    }

    /// Like [`Self::flush_with_cursor`], also running `render_graphics(buf, cells_changed)`
    /// after cell diffs and before restoring the hardware cursor.
    ///
    /// When `sync_graphics` is `true` (direct terminals like Ghostty/Kitty), cell diffs,
    /// graphics, and cursor restoration are wrapped in a single DEC 2026 sync frame.
    /// When `sync_graphics` is `false` (e.g. inside `tmux`), cell diffs close `?2026l`
    /// BEFORE graphics passthrough sequences are emitted so `tmux` commits cleared cells
    /// before forwarding DCS passthrough to the outer terminal.
    pub fn flush_with_cursor_and_graphics<W, F>(
        &mut self,
        out: &mut W,
        cursor_pos: Option<(u16, u16)>,
        cursor_shape: Option<cursor::SetCursorStyle>,
        update_cursor_pos: bool,
        sync_graphics: bool,
        render_graphics: F,
    ) -> Result<bool>
    where
        W: Write,
        F: FnOnce(&mut Vec<u8>, bool) -> Result<bool>,
    {
        let any_changed = self.write_diff_cells(out)?;
        let mut gfx_buf = Vec::new();
        let gfx_changed = render_graphics(&mut gfx_buf, any_changed)?;
        if !any_changed && !gfx_changed && cursor_shape.is_none() && !update_cursor_pos {
            return Ok(false);
        }
        if sync_graphics {
            if !any_changed {
                out.write_all(b"\x1b[?2026h")?;
            }
            if gfx_changed && !gfx_buf.is_empty() {
                out.write_all(&gfx_buf)?;
            }
            if let Some(shape) = cursor_shape {
                queue!(out, shape)?;
            }
            if any_changed || gfx_changed || update_cursor_pos {
                if let Some((cx, cy)) = cursor_pos {
                    queue!(out, cursor::MoveTo(cx, cy), cursor::Show)?;
                } else if !any_changed {
                    queue!(out, cursor::Hide)?;
                }
            }
            out.write_all(b"\x1b[?2026l")?;
        } else {
            // Commit buffered cell updates first so multiplexers (tmux) flush text cells
            // before emitting DCS passthrough graphics sequences.
            if any_changed {
                out.write_all(b"\x1b[?2026l")?;
            }
            if gfx_changed && !gfx_buf.is_empty() {
                out.write_all(&gfx_buf)?;
            }
            if let Some(shape) = cursor_shape {
                queue!(out, shape)?;
            }
            if any_changed || gfx_changed || update_cursor_pos {
                if let Some((cx, cy)) = cursor_pos {
                    queue!(out, cursor::MoveTo(cx, cy), cursor::Show)?;
                } else {
                    queue!(out, cursor::Hide)?;
                }
            }
        }
        out.flush()?;
        Ok(true)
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

    #[test]
    fn flush_with_cursor_wraps_cells_and_cursor_in_single_sync_frame() {
        let mut s = Surface::new(10, 2);
        let st = Style::default();
        s.clear(st);
        s.put_str(0, 0, "hello", st, 10);

        // Frame 1: cell diff + cursor shape + cursor position inside a single DEC 2026 frame
        let mut out1 = Vec::new();
        assert!(
            s.flush_with_cursor(
                &mut out1,
                Some((3, 0)),
                Some(cursor::SetCursorStyle::SteadyBlock),
                true,
            )
            .unwrap()
        );
        let ansi1 = String::from_utf8_lossy(&out1);
        assert!(ansi1.starts_with("\x1b[?2026h"), "got: {ansi1:?}");
        assert!(ansi1.ends_with("\x1b[?2026l"), "got: {ansi1:?}");
        assert_eq!(
            ansi1.matches("\x1b[?2026h").count(),
            1,
            "single sync start: {ansi1:?}"
        );
        assert_eq!(
            ansi1.matches("\x1b[?2026l").count(),
            1,
            "single sync end: {ansi1:?}"
        );
        let shape_idx = ansi1.find("\x1b[2 q").expect("SteadyBlock DECSCUSR");
        let move_idx = ansi1.rfind("\x1b[1;4H").expect("MoveTo(3, 0)");
        let show_idx = ansi1.rfind("\x1b[?25h").expect("cursor::Show");
        let sync_end = ansi1.rfind("\x1b[?2026l").unwrap();
        assert!(
            shape_idx < move_idx && move_idx < show_idx && show_idx < sync_end,
            "cursor shape, MoveTo, and Show must be ordered before ?2026l: {ansi1:?}"
        );

        // Frame 2: idle frame writes zero bytes
        let mut out2 = Vec::new();
        assert!(
            !s.flush_with_cursor(&mut out2, Some((3, 0)), None, false)
                .unwrap()
        );
        assert!(out2.is_empty());

        // Frame 3: cursor-only move without cell diff
        let mut out3 = Vec::new();
        assert!(
            s.flush_with_cursor(&mut out3, Some((5, 0)), None, true)
                .unwrap()
        );
        let ansi3 = String::from_utf8_lossy(&out3);
        assert!(ansi3.starts_with("\x1b[?2026h"), "got: {ansi3:?}");
        assert!(ansi3.contains("\x1b[1;6H\x1b[?25h"), "got: {ansi3:?}");
        assert!(ansi3.ends_with("\x1b[?2026l"), "got: {ansi3:?}");

        // Frame 4: hide cursor without cell diff
        let mut out4 = Vec::new();
        assert!(s.flush_with_cursor(&mut out4, None, None, true).unwrap());
        let ansi4 = String::from_utf8_lossy(&out4);
        assert!(ansi4.contains("\x1b[?25l"), "got: {ansi4:?}");
        assert!(!ansi4.contains("\x1b[?25h"), "got: {ansi4:?}");
    }

    #[test]
    fn undercurl_emits_curly_underline_and_underline_color_sgr() {
        let mut s = Surface::new(10, 1);
        let red = crossterm::style::Color::Rgb {
            r: 251,
            g: 73,
            b: 52,
        };
        s.set(0, 0, 'x', Style::default().undercurl(red));
        let mut out = Vec::new();
        assert!(s.flush(&mut out).unwrap());
        let ansi = String::from_utf8_lossy(&out);
        assert!(
            ansi.contains("\x1b[4:3m"),
            "expected SGR 4:3 undercurl: {ansi:?}"
        );
        assert!(
            ansi.contains("\x1b[58;2;251;73;52m"),
            "expected SGR 58 underline color: {ansi:?}"
        );
    }

    #[test]
    fn flush_with_cursor_and_graphics_wraps_graphics_before_cursor_restore() {
        let mut s = Surface::new(10, 2);
        let st = Style::default();
        s.clear(st);
        let mut out1 = Vec::new();
        assert!(s.flush(&mut out1).unwrap());

        // Graphics-only update on an unchanged cell grid still wraps in DEC 2026 and restores cursor.
        let mut out2 = Vec::new();
        assert!(
            s.flush_with_cursor_and_graphics(
                &mut out2,
                Some((4, 1)),
                None,
                false,
                true,
                |buf, changed| {
                    assert!(!changed);
                    buf.extend_from_slice(b"\x1b_Ga=p,i=100,p=1,c=5,r=2,C=1,q=2\x1b\\");
                    Ok(true)
                }
            )
            .unwrap()
        );
        let ansi = String::from_utf8_lossy(&out2);
        assert!(ansi.starts_with("\x1b[?2026h"), "got: {ansi:?}");
        assert!(ansi.ends_with("\x1b[?2026l"), "got: {ansi:?}");
        let gfx_idx = ansi.find("\x1b_Ga=p").expect("graphics APC");
        let cur_idx = ansi.rfind("\x1b[2;5H\x1b[?25h").expect("cursor restore");
        assert!(
            gfx_idx < cur_idx,
            "graphics must precede cursor restore: {ansi:?}"
        );

        // Unsynced mode (tmux): cell diff closes ?2026l BEFORE passthrough graphics are emitted.
        s.put_str(0, 0, "abc", st, 10);
        let mut out3 = Vec::new();
        assert!(
            s.flush_with_cursor_and_graphics(
                &mut out3,
                Some((2, 0)),
                None,
                true,
                false,
                |buf, changed| {
                    assert!(changed);
                    buf.extend_from_slice(b"\x1bPtmux;\x1b\x1b_Ga=p,i=100,p=1\x1b\x1b\\\x1b\\");
                    Ok(true)
                }
            )
            .unwrap()
        );
        let ansi3 = String::from_utf8_lossy(&out3);
        let sync_end = ansi3.find("\x1b[?2026l").expect("cell sync end");
        let tmux_gfx = ansi3.find("\x1bPtmux;").expect("tmux graphics");
        let cur3 = ansi3.rfind("\x1b[1;3H\x1b[?25h").expect("cursor restore");
        assert!(
            sync_end < tmux_gfx && tmux_gfx < cur3,
            "expected ?2026l before tmux passthrough and cursor restore last: {ansi3:?}"
        );
    }
}
