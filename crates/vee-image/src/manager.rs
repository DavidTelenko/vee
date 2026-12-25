use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::Result;

use crate::formats::{ImageInfo, prepare_image};
use crate::kitty::{
    write_delete_all, write_delete_image, write_delete_placement, write_place_image_with_offset,
    write_transmit_png,
};
use crate::layout::{CellRect, fit_image_rect};
use crate::terminal::{TerminalCapabilities, TerminalCellSize};

const MAX_CACHED_IMAGES: usize = 32;
const FIRST_KITTY_IMAGE_ID: u32 = 100;

/// Desired image placement for a single screen slot (e.g. a split window or Finder preview pane).
#[derive(Debug, Clone, PartialEq)]
pub struct ImagePlacementRequest {
    /// Stable slot identifier (e.g. window ID or Finder preview constant) mapped to a Kitty placement ID.
    pub key: u64,
    pub path: PathBuf,
    pub area: CellRect,
    pub zoom: f32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ActivePlacement {
    key: u64,
    kitty_id: u32,
    placement_id: u32,
    rect: CellRect,
    pane_offset: (u16, u16),
}

struct CachedImage {
    mtime: Option<SystemTime>,
    kitty_id: u32,
    info: ImageInfo,
    transmitted: bool,
    png_bytes: Option<Vec<u8>>,
    last_used: u64,
}

/// Manages decoded image caching, Kitty Graphics Protocol transmission, and diffed placement updates.
pub struct ImageManager {
    capabilities: TerminalCapabilities,
    cell_size: TerminalCellSize,
    pane_offset: (u16, u16),
    next_kitty_id: u32,
    next_placement_id: u32,
    use_clock: u64,
    slot_placement_ids: HashMap<u64, u32>,
    cache: HashMap<PathBuf, CachedImage>,
    active_placements: Vec<ActivePlacement>,
    pending_image_deletes: Vec<u32>,
    ever_transmitted: bool,
}

impl ImageManager {
    pub fn new(capabilities: TerminalCapabilities, cell_size: TerminalCellSize) -> Self {
        Self {
            capabilities,
            cell_size,
            pane_offset: (0, 0),
            next_kitty_id: FIRST_KITTY_IMAGE_ID,
            next_placement_id: 1,
            use_clock: 0,
            slot_placement_ids: HashMap::new(),
            cache: HashMap::new(),
            active_placements: Vec::new(),
            pending_image_deletes: Vec::new(),
            ever_transmitted: false,
        }
    }

    pub fn capabilities(&self) -> &TerminalCapabilities {
        &self.capabilities
    }

    pub fn supports_images(&self) -> bool {
        self.capabilities.supports_images()
    }

    pub fn set_cell_size(&mut self, cell_size: TerminalCellSize) {
        self.cell_size = cell_size;
    }

    pub fn set_pane_offset(&mut self, pane_offset: (u16, u16)) {
        self.pane_offset = pane_offset;
    }

    /// Invalidates any cached/transmitted image data for `path` (e.g. on `:e!` / `r` reload).
    pub fn invalidate_path(&mut self, path: &Path) {
        if let Some(removed) = self.cache.remove(path)
            && removed.transmitted
        {
            self.pending_image_deletes.push(removed.kitty_id);
        }
    }

    fn placement_id_for_slot(&mut self, key: u64) -> u32 {
        if let Some(&pid) = self.slot_placement_ids.get(&key) {
            return pid;
        }
        let pid = self.next_placement_id;
        self.next_placement_id = self.next_placement_id.wrapping_add(1).max(1);
        self.slot_placement_ids.insert(key, pid);
        pid
    }

    fn ensure_loaded(&mut self, path: &Path) -> Result<(u32, ImageInfo)> {
        let disk_mtime = std::fs::metadata(path).ok().and_then(|m| m.modified().ok());
        self.use_clock = self.use_clock.wrapping_add(1);
        let tick = self.use_clock;

        if let Some(entry) = self.cache.get_mut(path) {
            if entry.mtime == disk_mtime {
                entry.last_used = tick;
                return Ok((entry.kitty_id, entry.info.clone()));
            }
            if entry.transmitted {
                self.pending_image_deletes.push(entry.kitty_id);
            }
            self.cache.remove(path);
        }

        // Evict least-recently-used cached image if full.
        if self.cache.len() >= MAX_CACHED_IMAGES
            && let Some(evict_path) = self
                .cache
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(p, _)| p.clone())
            && let Some(evicted) = self.cache.remove(&evict_path)
            && evicted.transmitted
        {
            self.pending_image_deletes.push(evicted.kitty_id);
        }

