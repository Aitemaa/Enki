//! Canvas viewport zoom, pan, fit-to-window, and screen/image coordinate mapping.

/// Interactive camera state for the central photo canvas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    /// Zoom multiplier (`1.0` = 100% native pixels; when `fit` is true, solved dynamically).
    pub zoom: f32,
    /// Pan offset in logical canvas pixels relative to centered image.
    pub pan_x: f32,
    pub pan_y: f32,
    /// If `true`, image automatically scales to fit the available canvas rect with padding.
    pub fit: bool,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            pan_x: 0.0,
            pan_y: 0.0,
            fit: true,
        }
    }
}

/// Placed image rectangle inside logical canvas coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlacedRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Viewport {
    pub const MIN_ZOOM: f32 = 0.05;
    pub const MAX_ZOOM: f32 = 16.0;

    pub fn fit_zoom(canvas_w: f32, canvas_h: f32, img_w: f32, img_h: f32, pad: f32) -> f32 {
        if img_w <= 0.0 || img_h <= 0.0 {
            return 1.0;
        }
        let avail_w = (canvas_w - pad * 2.0).max(32.0);
        let avail_h = (canvas_h - pad * 2.0).max(32.0);
        (avail_w / img_w)
            .min(avail_h / img_h)
            .clamp(Self::MIN_ZOOM, Self::MAX_ZOOM)
    }

    pub fn effective_zoom(&self, canvas_w: f32, canvas_h: f32, img_w: f32, img_h: f32) -> f32 {
        if self.fit {
            Self::fit_zoom(canvas_w, canvas_h, img_w, img_h, 24.0)
        } else {
            self.zoom.clamp(Self::MIN_ZOOM, Self::MAX_ZOOM)
        }
    }

    pub fn reset_fit(&mut self) {
        self.fit = true;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
    }

    /// Switches between fit and 100%, keeping the point under `cursor` in place.
    pub fn toggle_100(&mut self, cursor: [f32; 2], canvas: [f32; 2], img: [f32; 2]) {
        if self.fit || (self.zoom - 1.0).abs() > 0.02 {
            let now = self.effective_zoom(canvas[0], canvas[1], img[0], img[1]);
            self.zoom_at(
                1.0 / now,
                cursor[0],
                cursor[1],
                canvas[0],
                canvas[1],
                img[0],
                img[1],
            );
            self.zoom = 1.0;
        } else {
            self.reset_fit();
        }
    }

    /// Keeps part of the image inside the canvas whatever the pan.
    pub fn clamp_pan(&mut self, canvas_w: f32, canvas_h: f32, img_w: f32, img_h: f32) {
        let z = self.effective_zoom(canvas_w, canvas_h, img_w, img_h);
        let limit = |canvas: f32, img: f32| ((img * z - canvas) * 0.5 + 60.0).max(0.0);
        let (lx, ly) = (limit(canvas_w, img_w), limit(canvas_h, img_h));
        self.pan_x = self.pan_x.clamp(-lx, lx);
        self.pan_y = self.pan_y.clamp(-ly, ly);
    }

    /// Zooms around a cursor position `(cursor_x, cursor_y)` relative to canvas top-left.
    #[allow(clippy::too_many_arguments)]
    pub fn zoom_at(
        &mut self,
        factor: f32,
        cursor_x: f32,
        cursor_y: f32,
        canvas_w: f32,
        canvas_h: f32,
        img_w: f32,
        img_h: f32,
    ) {
        let old_zoom = self.effective_zoom(canvas_w, canvas_h, img_w, img_h);
        let new_zoom = (old_zoom * factor).clamp(Self::MIN_ZOOM, Self::MAX_ZOOM);
        let ratio = new_zoom / old_zoom;

        let cx = canvas_w * 0.5;
        let cy = canvas_h * 0.5;
        let dx = cursor_x - (cx + self.pan_x);
        let dy = cursor_y - (cy + self.pan_y);

        self.fit = false;
        self.zoom = new_zoom;
        self.pan_x += dx * (1.0 - ratio);
        self.pan_y += dy * (1.0 - ratio);
    }

    /// Computes where the rendered image appears inside canvas-local logical pixels.
    pub fn placed_rect(
        &self,
        canvas_x: f32,
        canvas_y: f32,
        canvas_w: f32,
        canvas_h: f32,
        img_w: f32,
        img_h: f32,
    ) -> PlacedRect {
        let z = self.effective_zoom(canvas_w, canvas_h, img_w, img_h);
        let w = img_w * z;
        let h = img_h * z;
        let x = canvas_x + (canvas_w - w) * 0.5 + self.pan_x;
        let y = canvas_y + (canvas_h - h) * 0.5 + self.pan_y;
        PlacedRect { x, y, w, h }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggling_100_percent_zooms_to_the_cursor_and_back() {
        let mut vp = Viewport::default();
        let (canvas, img) = ([1000.0, 800.0], [6000.0, 4000.0]);
        let before = vp.placed_rect(0.0, 0.0, 1000.0, 800.0, 6000.0, 4000.0);
        vp.toggle_100([300.0, 350.0], canvas, img);
        let after = vp.placed_rect(0.0, 0.0, 1000.0, 800.0, 6000.0, 4000.0);
        assert_eq!(after.w, 6000.0);
        let (u0, u1) = ((300.0 - before.x) / before.w, (300.0 - after.x) / after.w);
        assert!((u0 - u1).abs() < 1e-3);
        vp.pan_x = 1e9;
        vp.clamp_pan(1000.0, 800.0, 6000.0, 4000.0);
        assert!(vp.pan_x < 2600.0);
        vp.toggle_100([0.0, 0.0], canvas, img);
        assert!(vp.fit && vp.pan_x == 0.0);
    }

    #[test]
    fn zoom_at_center_keeps_pan_zero() {
        let mut vp = Viewport::default();
        vp.zoom_at(2.0, 500.0, 400.0, 1000.0, 800.0, 2000.0, 1000.0);
        assert!(!vp.fit);
        assert!(vp.pan_x.abs() < 1e-4);
        assert!(vp.pan_y.abs() < 1e-4);
    }
}
