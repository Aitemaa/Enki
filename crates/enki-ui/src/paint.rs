//! Logical-pixel drawing primitives over `tiny-skia`, plus hit-region recording.

use enki_core::color::hsv_to_srgb;
use enki_core::theme::{Palette, Rgba8};
use tiny_skia::{
    Color, FillRule, GradientStop, LinearGradient, Paint, Path, PathBuilder, PixmapMut, Point,
    Rect as SkiaRect, SpreadMode, Stroke, Transform,
};

use crate::icons::{Icon, draw_icon};
use crate::state::{HitRegion, HitTarget};
pub use crate::text::FontWeight;
use crate::text::TextRenderer;

pub const WHITE: Rgba8 = Rgba8::rgb(255, 255, 255);
pub const CH_RED: Rgba8 = Rgba8::rgb(0xE8, 0x45, 0x45);
pub const CH_GREEN: Rgba8 = Rgba8::rgb(0x4E, 0xC2, 0x6E);
pub const CH_BLUE: Rgba8 = Rgba8::rgb(0x4D, 0x8E, 0xF0);

/// Logical-pixel rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Area {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn cx(&self) -> f32 {
        self.x + self.w * 0.5
    }

    pub fn cy(&self) -> f32 {
        self.y + self.h * 0.5
    }

    pub fn inset(self, d: f32) -> Self {
        Self::new(self.x + d, self.y + d, self.w - 2.0 * d, self.h - 2.0 * d)
    }

    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.right() && py >= self.y && py <= self.bottom()
    }

    pub fn intersect(self, o: Self) -> Self {
        let x = self.x.max(o.x);
        let y = self.y.max(o.y);
        Self::new(
            x,
            y,
            (self.right().min(o.right()) - x).max(0.0),
            (self.bottom().min(o.bottom()) - y).max(0.0),
        )
    }
}

impl From<crate::Rect> for Area {
    fn from(r: crate::Rect) -> Self {
        Self::new(r.x as f32, r.y as f32, r.w as f32, r.h as f32)
    }
}

pub fn with_alpha(c: Rgba8, a: u8) -> Rgba8 {
    Rgba8 { a, ..c }
}

fn to_color(c: Rgba8) -> Color {
    Color::from_rgba8(c.r, c.g, c.b, c.a)
}

fn solid(c: Rgba8) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(to_color(c));
    paint.anti_alias = true;
    paint
}

/// One frame's drawing context: logical coordinates in, physical pixels out.
pub struct Ui<'a, 'p> {
    pub pm: &'a mut PixmapMut<'p>,
    pub text: &'a mut TextRenderer,
    pub s: f32,
    pub pal: &'static Palette,
    pub hits: &'a mut Vec<HitRegion>,
    pub hovered: Option<HitTarget>,
    /// Limits hit regions (not pixels) to a scroll viewport.
    pub clip: Option<Area>,
}

impl Ui<'_, '_> {
    pub fn hit(&mut self, area: Area, target: HitTarget) {
        let area = self.clip.map_or(area, |c| area.intersect(c));
        if area.w > 0.0 && area.h > 0.0 {
            self.hits.push(HitRegion { area, target });
        }
    }

    pub fn is_hovered(&self, target: HitTarget) -> bool {
        self.hovered == Some(target)
    }

    pub fn clear(&mut self, c: Rgba8) {
        self.pm.fill(to_color(c));
    }

    /// Pixel-snapped axis-aligned fill.
    pub fn rect(&mut self, a: Area, c: Rgba8) {
        let s = self.s;
        let x0 = (a.x * s).round();
        let y0 = (a.y * s).round();
        let x1 = (a.right() * s).round().max(x0 + 1.0);
        let y1 = (a.bottom() * s).round().max(y0 + 1.0);
        if a.w <= 0.0 || a.h <= 0.0 {
            return;
        }
        if let Some(r) = SkiaRect::from_ltrb(x0, y0, x1, y1) {
            let mut paint = solid(c);
            paint.anti_alias = false;
            self.pm.fill_rect(r, &paint, Transform::identity(), None);
        }
    }

    pub fn hline(&mut self, x: f32, y: f32, w: f32) {
        self.rect(Area::new(x, y, w, 1.0), self.pal.line);
    }

    fn rounded(&self, a: Area, r: f32) -> Option<Path> {
        let s = self.s;
        let (x, y, w, h) = (a.x * s, a.y * s, a.w * s, a.h * s);
        let r = (r * s).min(w * 0.5).min(h * 0.5).max(0.0);
        let mut pb = PathBuilder::new();
        pb.move_to(x + r, y);
        pb.line_to(x + w - r, y);
        pb.quad_to(x + w, y, x + w, y + r);
        pb.line_to(x + w, y + h - r);
        pb.quad_to(x + w, y + h, x + w - r, y + h);
        pb.line_to(x + r, y + h);
        pb.quad_to(x, y + h, x, y + h - r);
        pb.line_to(x, y + r);
        pb.quad_to(x, y, x + r, y);
        pb.close();
        pb.finish()
    }

