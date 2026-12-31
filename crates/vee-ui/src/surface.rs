use std::io::Write;

use anyhow::Result;
use crossterm::{cursor, style::Color};
use unicode_width::UnicodeWidthChar;

use crate::theme::Style;

#[inline]
fn push_u8_ascii(buf: &mut Vec<u8>, n: u8) {
    if n >= 100 {
        buf.push(b'0' + (n / 100));
        buf.push(b'0' + ((n / 10) % 10));
        buf.push(b'0' + (n % 10));
    } else if n >= 10 {
        buf.push(b'0' + (n / 10));
        buf.push(b'0' + (n % 10));
    } else {
        buf.push(b'0' + n);
    }
}

#[inline]
fn push_u16_ascii(buf: &mut Vec<u8>, mut n: u16) {
    if n < 10 {
        buf.push(b'0' + n as u8);
        return;
    }
    let mut digits = [0u8; 5];
    let mut len = 0usize;
    while n > 0 {
        digits[len] = b'0' + (n % 10) as u8;
        n /= 10;
        len += 1;
    }
    for i in (0..len).rev() {
        buf.push(digits[i]);
    }
}

#[inline]
fn push_char_utf8(buf: &mut Vec<u8>, ch: char) {
    if ch.is_ascii() {
        buf.push(ch as u8);
    } else {
        let mut tmp = [0u8; 4];
        buf.extend_from_slice(ch.encode_utf8(&mut tmp).as_bytes());
    }
}

#[inline]
fn push_move_to(buf: &mut Vec<u8>, x: u16, y: u16) {
    buf.extend_from_slice(b"\x1b[");
    push_u16_ascii(buf, y.saturating_add(1));
    buf.push(b';');
    push_u16_ascii(buf, x.saturating_add(1));
    buf.push(b'H');
}

#[inline]
fn push_cursor_style(buf: &mut Vec<u8>, shape: cursor::SetCursorStyle) {
    let seq: &[u8] = match shape {
        cursor::SetCursorStyle::DefaultUserShape => b"\x1b[0 q",
        cursor::SetCursorStyle::BlinkingBlock => b"\x1b[1 q",
        cursor::SetCursorStyle::SteadyBlock => b"\x1b[2 q",
        cursor::SetCursorStyle::BlinkingUnderScore => b"\x1b[3 q",
        cursor::SetCursorStyle::SteadyUnderScore => b"\x1b[4 q",
        cursor::SetCursorStyle::BlinkingBar => b"\x1b[5 q",
        cursor::SetCursorStyle::SteadyBar => b"\x1b[6 q",
    };
    buf.extend_from_slice(seq);
}

#[inline]
fn push_sgr_color(buf: &mut Vec<u8>, color: Color, fg: bool) {
    match color {
        Color::Reset => buf.extend_from_slice(if fg { b"39" } else { b"49" }),
        Color::Black => buf.extend_from_slice(if fg { b"30" } else { b"40" }),
        Color::DarkRed => buf.extend_from_slice(if fg { b"31" } else { b"41" }),
        Color::DarkGreen => buf.extend_from_slice(if fg { b"32" } else { b"42" }),
        Color::DarkYellow => buf.extend_from_slice(if fg { b"33" } else { b"43" }),
        Color::DarkBlue => buf.extend_from_slice(if fg { b"34" } else { b"44" }),
        Color::DarkMagenta => buf.extend_from_slice(if fg { b"35" } else { b"45" }),
        Color::DarkCyan => buf.extend_from_slice(if fg { b"36" } else { b"46" }),
        Color::Grey => buf.extend_from_slice(if fg { b"37" } else { b"47" }),
        Color::DarkGrey => buf.extend_from_slice(if fg { b"90" } else { b"100" }),
        Color::Red => buf.extend_from_slice(if fg { b"91" } else { b"101" }),
        Color::Green => buf.extend_from_slice(if fg { b"92" } else { b"102" }),
        Color::Yellow => buf.extend_from_slice(if fg { b"93" } else { b"103" }),
        Color::Blue => buf.extend_from_slice(if fg { b"94" } else { b"104" }),
        Color::Magenta => buf.extend_from_slice(if fg { b"95" } else { b"105" }),
        Color::Cyan => buf.extend_from_slice(if fg { b"96" } else { b"106" }),
        Color::White => buf.extend_from_slice(if fg { b"97" } else { b"107" }),
        Color::AnsiValue(n) => {
            buf.extend_from_slice(if fg { b"38;5;" } else { b"48;5;" });
            push_u8_ascii(buf, n);
        }
        Color::Rgb { r, g, b } => {
            buf.extend_from_slice(if fg { b"38;2;" } else { b"48;2;" });
            push_u8_ascii(buf, r);
            buf.push(b';');
            push_u8_ascii(buf, g);
            buf.push(b';');
            push_u8_ascii(buf, b);
        }
    }
}

