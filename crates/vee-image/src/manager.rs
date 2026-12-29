use std::collections::{BTreeSet, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::Result;

use crate::formats::{ImageInfo, prepare_image};
use crate::kitty::{
    MAX_PLACEHOLDER_DIM, write_delete_image, write_delete_placement, write_place_image_with_offset,
    write_transmit_png, write_virtual_placement,
};
use crate::layout::{CellRect, fit_image_rect};
use crate::terminal::{TerminalCapabilities, TerminalCellSize};

const MAX_CACHED_IMAGES: usize = 32;
const MAX_LOCAL_KITTY_ID: u32 = 0x3FFF;
const MAX_INSTANCE_TAG: u32 = 0x3FF;

/// Resolved Unicode placeholder placement for the current frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaceholderPlacement {
    pub rect: CellRect,
    pub kitty_id: u32,
    pub placement_id: u32,
}

fn default_instance_tag() -> u32 {
    let pid = std::process::id();
    ((pid ^ (pid >> 5) ^ (pid >> 10)) & MAX_INSTANCE_TAG).max(1)
}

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
    instance_tag: u32,
    next_local_id: u32,
    next_placement_id: u32,
    use_clock: u64,
    hidden: bool,
    slot_placement_ids: HashMap<u64, u32>,
    cache: HashMap<PathBuf, CachedImage>,
    active_placements: Vec<ActivePlacement>,
    pending_image_deletes: Vec<u32>,
    transmitted_ids: BTreeSet<u32>,
}

impl ImageManager {
    pub fn new(capabilities: TerminalCapabilities, cell_size: TerminalCellSize) -> Self {
        Self::with_instance_tag(capabilities, cell_size, default_instance_tag())
    }

    pub fn with_instance_tag(
        capabilities: TerminalCapabilities,
        cell_size: TerminalCellSize,
        instance_tag: u32,
    ) -> Self {
        let clamped_tag = (instance_tag & MAX_INSTANCE_TAG).max(1);
        Self {
            capabilities,
            cell_size,
            pane_offset: (0, 0),
            instance_tag: clamped_tag,
            next_local_id: 1,
            next_placement_id: 1,
            use_clock: 0,
            hidden: false,
            slot_placement_ids: HashMap::new(),
            cache: HashMap::new(),
            active_placements: Vec::new(),
            pending_image_deletes: Vec::new(),
            transmitted_ids: BTreeSet::new(),
        }
    }

    pub fn capabilities(&self) -> &TerminalCapabilities {
        &self.capabilities
    }

    pub fn supports_images(&self) -> bool {
        self.capabilities.supports_images()
    }

    pub fn uses_unicode_placeholders(&self) -> bool {
        self.capabilities.supports_images() && self.capabilities.unicode_placeholders
    }

    pub fn set_cell_size(&mut self, cell_size: TerminalCellSize) {
        self.cell_size = cell_size;
    }

    pub fn set_pane_offset(&mut self, pane_offset: (u16, u16)) {
        self.pane_offset = pane_offset;
    }

    /// Temporarily hides or restores visible placements (e.g. on `FocusLost` / `FocusGained`
    /// for classic Kitty placements so they never bleed into other tabs or panes).
    pub fn set_hidden(&mut self, hidden: bool) {
        self.hidden = hidden;
    }

    pub fn is_hidden(&self) -> bool {
        self.hidden
    }

    /// Returns the active Unicode placeholder placements to be stamped onto the UI surface.
    pub fn active_placeholders(&self) -> Vec<PlaceholderPlacement> {
        if !self.uses_unicode_placeholders() || self.hidden {
            return Vec::new();
        }
        self.active_placements
            .iter()
            .map(|p| PlaceholderPlacement {
                rect: p.rect,
                kitty_id: p.kitty_id,
                placement_id: p.placement_id,
            })
            .collect()
    }

    /// Returns the Kitty image IDs currently transmitted by this instance.
    pub fn transmitted_kitty_ids(&self) -> Vec<u32> {
        self.transmitted_ids.iter().copied().collect()
    }