    pub fn fill_path(&mut self, path: Option<Path>, c: Rgba8) {
        if let Some(p) = path {
            let t = Transform::identity();
            self.pm.fill_path(&p, &solid(c), FillRule::Winding, t, None);
        }
    }

    pub fn stroke_path(&mut self, path: Option<Path>, c: Rgba8, width: f32) {
        if let Some(p) = path {
            let stroke = Stroke {
                width: width * self.s,
                line_cap: tiny_skia::LineCap::Round,
                line_join: tiny_skia::LineJoin::Round,
                ..Stroke::default()
            };
            self.pm
                .stroke_path(&p, &solid(c), &stroke, Transform::identity(), None);
        }
    }

    pub fn fill(&mut self, a: Area, r: f32, c: Rgba8) {
        let path = self.rounded(a, r);
        self.fill_path(path, c);
    }

    pub fn outline(&mut self, a: Area, r: f32, c: Rgba8, width: f32) {
        let path = self.rounded(a.inset(0.5 / self.s), r);
        self.stroke_path(path, c, width);
    }

    /// Filled rounded card with a hairline border.
    pub fn card(&mut self, a: Area, r: f32, bg: Rgba8, border: Rgba8) {
        self.fill(a, r, bg);
        self.outline(a, r, border, 1.0);
    }

    pub fn dot(&mut self, x: f32, y: f32, r: f32, c: Rgba8) {
        let path = PathBuilder::from_circle(x * self.s, y * self.s, r * self.s);
        self.fill_path(path, c);
    }

    pub fn ring(&mut self, x: f32, y: f32, r: f32, c: Rgba8, width: f32) {
        let path = PathBuilder::from_circle(x * self.s, y * self.s, r * self.s);
        self.stroke_path(path, c, width);
    }

    pub fn line(&mut self, a: [f32; 2], b: [f32; 2], c: Rgba8, width: f32) {
        self.polyline(&[a, b], false, c, width);
    }

    fn poly(&self, pts: &[[f32; 2]], closed: bool) -> Option<Path> {
        let mut pb = PathBuilder::new();
        for (i, p) in pts.iter().enumerate() {
            let (x, y) = (p[0] * self.s, p[1] * self.s);
            if !(x.abs() < 1e6 && y.abs() < 1e6) {
                return None;
            }
            if i == 0 {
                pb.move_to(x, y);
            } else {
                pb.line_to(x, y);
            }
        }
        if closed {
            pb.close();
        }
        pb.finish()
    }

    pub fn polyline(&mut self, pts: &[[f32; 2]], closed: bool, c: Rgba8, width: f32) {
        let path = self.poly(pts, closed);
        self.stroke_path(path, c, width);
    }

    pub fn polygon(&mut self, pts: &[[f32; 2]], c: Rgba8) {
        let path = self.poly(pts, true);
        self.fill_path(path, c);
    }

    /// White line with a dark halo, legible over any photo.
    pub fn overlay_line(&mut self, pts: &[[f32; 2]], closed: bool, width: f32) {
        self.polyline(pts, closed, Rgba8::rgba(0, 0, 0, 110), width + 1.6);
        self.polyline(pts, closed, Rgba8::rgba(255, 255, 255, 235), width);
    }

    pub fn overlay_pin(&mut self, p: [f32; 2], active: bool) {
        self.dot(p[0], p[1], 7.0, Rgba8::rgba(0, 0, 0, 110));
        self.dot(p[0], p[1], 5.6, WHITE);
        let fill = if active {
            self.pal.red
        } else {
            Rgba8::rgb(0x2B, 0x2B, 0x2B)
        };
        self.dot(p[0], p[1], 3.6, fill);
    }

    pub fn gradient(&mut self, a: Area, stops: &[Rgba8]) {
        let (x, y) = (a.x * self.s, a.y * self.s);
        let last = (stops.len().max(2) - 1) as f32;
        let stops = stops
            .iter()
            .enumerate()
            .map(|(i, &c)| GradientStop::new(i as f32 / last, to_color(c)))
            .collect();
        let shader = LinearGradient::new(
            Point::from_xy(x, y),
            Point::from_xy(x + a.w * self.s, y),
            stops,
            SpreadMode::Pad,
            Transform::identity(),
        );
        if let (Some(path), Some(shader)) = (self.rounded(a, a.h * 0.5), shader) {
            let paint = Paint {
                shader,
                anti_alias: true,
                ..Paint::default()
            };
            let t = Transform::identity();
            self.pm.fill_path(&path, &paint, FillRule::Winding, t, None);
        }
    }