#[inline]
fn push_underline_color(buf: &mut Vec<u8>, color: Color) {
    match color {
        Color::Reset => buf.extend_from_slice(b"\x1b[59m"),
        Color::AnsiValue(n) => {
            buf.extend_from_slice(b"\x1b[58;5;");
            push_u8_ascii(buf, n);
            buf.push(b'm');
        }
        Color::Rgb { r, g, b } => {
            buf.extend_from_slice(b"\x1b[58;2;");
            push_u8_ascii(buf, r);
            buf.push(b';');
            push_u8_ascii(buf, g);
            buf.push(b';');
            push_u8_ascii(buf, b);
            buf.push(b'm');
        }
        named => {
            let ansi_idx = match named {
                Color::Black => 0,
                Color::DarkRed => 1,
                Color::DarkGreen => 2,
                Color::DarkYellow => 3,
                Color::DarkBlue => 4,
                Color::DarkMagenta => 5,
                Color::DarkCyan => 6,
                Color::Grey => 7,
                Color::DarkGrey => 8,
                Color::Red => 9,
                Color::Green => 10,
                Color::Yellow => 11,
                Color::Blue => 12,
                Color::Magenta => 13,
                Color::Cyan => 14,
                Color::White => 15,
                _ => return,
            };
            buf.extend_from_slice(b"\x1b[58;5;");
            push_u8_ascii(buf, ansi_idx);
            buf.push(b'm');
        }
    }
}

/// Kitty Graphics Protocol Unicode Placeholder character (`U+10EEEE`).
pub const KITTY_PLACEHOLDER_CHAR: char = '\u{10EEEE}';