        let prepared = prepare_image(path)?;
        let kitty_id = self.next_kitty_id;
        self.next_kitty_id = self.next_kitty_id.wrapping_add(1).max(FIRST_KITTY_IMAGE_ID);
        let info = prepared.info.clone();
        self.cache.insert(
            path.to_path_buf(),
            CachedImage {
                mtime: disk_mtime,
                kitty_id,
                info: prepared.info,
                transmitted: false,
                png_bytes: Some(prepared.png_bytes),
                last_used: tick,
            },
        );
        Ok((kitty_id, info))
    }

    /// Synchronizes terminal image placements with `desired` for the current frame.
    ///
    /// Returns `Ok(true)` if any escape sequences were written to `out`, or `Ok(false)` when
    /// images are unsupported or the frame is identical to the previous frame.
    pub fn sync_frame<W: Write>(
        &mut self,
        out: &mut W,
        desired: &[ImagePlacementRequest],
        force_redraw: bool,
    ) -> Result<bool> {
        if !self.capabilities.supports_images() {
            return Ok(false);
        }

        let in_tmux = self.capabilities.in_tmux;
        let mut resolved: Vec<ActivePlacement> = Vec::with_capacity(desired.len());
        let mut to_transmit: Vec<(PathBuf, u32)> = Vec::new();

        for req in desired {
            if req.area.is_empty() {
                continue;
            }
            let (kitty_id, info) = match self.ensure_loaded(&req.path) {
                Ok(v) => v,
                Err(e) => {
                    tracing::warn!(
                        target: "vee_image",
                        path = %req.path.display(),
                        error = %e,
                        "failed to prepare image for terminal rendering"
                    );
                    continue;
                }
            };
            let rect = fit_image_rect(info.width, info.height, req.area, self.cell_size, req.zoom);
            if rect.is_empty() {
                continue;
            }
            let placement_id = self.placement_id_for_slot(req.key);
            if self
                .cache
                .get(&req.path)
                .is_some_and(|c| !c.transmitted && c.png_bytes.is_some())
                && !to_transmit.iter().any(|(_, id)| *id == kitty_id)
            {
                to_transmit.push((req.path.clone(), kitty_id));
            }
            resolved.push(ActivePlacement {
                key: req.key,
                kitty_id,
                placement_id,
                rect,
                pane_offset: self.pane_offset,
            });
        }

        let has_pending_deletes = !self.pending_image_deletes.is_empty();
        if !force_redraw
            && !has_pending_deletes
            && to_transmit.is_empty()
            && resolved == self.active_placements
        {
            return Ok(false);
        }

        let mut wrote_any = false;

        // 1. Delete placements that were removed or changed image/geometry.
        for prev in &self.active_placements {
            let still_identical = resolved.iter().any(|cur| cur == prev);
            if !still_identical {
                write_delete_placement(out, prev.kitty_id, prev.placement_id, in_tmux)?;
                wrote_any = true;
            }
        }

        // 2. Delete evicted/invalidated images from terminal memory.
        for dead_id in self.pending_image_deletes.drain(..) {
            write_delete_image(out, dead_id, in_tmux)?;
            wrote_any = true;
        }

        // 3. Transmit any newly prepared images once, then free local encoded bytes.
        for (path, kitty_id) in to_transmit {
            if let Some(entry) = self.cache.get_mut(&path)
                && !entry.transmitted
                && let Some(bytes) = entry.png_bytes.take()
            {
                write_transmit_png(out, kitty_id, &bytes, in_tmux)?;
                entry.transmitted = true;
                self.ever_transmitted = true;
                wrote_any = true;
            }
        }

        // 4. Place new, changed, or force-redrawn images.
        for cur in &resolved {
            let was_identical = self.active_placements.iter().any(|prev| prev == cur);
            if force_redraw || !was_identical {
                write_place_image_with_offset(
                    out,
                    cur.kitty_id,
                    cur.placement_id,
                    cur.rect,
                    cur.pane_offset,
                    in_tmux,
                )?;
                wrote_any = true;
            }
        }

        self.active_placements = resolved;
        Ok(wrote_any)
    }

