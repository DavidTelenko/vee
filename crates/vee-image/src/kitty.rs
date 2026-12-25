use std::io::Write;

use anyhow::Result;
use base64::{Engine as _, engine::general_purpose::STANDARD};

use crate::layout::CellRect;
use crate::terminal::wrap_tmux_passthrough;

/// Maximum base64 payload bytes per Kitty Graphics Protocol APC chunk.
pub const KITTY_CHUNK_SIZE: usize = 4096;

fn write_apc<W: Write>(out: &mut W, payload: &[u8], in_tmux: bool) -> Result<()> {
    if in_tmux {
        let wrapped = wrap_tmux_passthrough(payload);
        out.write_all(&wrapped)?;
    } else {
        out.write_all(payload)?;
    }
    Ok(())
}

/// Transmits PNG-encoded image bytes to the terminal under `kitty_id` (`a=t,f=100,q=2`),
/// chunked into <= 4096-byte base64 payloads so no terminal parser buffer overflows.
pub fn write_transmit_png<W: Write>(
    out: &mut W,
    kitty_id: u32,
    png_bytes: &[u8],
    in_tmux: bool,
) -> Result<()> {
    let encoded = STANDARD.encode(png_bytes);
    let bytes = encoded.as_bytes();
    if bytes.is_empty() {
        return Ok(());
    }

    let mut offset = 0usize;
    let mut first = true;
    while offset < bytes.len() {
        let end = (offset + KITTY_CHUNK_SIZE).min(bytes.len());
        let more = if end < bytes.len() { 1 } else { 0 };
        let chunk = &bytes[offset..end];

        let mut apc = Vec::with_capacity(chunk.len() + 48);
        if first {
            write!(apc, "\x1b_Ga=t,f=100,i={kitty_id},q=2,m={more};")?;
            first = false;
        } else {
            write!(apc, "\x1b_Gm={more};")?;
        }
        apc.extend_from_slice(chunk);
        apc.extend_from_slice(b"\x1b\\");
        write_apc(out, &apc, in_tmux)?;

        offset = end;
    }
    Ok(())
}

/// Places an already-transmitted image (`kitty_id`) at `rect` with `placement_id`.
/// Uses `C=1` (do not move cursor) and `q=2` (silence terminal replies).
pub fn write_place_image<W: Write>(
    out: &mut W,
    kitty_id: u32,
    placement_id: u32,
    rect: CellRect,
    in_tmux: bool,
) -> Result<()> {
    if rect.is_empty() {
        return Ok(());
    }
    // CUP uses 1-based row;col coordinates.
    write!(out, "\x1b[{};{}H", rect.y + 1, rect.x + 1)?;
    let apc = format!(
        "\x1b_Ga=p,i={kitty_id},p={placement_id},c={},r={},C=1,q=2\x1b\\",
        rect.width, rect.height
    );
    write_apc(out, apc.as_bytes(), in_tmux)
}

/// Deletes a single placement (`placement_id`) of `kitty_id` without freeing the image data.
pub fn write_delete_placement<W: Write>(
    out: &mut W,
    kitty_id: u32,
    placement_id: u32,
    in_tmux: bool,
) -> Result<()> {
    let apc = format!("\x1b_Ga=d,d=i,i={kitty_id},p={placement_id},q=2\x1b\\");
    write_apc(out, apc.as_bytes(), in_tmux)
}

/// Deletes an image (`kitty_id`) and all of its placements from terminal memory.
pub fn write_delete_image<W: Write>(out: &mut W, kitty_id: u32, in_tmux: bool) -> Result<()> {
    let apc = format!("\x1b_Ga=d,d=i,i={kitty_id},q=2\x1b\\");
    write_apc(out, apc.as_bytes(), in_tmux)
}

/// Deletes all images and placements on the current screen (`a=d,d=a,q=2`).
pub fn write_delete_all<W: Write>(out: &mut W, in_tmux: bool) -> Result<()> {
    write_apc(out, b"\x1b_Ga=d,d=a,q=2\x1b\\", in_tmux)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_single_and_multi_chunk_png_transmissions() {
        let mut out = Vec::new();
        write_transmit_png(&mut out, 101, b"hello", false).unwrap();
        let s = String::from_utf8(out).unwrap();
        assert_eq!(s, "\x1b_Ga=t,f=100,i=101,q=2,m=0;aGVsbG8=\x1b\\");

        // Multi-chunk payload (> 4096 base64 chars -> > 3072 raw bytes)
        let big = vec![0xABu8; 5000];
        let mut out_big = Vec::new();
        write_transmit_png(&mut out_big, 102, &big, false).unwrap();
        let s_big = String::from_utf8(out_big).unwrap();
        assert!(s_big.starts_with("\x1b_Ga=t,f=100,i=102,q=2,m=1;"));
        assert!(s_big.contains("\x1b\\\x1b_Gm=0;"));
        assert!(s_big.ends_with("\x1b\\"));
    }

    #[test]
    fn encodes_placement_deletion_and_tmux_passthrough() {
        let mut out = Vec::new();
        write_place_image(&mut out, 101, 7, CellRect::new(4, 2, 20, 10), false).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "\x1b[3;5H\x1b_Ga=p,i=101,p=7,c=20,r=10,C=1,q=2\x1b\\"
        );

        let mut del = Vec::new();
        write_delete_placement(&mut del, 101, 7, true).unwrap();
        assert_eq!(
            String::from_utf8(del).unwrap(),
            "\x1bPtmux;\x1b\x1b_Ga=d,d=i,i=101,p=7,q=2\x1b\x1b\\\x1b\\"
        );
    }
}