/// Official Kitty Graphics Protocol combining diacritics encoding 0-based row and column
/// indices (0..297) for Unicode placeholder cells (`U+10EEEE`).
#[rustfmt::skip]
pub const KITTY_DIACRITICS: [char; 297] = [
    '\u{0305}', '\u{030D}', '\u{030E}', '\u{0310}', '\u{0312}', '\u{033D}', '\u{033E}', '\u{033F}',
    '\u{0346}', '\u{034A}', '\u{034B}', '\u{034C}', '\u{0350}', '\u{0351}', '\u{0352}', '\u{0357}',
    '\u{035B}', '\u{0363}', '\u{0364}', '\u{0365}', '\u{0366}', '\u{0367}', '\u{0368}', '\u{0369}',
    '\u{036A}', '\u{036B}', '\u{036C}', '\u{036D}', '\u{036E}', '\u{036F}', '\u{0483}', '\u{0484}',
    '\u{0485}', '\u{0486}', '\u{0487}', '\u{0592}', '\u{0593}', '\u{0594}', '\u{0595}', '\u{0597}',
    '\u{0598}', '\u{0599}', '\u{059C}', '\u{059D}', '\u{059E}', '\u{059F}', '\u{05A0}', '\u{05A1}',
    '\u{05A8}', '\u{05A9}', '\u{05AB}', '\u{05AC}', '\u{05AF}', '\u{05C4}', '\u{0610}', '\u{0611}',
    '\u{0612}', '\u{0613}', '\u{0614}', '\u{0615}', '\u{0616}', '\u{0617}', '\u{0657}', '\u{0658}',
    '\u{0659}', '\u{065A}', '\u{065B}', '\u{065D}', '\u{065E}', '\u{06D6}', '\u{06D7}', '\u{06D8}',
    '\u{06D9}', '\u{06DA}', '\u{06DB}', '\u{06DC}', '\u{06DF}', '\u{06E0}', '\u{06E1}', '\u{06E2}',
    '\u{06E4}', '\u{06E7}', '\u{06E8}', '\u{06EB}', '\u{06EC}', '\u{0730}', '\u{0732}', '\u{0733}',
    '\u{0735}', '\u{0736}', '\u{073A}', '\u{073D}', '\u{073F}', '\u{0740}', '\u{0741}', '\u{0743}',
    '\u{0745}', '\u{0747}', '\u{0749}', '\u{074A}', '\u{07EB}', '\u{07EC}', '\u{07ED}', '\u{07EE}',
    '\u{07EF}', '\u{07F0}', '\u{07F1}', '\u{07F3}', '\u{0816}', '\u{0817}', '\u{0818}', '\u{0819}',
    '\u{081B}', '\u{081C}', '\u{081D}', '\u{081E}', '\u{081F}', '\u{0820}', '\u{0821}', '\u{0822}',
    '\u{0823}', '\u{0825}', '\u{0826}', '\u{0827}', '\u{0829}', '\u{082A}', '\u{082B}', '\u{082C}',
    '\u{082D}', '\u{0951}', '\u{0953}', '\u{0954}', '\u{0F82}', '\u{0F83}', '\u{0F86}', '\u{0F87}',
    '\u{135D}', '\u{135E}', '\u{135F}', '\u{17DD}', '\u{193A}', '\u{1A17}', '\u{1A75}', '\u{1A76}',
    '\u{1A77}', '\u{1A78}', '\u{1A79}', '\u{1A7A}', '\u{1A7B}', '\u{1A7C}', '\u{1B6B}', '\u{1B6D}',
    '\u{1B6E}', '\u{1B6F}', '\u{1B70}', '\u{1B71}', '\u{1B72}', '\u{1B73}', '\u{1CD0}', '\u{1CD1}',
    '\u{1CD2}', '\u{1CDA}', '\u{1CDB}', '\u{1CE0}', '\u{1DC0}', '\u{1DC1}', '\u{1DC3}', '\u{1DC4}',
    '\u{1DC5}', '\u{1DC6}', '\u{1DC7}', '\u{1DC8}', '\u{1DC9}', '\u{1DCB}', '\u{1DCC}', '\u{1DD1}',
    '\u{1DD2}', '\u{1DD3}', '\u{1DD4}', '\u{1DD5}', '\u{1DD6}', '\u{1DD7}', '\u{1DD8}', '\u{1DD9}',
    '\u{1DDA}', '\u{1DDB}', '\u{1DDC}', '\u{1DDD}', '\u{1DDE}', '\u{1DDF}', '\u{1DE0}', '\u{1DE1}',
    '\u{1DE2}', '\u{1DE3}', '\u{1DE4}', '\u{1DE5}', '\u{1DE6}', '\u{1DFE}', '\u{20D0}', '\u{20D1}',
    '\u{20D4}', '\u{20D5}', '\u{20D6}', '\u{20D7}', '\u{20DB}', '\u{20DC}', '\u{20E1}', '\u{20E7}',
    '\u{20E9}', '\u{20F0}', '\u{2CEF}', '\u{2CF0}', '\u{2CF1}', '\u{2DE0}', '\u{2DE1}', '\u{2DE2}',
    '\u{2DE3}', '\u{2DE4}', '\u{2DE5}', '\u{2DE6}', '\u{2DE7}', '\u{2DE8}', '\u{2DE9}', '\u{2DEA}',
    '\u{2DEB}', '\u{2DEC}', '\u{2DED}', '\u{2DEE}', '\u{2DEF}', '\u{2DF0}', '\u{2DF1}', '\u{2DF2}',
    '\u{2DF3}', '\u{2DF4}', '\u{2DF5}', '\u{2DF6}', '\u{2DF7}', '\u{2DF8}', '\u{2DF9}', '\u{2DFA}',
    '\u{2DFB}', '\u{2DFC}', '\u{2DFD}', '\u{2DFE}', '\u{2DFF}', '\u{A66F}', '\u{A67C}', '\u{A67D}',
    '\u{A6F0}', '\u{A6F1}', '\u{A8E0}', '\u{A8E1}', '\u{A8E2}', '\u{A8E3}', '\u{A8E4}', '\u{A8E5}',
    '\u{A8E6}', '\u{A8E7}', '\u{A8E8}', '\u{A8E9}', '\u{A8EA}', '\u{A8EB}', '\u{A8EC}', '\u{A8ED}',
    '\u{A8EE}', '\u{A8EF}', '\u{A8F0}', '\u{A8F1}', '\u{AAB0}', '\u{AAB2}', '\u{AAB3}', '\u{AAB7}',
    '\u{AAB8}', '\u{AABE}', '\u{AABF}', '\u{AAC1}', '\u{FE20}', '\u{FE21}', '\u{FE22}', '\u{FE23}',
    '\u{FE24}', '\u{FE25}', '\u{FE26}', '\u{10A0F}', '\u{10A38}', '\u{1D185}', '\u{1D186}', '\u{1D187}',
    '\u{1D188}', '\u{1D189}', '\u{1D1AA}', '\u{1D1AB}', '\u{1D1AC}', '\u{1D1AD}', '\u{1D242}', '\u{1D243}',
    '\u{1D244}',
];