    pub fn icon(&mut self, icon: Icon, x: f32, y: f32, size: f32, c: Rgba8) {
        let s = self.s;
        draw_icon(self.pm, icon, x * s, y * s, size * s, c, 1.75);
    }

    pub fn measure(&self, t: &str, weight: FontWeight, size: f32) -> f32 {
        self.text.measure(t, weight, size * self.s) / self.s
    }

    /// Text with its baseline at `y`; returns the advance width.
    pub fn label(&mut self, t: &str, x: f32, y: f32, w: FontWeight, size: f32, c: Rgba8) -> f32 {
        let s = self.s;
        self.text.draw(self.pm, t, x * s, y * s, w, size * s, c);
        self.measure(t, w, size)
    }

    pub fn label_right(&mut self, t: &str, x: f32, y: f32, w: FontWeight, size: f32, c: Rgba8) {
        let width = self.measure(t, w, size);
        self.label(t, x - width, y, w, size, c);
    }

    pub fn label_center(&mut self, t: &str, x: f32, y: f32, w: FontWeight, size: f32, c: Rgba8) {
        let width = self.measure(t, w, size);
        self.label(t, x - width * 0.5, y, w, size, c);
    }

    /// Left-aligned text shortened with an ellipsis to fit `max_w`; returns the drawn width.
    pub fn label_fit(
        &mut self,
        t: &str,
        (x, y): (f32, f32),
        max_w: f32,
        w: FontWeight,
        size: f32,
        c: Rgba8,
    ) -> f32 {
        if self.measure(t, w, size) <= max_w {
            return self.label(t, x, y, w, size, c);
        }
        let mut cut: String = t.to_string();
        while cut.pop().is_some() {
            let candidate = format!("{}...", cut.trim_end());
            if self.measure(&candidate, w, size) <= max_w {
                return self.label(&candidate, x, y, w, size, c);
            }
        }
        0.0
    }

    pub fn star(&mut self, cx: f32, cy: f32, r: f32, c: Rgba8) {
        let pts: Vec<[f32; 2]> = (0..10)
            .map(|i| {
                let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
                let k = if i % 2 == 0 { r } else { r * 0.42 };
                [cx + a.cos() * k, cy + a.sin() * k]
            })
            .collect();
        self.polygon(&pts, c);
    }

    /// Miniature split-E brand tile.
    pub fn brand_mark(&mut self, x: f32, y: f32, size: f32) {
        self.fill(Area::new(x, y, size, size), size * 0.22, self.pal.surface);
        let k = size / 1024.0;
        let at = |px: f32, py: f32| [x + px * k, y + py * k];
        let (text, red) = (self.pal.text, self.pal.red);
        let spine = [
            at(692.0, 268.0),
            at(332.0, 268.0),
            at(332.0, 756.0),
            at(692.0, 756.0),
        ];
        self.polyline(&spine, false, text, 78.0 * k);
        self.line(at(564.0, 512.0), at(648.0, 512.0), text, 78.0 * k);
        let diamond = [
            at(448.0, 452.0),
            at(508.0, 512.0),
            at(448.0, 572.0),
            at(388.0, 512.0),
        ];
        self.polygon(&diamond, red);
    }

    /// Smooth hue/saturation disc for the grading wheels.
    pub fn color_disc(&mut self, cx: f32, cy: f32, r: f32) {
        let (cx, cy, r) = (cx * self.s, cy * self.s, r * self.s);
        let (pw, ph) = (self.pm.width() as i32, self.pm.height() as i32);
        let x0 = ((cx - r - 1.5) as i32).max(0);
        let y0 = ((cy - r - 1.5) as i32).max(0);
        let x1 = ((cx + r + 2.5) as i32).min(pw);
        let y1 = ((cy + r + 2.5) as i32).min(ph);
        let light = self.pal.panel.r > 128;
        let (center, rim) = if light { (0.88, 0.84) } else { (0.24, 0.72) };
        let data = self.pm.data_mut();
        for py in y0..y1 {
            for px in x0..x1 {
                let (dx, dy) = (px as f32 + 0.5 - cx, py as f32 + 0.5 - cy);
                let dist = dx.hypot(dy);
                let cov = (r + 0.5 - dist).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    continue;
                }
                let radial = (dist / r).min(1.0);
                let hue = (-dy).atan2(dx).to_degrees().rem_euclid(360.0);
                let hsv = hsv_to_srgb(hue, radial.powf(0.85) * 0.82, rim);
                let mix = radial.powf(0.75);
                let i = (py as usize * pw as usize + px as usize) * 4;
                for (c, v) in hsv.iter().enumerate() {
                    let v = (center * (1.0 - mix) + v * mix) * 255.0;
                    data[i + c] = (data[i + c] as f32 * (1.0 - cov) + v * cov + 0.5) as u8;
                }
                data[i + 3] = 255;
            }
        }
    }
}