    /// Removes all images and placements from the terminal (called on editor exit).
    pub fn clear_all<W: Write>(&mut self, out: &mut W) -> Result<bool> {
        if !self.capabilities.supports_images() {
            return Ok(false);
        }
        if !self.ever_transmitted && self.active_placements.is_empty() {
            return Ok(false);
        }
        write_delete_all(out, self.capabilities.in_tmux)?;
        self.active_placements.clear();
        self.pending_image_deletes.clear();
        for entry in self.cache.values_mut() {
            entry.transmitted = false;
        }
        self.ever_transmitted = false;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};
    use tempfile::tempdir;

    fn write_test_png(path: &Path, w: u32, h: u32) {
        let img: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(w, h, Rgba([10, 180, 240, 255]));
        img.save(path).unwrap();
    }

    #[test]
    fn unsupported_terminal_emits_zero_bytes() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("icon.png");
        write_test_png(&path, 16, 16);

        let mut mgr = ImageManager::new(
            TerminalCapabilities::unsupported(),
            TerminalCellSize::default(),
        );
        let req = ImagePlacementRequest {
            key: 1,
            path,
            area: CellRect::new(0, 0, 40, 20),
            zoom: 1.0,
        };
        let mut out = Vec::new();
        assert!(!mgr.sync_frame(&mut out, &[req], true).unwrap());
        assert!(out.is_empty());
        assert!(!mgr.clear_all(&mut out).unwrap());
        assert!(out.is_empty());
    }

    #[test]
    fn sync_frame_transmits_once_diffs_idle_frames_and_deletes_on_hide() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("photo.png");
        write_test_png(&path, 80, 80);

        let mut mgr = ImageManager::new(
            TerminalCapabilities::kitty(false, Some("ghostty".into())),
            TerminalCellSize {
                cell_width_px: 8.0,
                cell_height_px: 16.0,
                cols: 80,
                rows: 24,
            },
        );
        let req = ImagePlacementRequest {
            key: 1,
            path: path.clone(),
            area: CellRect::new(0, 0, 40, 20),
            zoom: 1.0,
        };

        // Frame 1: transmits + places image
        let mut f1 = Vec::new();
        assert!(
            mgr.sync_frame(&mut f1, std::slice::from_ref(&req), false)
                .unwrap()
        );
        let s1 = String::from_utf8(f1).unwrap();
        assert!(
            s1.contains("\x1b_Ga=t,f=100,i=100,q=2"),
            "expected transmit: {s1}"
        );
        assert!(s1.contains("\x1b_Ga=p,i=100,p=1,"), "expected place: {s1}");

        // Frame 2: identical placement, no cell changes -> 0 bytes
        let mut f2 = Vec::new();
        assert!(
            !mgr.sync_frame(&mut f2, std::slice::from_ref(&req), false)
                .unwrap()
        );
        assert!(f2.is_empty());

        // Frame 3: zoom changed -> deletes old placement and re-places WITHOUT retransmitting!
        let mut zoomed = req.clone();
        zoomed.zoom = 0.5;
        let mut f3 = Vec::new();
        assert!(mgr.sync_frame(&mut f3, &[zoomed], false).unwrap());
        let s3 = String::from_utf8(f3).unwrap();
        assert!(!s3.contains("a=t,"), "must not retransmit on zoom: {s3}");
        assert!(
            s3.contains("\x1b_Ga=d,d=i,i=100,p=1,q=2\x1b\\"),
            "must delete old placement: {s3}"
        );
        assert!(
            s3.contains("\x1b_Ga=p,i=100,p=1,"),
            "must place new size: {s3}"
        );

        // Frame 4: overlay hides image -> deletes placement
        let mut f4 = Vec::new();
        assert!(mgr.sync_frame(&mut f4, &[], false).unwrap());
        let s4 = String::from_utf8(f4).unwrap();
        assert_eq!(s4, "\x1b_Ga=d,d=i,i=100,p=1,q=2\x1b\\");

        // Frame 5: clear_all emits a=d,d=a
        let mut f5 = Vec::new();
        assert!(mgr.clear_all(&mut f5).unwrap());
        assert_eq!(String::from_utf8(f5).unwrap(), "\x1b_Ga=d,d=a,q=2\x1b\\");
    }
}