/// Metadata for a single Kitty Unicode placeholder cell (`U+10EEEE` + row/col diacritics).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImagePlaceholderCell {
    pub kitty_id: u32,
    pub placement_id: u32,
    pub row: u16,
    pub col: u16,
}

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
    /// Lazily allocated parallel grids for Kitty Unicode image placeholders (`None` during
    /// text-only rendering so normal editing has zero memory or branch overhead).
    current_placeholders: Option<Vec<Option<ImagePlaceholderCell>>>,
    previous_placeholders: Option<Vec<Option<ImagePlaceholderCell>>>,
    /// Reusable per-frame ANSI output buffer so every flush performs a single atomic `write_all`
    /// instead of thousands of unbuffered writes / Win32 ConPTY flushes.
    frame_buf: Vec<u8>,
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
            current_placeholders: None,
            previous_placeholders: None,
            frame_buf: Vec::with_capacity(8192),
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
        self.current.fill(blank);
        if let Some(ref mut cp) = self.current_placeholders {
            cp.fill(None);
        }
    }

    /// Clears all current-frame Unicode image placeholders without modifying text cells.
    pub fn clear_image_placeholders(&mut self) {
        if let Some(ref mut cp) = self.current_placeholders {
            cp.fill(None);
        }
    }

    /// Stamps a Kitty Unicode placeholder rectangle (`U+10EEEE` + row/col diacritics)
    /// into the current frame's cell grid.
    pub fn set_image_placeholder_rect(
        &mut self,
        x: u16,
        y: u16,
        width: u16,
        height: u16,
        kitty_id: u32,
        placement_id: u32,
    ) {
        if x >= self.width || y >= self.height || width == 0 || height == 0 {
            return;
        }
        let max_dim = KITTY_DIACRITICS.len() as u16;
        let clamped_w = width.min(max_dim).min(self.width - x);
        let clamped_h = height.min(max_dim).min(self.height - y);
        if clamped_w == 0 || clamped_h == 0 {
            return;
        }
        let len = (self.width as usize) * (self.height as usize);
        let cp = self
            .current_placeholders
            .get_or_insert_with(|| vec![None; len]);
        self.previous_placeholders
            .get_or_insert_with(|| vec![None; len]);
        let stride = self.width as usize;
        for dy in 0..clamped_h {
            let row_off = ((y + dy) as usize) * stride;
            for dx in 0..clamped_w {
                let idx = row_off + ((x + dx) as usize);
                cp[idx] = Some(ImagePlaceholderCell {
                    kitty_id,
                    placement_id,
                    row: dy,
                    col: dx,
                });
            }
        }
    }

    pub fn placeholder_at(&self, x: u16, y: u16) -> Option<ImagePlaceholderCell> {
        if x < self.width && y < self.height {
            self.current_placeholders
                .as_ref()
                .and_then(|cp| cp[(y as usize) * (self.width as usize) + (x as usize)])
        } else {
            None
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

    #[allow(clippy::too_many_arguments)]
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

    /// Writes changed cells into `buf`, opening a DEC 2026 synchronized update (`?2026h`)
    /// (unless `sync_already_open` is `true`) and hiding the hardware cursor on the first diff.
    /// Caller is responsible for closing `?2026l` and writing `buf` to the output stream.
    fn write_diff_cells(&mut self, buf: &mut Vec<u8>, sync_already_open: bool) -> bool {
        if self.current_placeholders.is_none() && self.previous_placeholders.is_none() {
            return self.write_diff_cells_fast(buf, sync_already_open);
        }
        self.write_diff_cells_with_placeholders(buf, sync_already_open)
    }

    #[inline]
    fn write_cell_style(buf: &mut Vec<u8>, style: Style) {
        buf.extend_from_slice(b"\x1b[0;");
        push_sgr_color(buf, style.fg, true);
        buf.push(b';');
        push_sgr_color(buf, style.bg, false);
        if style.bold {
            buf.extend_from_slice(b";1");
        }
        if style.italic {
            buf.extend_from_slice(b";3");
        }
        if style.undercurl_color.is_none() && style.underline {
            buf.extend_from_slice(b";4");
        }
        if style.reverse {
            buf.extend_from_slice(b";7");
        }
        buf.push(b'm');
        if let Some(uc) = style.undercurl_color {
            buf.extend_from_slice(b"\x1b[4:3m");
            push_underline_color(buf, uc);
        }
    }

    fn write_diff_cells_fast(&mut self, buf: &mut Vec<u8>, sync_already_open: bool) -> bool {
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
                    if !sync_already_open {
                        // Begin Synchronized Update (DEC 2026) + hide cursor during diff flush
                        buf.extend_from_slice(b"\x1b[?2026h\x1b[?25l");
                    }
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
                    push_move_to(buf, x, y);
                }
                if last_style != Some(cell.style) {
                    Self::write_cell_style(buf, cell.style);
                    last_style = Some(cell.style);
                }
                push_char_utf8(buf, cell.ch);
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
        any_changed
    }

    fn write_diff_cells_with_placeholders(
        &mut self,
        buf: &mut Vec<u8>,
        sync_already_open: bool,
    ) -> bool {
        let len = (self.width as usize) * (self.height as usize);
        let cp = self
            .current_placeholders
            .get_or_insert_with(|| vec![None; len]);
        let pp = self
            .previous_placeholders
            .get_or_insert_with(|| vec![None; len]);

        let mut last_style: Option<Style> = None;
        let mut last_ph_style: Option<(u32, u32, Color)> = None;
        let mut last_pos: Option<(u16, u16)> = None;
        let mut any_changed = false;
        let mut any_ph_remaining = false;
        let w = self.width as usize;

        for y in 0..self.height {
            let row_off = (y as usize) * w;
            for x in 0..self.width {
                let idx = row_off + (x as usize);
                let cell = self.current[idx];
                let prev = self.previous[idx];
                let cur_ph = cp[idx];
                let prev_ph = pp[idx];
                if cur_ph.is_some() {
                    any_ph_remaining = true;
                }
                if cell == prev && cur_ph == prev_ph {
                    continue;
                }
                if !any_changed {
                    if !sync_already_open {
                        buf.extend_from_slice(b"\x1b[?2026h\x1b[?25l");
                    }
                    any_changed = true;
                }
                if let Some(ph) = cur_ph {
                    let need_move = match last_pos {
                        Some((lx, ly)) => ly != y || lx + 1 != x,
                        None => true,
                    };
                    if need_move {
                        push_move_to(buf, x, y);
                    }
                    let ph_style = (ph.kitty_id, ph.placement_id, cell.style.bg);
                    if last_ph_style != Some(ph_style) {
                        buf.extend_from_slice(b"\x1b[0;");
                        push_sgr_color(buf, cell.style.bg, false);
                        buf.push(b'm');
                        let fr = ((ph.kitty_id >> 16) & 0xFF) as u8;
                        let fg = ((ph.kitty_id >> 8) & 0xFF) as u8;
                        let fb = (ph.kitty_id & 0xFF) as u8;
                        let pr = ((ph.placement_id >> 16) & 0xFF) as u8;
                        let pg = ((ph.placement_id >> 8) & 0xFF) as u8;
                        let pb = (ph.placement_id & 0xFF) as u8;
                        buf.extend_from_slice(b"\x1b[38;2;");
                        push_u8_ascii(buf, fr);
                        buf.push(b';');
                        push_u8_ascii(buf, fg);
                        buf.push(b';');
                        push_u8_ascii(buf, fb);
                        buf.extend_from_slice(b"m\x1b[58:2::");
                        push_u8_ascii(buf, pr);
                        buf.push(b':');
                        push_u8_ascii(buf, pg);
                        buf.push(b':');
                        push_u8_ascii(buf, pb);
                        buf.push(b'm');
                        last_style = None;
                        last_ph_style = Some(ph_style);
                    }
                    let row_d = KITTY_DIACRITICS[ph.row as usize];
                    let col_d = KITTY_DIACRITICS[ph.col as usize];
                    push_char_utf8(buf, KITTY_PLACEHOLDER_CHAR);
                    push_char_utf8(buf, row_d);
                    push_char_utf8(buf, col_d);
                    self.previous[idx] = cell;
                    pp[idx] = cur_ph;
                    last_pos = if x + 1 < self.width {
                        Some((x, y))
                    } else {
                        None
                    };
                    continue;
                }

                // Normal cell (possibly clearing a previously rendered placeholder).
                if !prev.ch.is_ascii() && prev.ch != '\0' && (x as usize) + 1 < w {
                    let next_idx = idx + 1;
                    if self.current[next_idx] == self.previous[next_idx]
                        && cp[next_idx] == pp[next_idx]
                    {
                        self.previous[next_idx].ch = '\0';
                    }
                }
                if cell.ch == '\0' {
                    self.previous[idx] = cell;
                    pp[idx] = None;
                    last_pos = None;
                    continue;
                }
                let need_move = match last_pos {
                    Some((lx, ly)) => ly != y || lx + 1 != x,
                    None => true,
                };
                if need_move {
                    push_move_to(buf, x, y);
                }
                if last_ph_style.is_some() {
                    buf.extend_from_slice(b"\x1b[59m");
                    last_ph_style = None;
                    last_style = None;
                }
                if last_style != Some(cell.style) {
                    Self::write_cell_style(buf, cell.style);
                    last_style = Some(cell.style);
                }
                push_char_utf8(buf, cell.ch);
                self.previous[idx] = cell;
                pp[idx] = None;
                if cell.ch.is_ascii() && !cell.ch.is_ascii_control() && x + 1 < self.width {
                    last_pos = Some((x, y));
                } else {
                    last_pos = None;
                }
            }
        }
        if last_ph_style.is_some() {
            buf.extend_from_slice(b"\x1b[0;59m");
        }
        if !any_ph_remaining {
            self.current_placeholders = None;
            self.previous_placeholders = None;
        }
        any_changed
    }

    /// Flushes only changed cells to `out` in a single buffered write and swaps buffers.
    /// Elides redundant `MoveTo` escapes for contiguous runs on the same row,
    /// wraps non-empty updates in DEC synchronized output (`?2026h`/`?2026l`),
    /// and returns `true` if any cell changed.
    pub fn flush<W: Write>(&mut self, out: &mut W) -> Result<bool> {
        let mut buf = std::mem::take(&mut self.frame_buf);
        buf.clear();
        let any_changed = self.write_diff_cells(&mut buf, false);
        if any_changed {
            buf.extend_from_slice(b"\x1b[?2026l");
            let res = out.write_all(&buf).and_then(|()| out.flush());
            self.frame_buf = buf;
            res?;
        } else {
            self.frame_buf = buf;
        }
        Ok(any_changed)
    }

    /// Flushes pre-cell graphics protocol sequences (e.g. Kitty image transmission and
    /// `U=1` virtual placement registration), followed by changed terminal cells (including
    /// `U+10EEEE` Unicode placeholders) and hardware cursor restoration in a single write.
    ///
    /// When `sync_graphics` is `true` (direct terminals like Ghostty/Kitty), `pre_gfx`,
    /// cell diffs, and cursor restoration share a single DEC 2026 synchronized frame.
    /// When `sync_graphics` is `false` (inside `tmux`), `pre_gfx` DCS passthrough is written
    /// BEFORE opening `?2026h` so the outer terminal registers the image and virtual placement
    /// before `tmux` renders the `U+10EEEE` cells.
    pub fn flush_with_cursor_and_pre_graphics<W: Write>(
        &mut self,
        out: &mut W,
        cursor_pos: Option<(u16, u16)>,
        cursor_shape: Option<cursor::SetCursorStyle>,
        update_cursor_pos: bool,
        sync_graphics: bool,
        pre_gfx: &[u8],
    ) -> Result<bool> {
        let mut buf = std::mem::take(&mut self.frame_buf);
        buf.clear();
        let has_pre_gfx = !pre_gfx.is_empty();
        let wrote = if sync_graphics {
            if has_pre_gfx {
                buf.extend_from_slice(b"\x1b[?2026h\x1b[?25l");
                buf.extend_from_slice(pre_gfx);
                let _ = self.write_diff_cells(&mut buf, true);
                if let Some(shape) = cursor_shape {
                    push_cursor_style(&mut buf, shape);
                }
                if let Some((cx, cy)) = cursor_pos {
                    push_move_to(&mut buf, cx, cy);
                    buf.extend_from_slice(b"\x1b[?25h");
                }
                buf.extend_from_slice(b"\x1b[?2026l");
                true
            } else {
                let any_changed = self.write_diff_cells(&mut buf, false);
                if !any_changed && cursor_shape.is_none() && !update_cursor_pos {
                    false
                } else {
                    if !any_changed {
                        buf.extend_from_slice(b"\x1b[?2026h");
                    }
                    if let Some(shape) = cursor_shape {
                        push_cursor_style(&mut buf, shape);
                    }
                    if any_changed || update_cursor_pos {
                        if let Some((cx, cy)) = cursor_pos {
                            push_move_to(&mut buf, cx, cy);
                            buf.extend_from_slice(b"\x1b[?25h");
                        } else if !any_changed {
                            buf.extend_from_slice(b"\x1b[?25l");
                        }
                    }
                    buf.extend_from_slice(b"\x1b[?2026l");
                    true
                }
            }
        } else {
            // Unsynced mode (tmux): write DCS passthrough graphics BEFORE cell diffs so the
            // outer terminal has registered the virtual placement when U+10EEEE cells arrive.
            if has_pre_gfx {
                buf.extend_from_slice(pre_gfx);
            }
            let any_changed = self.write_diff_cells(&mut buf, false);
            if !has_pre_gfx && !any_changed && cursor_shape.is_none() && !update_cursor_pos {
                false
            } else {
                if let Some(shape) = cursor_shape {
                    push_cursor_style(&mut buf, shape);
                }
                if any_changed || update_cursor_pos {
                    if let Some((cx, cy)) = cursor_pos {
                        push_move_to(&mut buf, cx, cy);
                        buf.extend_from_slice(b"\x1b[?25h");
                    } else if !any_changed {
                        buf.extend_from_slice(b"\x1b[?25l");
                    }
                }
                if any_changed {
                    buf.extend_from_slice(b"\x1b[?2026l");
                }
                true
            }
        };
        let res = if wrote {
            out.write_all(&buf).and_then(|()| out.flush())
        } else {
            Ok(())
        };
        self.frame_buf = buf;
        res?;
        Ok(wrote)
    }

    /// Flushes changed cells together with hardware cursor shape, position, and visibility
    /// inside a single DEC 2026 synchronized update (`?2026h`..`?2026l`) and a single `write_all` + `flush()`.
    /// Prevents intermediate cursor-hidden frames on terminals like `foot` and avoids fragmented
    /// ConPTY flushes on Windows.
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
        let mut buf = std::mem::take(&mut self.frame_buf);
        buf.clear();
        let any_changed = self.write_diff_cells(&mut buf, false);
        let mut gfx_buf = Vec::new();
        let gfx_res = render_graphics(&mut gfx_buf, any_changed);
        let gfx_changed = match gfx_res {
            Ok(v) => v,
            Err(e) => {
                self.frame_buf = buf;
                return Err(e);
            }
        };
        if !any_changed && !gfx_changed && cursor_shape.is_none() && !update_cursor_pos {
            self.frame_buf = buf;
            return Ok(false);
        }
        if sync_graphics {
            if !any_changed {
                buf.extend_from_slice(b"\x1b[?2026h");
            }
            if gfx_changed && !gfx_buf.is_empty() {
                buf.extend_from_slice(&gfx_buf);
            }
            if let Some(shape) = cursor_shape {
                push_cursor_style(&mut buf, shape);
            }
            if any_changed || gfx_changed || update_cursor_pos {
                if let Some((cx, cy)) = cursor_pos {
                    push_move_to(&mut buf, cx, cy);
                    buf.extend_from_slice(b"\x1b[?25h");
                } else if !any_changed {
                    buf.extend_from_slice(b"\x1b[?25l");
                }
            }
            buf.extend_from_slice(b"\x1b[?2026l");
        } else {
            // Commit buffered cell updates first so multiplexers (tmux) flush text cells
            // before emitting DCS passthrough graphics sequences.
            if any_changed {
                buf.extend_from_slice(b"\x1b[?2026l");
            }
            if gfx_changed && !gfx_buf.is_empty() {
                buf.extend_from_slice(&gfx_buf);
            }
            if let Some(shape) = cursor_shape {
                push_cursor_style(&mut buf, shape);
            }
            if any_changed || gfx_changed || update_cursor_pos {
                if let Some((cx, cy)) = cursor_pos {
                    push_move_to(&mut buf, cx, cy);
                    buf.extend_from_slice(b"\x1b[?25h");
                } else {
                    buf.extend_from_slice(b"\x1b[?25l");
                }
            }
        }
        let res = out.write_all(&buf).and_then(|()| out.flush());
        self.frame_buf = buf;
        res?;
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

    #[test]
    fn unicode_placeholders_render_diff_and_clear_cleanly() {
        let mut s = Surface::new(10, 4);
        let st = Style::default();
        s.clear(st);
        let mut out0 = Vec::new();
        assert!(s.flush(&mut out0).unwrap());

        // Stamp a 2x2 placeholder rect at (2, 1) with kitty_id = 0x010203, placement_id = 7.
        s.clear(st);
        s.set_image_placeholder_rect(2, 1, 2, 2, 0x010203, 7);
        let mut out1 = Vec::new();
        let pre_gfx = b"\x1bPtmux;\x1b\x1b_Ga=p,U=1,i=66051,p=7,c=2,r=2,C=1,q=2\x1b\x1b\\\x1b\\";
        assert!(
            s.flush_with_cursor_and_pre_graphics(&mut out1, None, None, false, false, pre_gfx)
                .unwrap()
        );
        let ansi1 = String::from_utf8(out1).unwrap();
        let pre_idx = ansi1.find("\x1bPtmux;").expect("pre_gfx passthrough");
        let sync_idx = ansi1.find("\x1b[?2026h").expect("cell sync start");
        assert!(
            pre_idx < sync_idx,
            "tmux virtual placement must precede U+10EEEE cells: {ansi1:?}"
        );
        assert!(ansi1.contains("\x1b[38;2;1;2;3m"), "fg kitty_id: {ansi1:?}");
        assert!(
            ansi1.contains("\x1b[58:2::0:0:7m"),
            "ulc placement_id: {ansi1:?}"
        );
        let cell_0_0 = format!(
            "{}{}{}",
            KITTY_PLACEHOLDER_CHAR, KITTY_DIACRITICS[0], KITTY_DIACRITICS[0]
        );
        let cell_0_1 = format!(
            "{}{}{}",
            KITTY_PLACEHOLDER_CHAR, KITTY_DIACRITICS[0], KITTY_DIACRITICS[1]
        );
        let cell_1_1 = format!(
            "{}{}{}",
            KITTY_PLACEHOLDER_CHAR, KITTY_DIACRITICS[1], KITTY_DIACRITICS[1]
        );
        assert!(ansi1.contains(&format!("{cell_0_0}{cell_0_1}")));
        assert!(ansi1.contains(&cell_1_1));
        assert!(
            ansi1.contains("\x1b[0;59m"),
            "must reset underline color after placeholder cells: {ansi1:?}"
        );

        // Identical frame with same placeholders emits 0 bytes.
        s.clear(st);
        s.set_image_placeholder_rect(2, 1, 2, 2, 0x010203, 7);
        let mut out2 = Vec::new();
        assert!(
            !s.flush_with_cursor_and_pre_graphics(&mut out2, None, None, false, false, b"")
                .unwrap()
        );
        assert!(out2.is_empty());

        // Removing placeholders redraws the cleared space cells even though cell.ch is still ' ',
        // and drops placeholder buffers back to the zero-overhead fast path.
        s.clear(st);
        let mut out3 = Vec::new();
        assert!(
            s.flush_with_cursor_and_pre_graphics(&mut out3, None, None, false, false, b"")
                .unwrap()
        );
        let ansi3 = String::from_utf8(out3).unwrap();
        assert!(!ansi3.contains(KITTY_PLACEHOLDER_CHAR));
        assert!(
            ansi3.contains("  "),
            "expected cleared spaces replacing placeholders: {ansi3:?}"
        );
        assert!(s.current_placeholders.is_none());
        assert!(s.previous_placeholders.is_none());
    }

    #[test]
    fn flush_with_cursor_emits_single_atomic_write_per_frame() {
        struct CountingWriter {
            buf: Vec<u8>,
            writes: usize,
            flushes: usize,
        }
        impl Write for CountingWriter {
            fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
                self.writes += 1;
                self.buf.extend_from_slice(data);
                Ok(data.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                self.flushes += 1;
                Ok(())
            }
        }

        let mut s = Surface::new(80, 24);
        let st_a = Style::default()
            .fg(Color::Rgb {
                r: 235,
                g: 219,
                b: 178,
            })
            .bg(Color::Rgb {
                r: 40,
                g: 40,
                b: 40,
            })
            .bold();
        let st_b = Style::default()
            .fg(Color::Rgb {
                r: 251,
                g: 73,
                b: 52,
            })
            .bg(Color::Rgb {
                r: 40,
                g: 40,
                b: 40,
            })
            .italic();
        s.clear(st_a);
        for row in 0..24 {
            s.put_str(0, row, "fn main() { println!(\"hello\"); }", st_a, 80);
            s.put_str(35, row, "// comment", st_b, 80);
        }

        let mut w = CountingWriter {
            buf: Vec::new(),
            writes: 0,
            flushes: 0,
        };
        assert!(
            s.flush_with_cursor(
                &mut w,
                Some((5, 3)),
                Some(cursor::SetCursorStyle::SteadyBar),
                true,
            )
            .unwrap()
        );
        assert_eq!(
            w.writes, 1,
            "entire frame must be written in one atomic write_all"
        );
        assert_eq!(w.flushes, 1, "entire frame must flush once");
        let ansi = String::from_utf8_lossy(&w.buf);
        assert!(ansi.starts_with("\x1b[?2026h"));
        assert!(ansi.ends_with("\x1b[?2026l"));
        assert!(ansi.contains("\x1b[6 q"));
        assert!(ansi.contains("\x1b[4;6H\x1b[?25h"));

        // Unchanged second frame writes zero bytes and calls write/flush zero times.
        w.writes = 0;
        w.flushes = 0;
        assert!(
            !s.flush_with_cursor(&mut w, Some((5, 3)), None, false)
                .unwrap()
        );
        assert_eq!(w.writes, 0);
        assert_eq!(w.flushes, 0);
    }
}
