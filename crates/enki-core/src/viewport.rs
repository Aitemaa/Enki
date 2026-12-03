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
    pub const MAX_ZOOM: f32 = 12.0;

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

    pub fn toggle_100(&mut self, canvas_w: f32, canvas_h: f32, img_w: f32, img_h: f32) {
        if self.fit || (self.zoom - 1.0).abs() > 0.02 {
            self.fit = false;
            self.zoom = 1.0;
            self.pan_x = 0.0;
            self.pan_y = 0.0;
        } else {
            self.zoom = Self::fit_zoom(canvas_w, canvas_h, img_w, img_h, 24.0);
            self.reset_fit();
        }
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
    fn zoom_at_center_keeps_pan_zero() {
        let mut vp = Viewport::default();
        vp.zoom_at(2.0, 500.0, 400.0, 1000.0, 800.0, 2000.0, 1000.0);
        assert!(!vp.fit);
        assert!(vp.pan_x.abs() < 1e-4);
        assert!(vp.pan_y.abs() < 1e-4);
    }
}