    fn alloc_kitty_id(&mut self) -> u32 {
        let local = self.next_local_id;
        self.next_local_id = if self.next_local_id >= MAX_LOCAL_KITTY_ID {
            1
        } else {
            self.next_local_id + 1
        };
        (self.instance_tag << 14) | local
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
        let kitty_id = self.alloc_kitty_id();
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
    /// images are unsupported or no protocol update was needed.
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
        let use_placeholders = self.capabilities.unicode_placeholders;
        let effective_desired: &[ImagePlacementRequest] = if self.hidden { &[] } else { desired };
        let mut resolved: Vec<ActivePlacement> = Vec::with_capacity(effective_desired.len());
        let mut to_transmit: Vec<(PathBuf, u32)> = Vec::new();

        for req in effective_desired {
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
            let mut rect =
                fit_image_rect(info.width, info.height, req.area, self.cell_size, req.zoom);
            if use_placeholders {
                rect.width = rect.width.min(MAX_PLACEHOLDER_DIM);
                rect.height = rect.height.min(MAX_PLACEHOLDER_DIM);
            }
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
                pane_offset: if use_placeholders {
                    (0, 0)
                } else {
                    self.pane_offset
                },
            });
        }

        let placement_matches = |a: &ActivePlacement, b: &ActivePlacement| -> bool {
            if use_placeholders {
                // Virtual placements only depend on image/placement ID and cell dimensions;
                // moving (x, y) is handled purely by the Surface's placeholder cells.
                a.kitty_id == b.kitty_id
                    && a.placement_id == b.placement_id
                    && a.rect.width == b.rect.width
                    && a.rect.height == b.rect.height
            } else {
                a == b
            }
        };

        let has_pending_deletes = !self.pending_image_deletes.is_empty();
        let all_placements_unchanged = resolved.len() == self.active_placements.len()
            && resolved.iter().all(|cur| {
                self.active_placements
                    .iter()
                    .any(|prev| placement_matches(prev, cur))
            });
        if !force_redraw
            && !has_pending_deletes
            && to_transmit.is_empty()
            && all_placements_unchanged
        {
            self.active_placements = resolved;
            return Ok(false);
        }

        let mut wrote_any = false;

        // 1. Delete placements that were removed or changed image/geometry.
        for prev in &self.active_placements {
            let still_identical = resolved.iter().any(|cur| placement_matches(prev, cur));
            if !still_identical {
                write_delete_placement(out, prev.kitty_id, prev.placement_id, in_tmux)?;
                wrote_any = true;
            }
        }

        // 2. Delete evicted/invalidated images from terminal memory.
        for dead_id in self.pending_image_deletes.drain(..) {
            write_delete_image(out, dead_id, in_tmux)?;
            self.transmitted_ids.remove(&dead_id);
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
                self.transmitted_ids.insert(kitty_id);
                wrote_any = true;
            }
        }

        // 4. Place new, changed, or force-redrawn images.
        for cur in &resolved {
            let was_identical = self
                .active_placements
                .iter()
                .any(|prev| placement_matches(prev, cur));
            if force_redraw || !was_identical {
                if use_placeholders {
                    write_virtual_placement(
                        out,
                        cur.kitty_id,
                        cur.placement_id,
                        cur.rect.width,
                        cur.rect.height,
                        in_tmux,
                    )?;
                } else {
                    write_place_image_with_offset(
                        out,
                        cur.kitty_id,
                        cur.placement_id,
                        cur.rect,
                        cur.pane_offset,
                        in_tmux,
                    )?;
                }
                wrote_any = true;
            }
        }

        self.active_placements = resolved;
        Ok(wrote_any)
    }

    /// Removes only the images and placements transmitted by this instance (called on editor exit),
    /// never disturbing images rendered by other panes or applications.
    pub fn clear_all<W: Write>(&mut self, out: &mut W) -> Result<bool> {
        if !self.capabilities.supports_images() {
            return Ok(false);
        }
        let mut ids: BTreeSet<u32> = std::mem::take(&mut self.transmitted_ids);
        for dead_id in self.pending_image_deletes.drain(..) {
            ids.insert(dead_id);
        }
        for active in self.active_placements.drain(..) {
            ids.insert(active.kitty_id);
        }
        if ids.is_empty() {
            return Ok(false);
        }
        for id in ids {
            write_delete_image(out, id, self.capabilities.in_tmux)?;
        }
        for entry in self.cache.values_mut() {
            entry.transmitted = false;
        }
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
    fn sync_frame_unicode_placeholders_uses_virtual_placements_and_scoped_cleanup() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("photo.png");
        write_test_png(&path, 80, 80);

        let mut mgr = ImageManager::with_instance_tag(
            TerminalCapabilities::kitty(true, Some("ghostty".into())),
            TerminalCellSize {
                cell_width_px: 8.0,
                cell_height_px: 16.0,
                cols: 80,
                rows: 24,
            },
            7,
        );
        assert!(mgr.uses_unicode_placeholders());
        let expected_id = (7u32 << 14) | 1;
        assert!(expected_id <= 0x00FF_FFFF);

        let req = ImagePlacementRequest {
            key: 1,
            path: path.clone(),
            area: CellRect::new(0, 0, 40, 20),
            zoom: 1.0,
        };

        // Frame 1: transmits + creates virtual placement (U=1) wrapped in tmux passthrough,
        // WITHOUT any ESC 7 / CUP cursor positioning.
        let mut f1 = Vec::new();
        assert!(
            mgr.sync_frame(&mut f1, std::slice::from_ref(&req), false)
                .unwrap()
        );
        let s1 = String::from_utf8(f1).unwrap();
        assert!(
            s1.contains(&format!("a=t,f=100,i={expected_id},q=2")),
            "expected transmit: {s1}"
        );
        assert!(
            s1.contains(&format!("a=p,U=1,i={expected_id},p=1,")),
            "expected virtual placement U=1: {s1}"
        );
        assert!(
            !s1.contains("\x1b7"),
            "virtual placement must not move outer cursor: {s1}"
        );
        let phs = mgr.active_placeholders();
        assert_eq!(phs.len(), 1);
        assert_eq!(phs[0].kitty_id, expected_id);
        assert_eq!(phs[0].placement_id, 1);

        // Frame 2: moving the image (same width/height) writes 0 APC bytes while updating rect.
        let mut moved = req.clone();
        moved.area = CellRect::new(5, 2, 40, 20);
        let mut f2 = Vec::new();
        assert!(!mgr.sync_frame(&mut f2, &[moved], false).unwrap());
        assert!(f2.is_empty());
        assert_eq!(mgr.active_placeholders()[0].rect.x, phs[0].rect.x + 5);
        assert_eq!(mgr.active_placeholders()[0].rect.y, phs[0].rect.y + 2);

        // Frame 3: zoom changed -> deletes old virtual placement and creates new U=1 without retransmit.
        let mut zoomed = req.clone();
        zoomed.zoom = 0.5;
        let mut f3 = Vec::new();
        assert!(mgr.sync_frame(&mut f3, &[zoomed], false).unwrap());
        let s3 = String::from_utf8(f3).unwrap();
        assert!(!s3.contains("a=t,"), "must not retransmit on zoom: {s3}");
        assert!(s3.contains(&format!("a=d,d=i,i={expected_id},p=1,q=2")));
        assert!(s3.contains(&format!("a=p,U=1,i={expected_id},p=1,")));

        // Frame 4: overlay hides image -> deletes virtual placement, active_placeholders empty.
        let mut f4 = Vec::new();
        assert!(mgr.sync_frame(&mut f4, &[], false).unwrap());
        let s4 = String::from_utf8(f4).unwrap();
        assert!(s4.contains(&format!("a=d,d=i,i={expected_id},p=1,q=2")));
        assert!(mgr.active_placeholders().is_empty());

        // Frame 5: clear_all deletes ONLY our own transmitted image ID (d=I), never global d=a.
        let mut f5 = Vec::new();
        assert!(mgr.clear_all(&mut f5).unwrap());
        let s5 = String::from_utf8(f5).unwrap();
        assert!(s5.contains(&format!("a=d,d=I,i={expected_id},q=2")));
        assert!(!s5.contains("d=a"));
    }

    #[test]
    fn classic_mode_hides_on_focus_lost_and_restores_without_retransmit() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("photo.png");
        write_test_png(&path, 80, 80);

        let mut mgr = ImageManager::with_instance_tag(
            TerminalCapabilities::kitty_classic(false, Some("wezterm".into())),
            TerminalCellSize {
                cell_width_px: 8.0,
                cell_height_px: 16.0,
                cols: 80,
                rows: 24,
            },
            3,
        );
        assert!(!mgr.uses_unicode_placeholders());
        let expected_id = (3u32 << 14) | 1;
        let req = ImagePlacementRequest {
            key: 1,
            path,
            area: CellRect::new(0, 0, 40, 20),
            zoom: 1.0,
        };

        let mut f1 = Vec::new();
        assert!(
            mgr.sync_frame(&mut f1, std::slice::from_ref(&req), false)
                .unwrap()
        );
        let s1 = String::from_utf8(f1).unwrap();
        assert!(s1.contains(&format!("a=p,i={expected_id},p=1,")));
        assert!(mgr.active_placeholders().is_empty());

        // FocusLost: hides active placement immediately without freeing image memory.
        mgr.set_hidden(true);
        let mut f2 = Vec::new();
        assert!(
            mgr.sync_frame(&mut f2, std::slice::from_ref(&req), false)
                .unwrap()
        );
        assert_eq!(
            String::from_utf8(f2).unwrap(),
            format!("\x1b_Ga=d,d=i,i={expected_id},p=1,q=2\x1b\\")
        );

        // FocusGained: restores placement WITHOUT retransmitting PNG.
        mgr.set_hidden(false);
        let mut f3 = Vec::new();
        assert!(
            mgr.sync_frame(&mut f3, std::slice::from_ref(&req), false)
                .unwrap()
        );
        let s3 = String::from_utf8(f3).unwrap();
        assert!(!s3.contains("a=t,"));
        assert!(s3.contains(&format!("a=p,i={expected_id},p=1,")));
    }
}
