use crate::terminal::TerminalCellSize;

/// Minimum allowed zoom multiplier (25%).
pub const MIN_ZOOM: f32 = 0.25;
/// Maximum allowed zoom multiplier (400%).
pub const MAX_ZOOM: f32 = 4.0;

/// Cell-coordinate rectangle on the terminal screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CellRect {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

impl CellRect {
    pub const fn new(x: u16, y: u16, width: u16, height: u16) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub const fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    pub const fn intersects(&self, other: CellRect) -> bool {
        if self.is_empty() || other.is_empty() {
            return false;
        }
        let x1 = self.x.saturating_add(self.width);
        let y1 = self.y.saturating_add(self.height);
        let ox1 = other.x.saturating_add(other.width);
        let oy1 = other.y.saturating_add(other.height);
        self.x < ox1 && other.x < x1 && self.y < oy1 && other.y < y1
    }
}

/// Clamps a zoom factor to `[MIN_ZOOM, MAX_ZOOM]`.
pub fn clamp_zoom(zoom: f32) -> f32 {
    if !zoom.is_finite() {
        1.0
    } else {
        zoom.clamp(MIN_ZOOM, MAX_ZOOM)
    }
}

/// Computes the centered, aspect-ratio-preserving cell rectangle for an image of
/// `(img_w, img_h)` pixels placed inside `area` on a terminal with `cell` pixel geometry.
///
/// - At `zoom == 1.0`, the image fits inside `area` without upscaling beyond native pixels.
/// - At `zoom < 1.0`, the fitted image shrinks proportionally.
/// - At `zoom > 1.0`, small images scale up (clamped to `area` so the image never overflows its pane).
pub fn fit_image_rect(
    img_w: u32,
    img_h: u32,
    area: CellRect,
    cell: TerminalCellSize,
    zoom: f32,
) -> CellRect {
    if img_w == 0 || img_h == 0 || area.is_empty() {
        return CellRect::new(area.x, area.y, 0, 0);
    }

    let cell_w = cell.cell_width_px.max(1.0);
    let cell_h = cell.cell_height_px.max(1.0);
    let max_px_w = area.width as f64 * cell_w;
    let max_px_h = area.height as f64 * cell_h;

    let img_wf = img_w as f64;
    let img_hf = img_h as f64;
    let zoom = clamp_zoom(zoom) as f64;

    let fit_scale = (max_px_w / img_wf).min(max_px_h / img_hf);
    let target_scale = if zoom <= 1.0 {
        fit_scale.min(1.0) * zoom
    } else {
        (fit_scale.min(1.0) * zoom).min(fit_scale)
    };

    let disp_px_w = img_wf * target_scale;
    let disp_px_h = img_hf * target_scale;

    let disp_cols = ((disp_px_w / cell_w).round() as u16).max(1).min(area.width);
    let disp_rows = ((disp_px_h / cell_h).round() as u16)
        .max(1)
        .min(area.height);

    let offset_x = (area.width.saturating_sub(disp_cols)) / 2;
    let offset_y = (area.height.saturating_sub(disp_rows)) / 2;

    CellRect::new(
        area.x.saturating_add(offset_x),
        area.y.saturating_add(offset_y),
        disp_cols,
        disp_rows,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_aspect_ratio_and_centers_inside_area() {
        let cell = TerminalCellSize {
            cell_width_px: 10.0,
            cell_height_px: 20.0,
            cols: 100,
            rows: 40,
        };
        let area = CellRect::new(0, 0, 80, 30);

        // 400x400 square image -> 40 cols x 20 rows (400px x 400px), centered in 80x30
        let rect = fit_image_rect(400, 400, area, cell, 1.0);
        assert_eq!(rect, CellRect::new(20, 5, 40, 20));

        // Wide 2000x500 image -> limited by area width (800px = 80 cols) -> height 200px = 10 rows
        let wide = fit_image_rect(2000, 500, area, cell, 1.0);
        assert_eq!(wide, CellRect::new(0, 10, 80, 10));

        // Zoom out to 50% shrinks 40x20 -> 20x10 centered
        let zoomed_out = fit_image_rect(400, 400, area, cell, 0.5);
        assert_eq!(zoomed_out, CellRect::new(30, 10, 20, 10));

        // Zoom in to 200% on a small 200x200 image scales from 20x10 to 40x20 (clamped to area)
        let small = fit_image_rect(200, 200, area, cell, 1.0);
        assert_eq!(small, CellRect::new(30, 10, 20, 10));
        let zoomed_in = fit_image_rect(200, 200, area, cell, 2.0);
        assert_eq!(zoomed_in, CellRect::new(20, 5, 40, 20));

        // Never overflows area even at max zoom
        let max_zoom = fit_image_rect(400, 400, area, cell, MAX_ZOOM);
        assert!(max_zoom.width <= area.width);
        assert!(max_zoom.height <= area.height);
        assert!(max_zoom.x >= area.x);
        assert!(max_zoom.y >= area.y);
    }

    #[test]
    fn detects_rect_intersections() {
        let a = CellRect::new(10, 5, 20, 10);
        assert!(a.intersects(CellRect::new(25, 10, 10, 10)));
        assert!(!a.intersects(CellRect::new(30, 5, 10, 10)));
        assert!(!a.intersects(CellRect::new(10, 15, 20, 5)));
        assert!(!a.intersects(CellRect::new(10, 5, 0, 5)));
    }
}
