use std::io::Write;

use anyhow::Result;
use crossterm::{
    cursor, queue,
    style::{Attribute, SetAttribute, SetBackgroundColor, SetForegroundColor},
};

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
            let idx = (y as usize) * (self.width as usize) + (x as usize);
            self.current[idx] = Cell { ch, style };
        }
    }

    pub fn put_str(&mut self, x: u16, y: u16, text: &str, style: Style, max_x: u16) -> u16 {
        let mut col = x;
        for ch in text.chars() {
            if col >= max_x || col >= self.width {
                break;
            }
            if ch == '\n' || ch == '\r' {
                break;
            }
            self.set(col, y, ch, style);
            col += 1;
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
                if cell == self.previous[idx] {
                    continue;
                }
                if !any_changed {
                    // Begin Synchronized Update (DEC 2026) + hide cursor during diff flush
                    out.write_all(b"\x1b[?2026h")?;
                    queue!(out, cursor::Hide)?;
                    any_changed = true;
                }
                if cell.ch == '\0' {
                    // Continuation cell of a 2-column wide character (e.g. emoji)
                    self.previous[idx] = cell;
                    last_pos = Some((x, y));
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
                last_pos = Some((x, y));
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
