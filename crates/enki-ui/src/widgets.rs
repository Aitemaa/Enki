//! Reusable darkroom controls: sliders, buttons, segments, chips, and text fields.

use enki_core::color::hsv_to_srgb;
use enki_core::slider::{SliderId, SliderTrackStyle};
use enki_core::theme::Rgba8;

use crate::icons::Icon;
use crate::paint::{Area, FontWeight, Ui, WHITE};
use crate::state::{DarkroomState, HitTarget, TextTarget};

pub const SLIDER_H: f32 = 37.0;

/// One option in a segmented control.
pub struct Segment<'a> {
    pub label: &'a str,
    pub target: HitTarget,
    pub active: bool,
    /// Shows the red "has edits" dot.
    pub modified: bool,
}

impl<'a> Segment<'a> {
    pub fn new(label: &'a str, target: HitTarget, active: bool) -> Self {
        Self {
            label,
            target,
            active,
            modified: false,
        }
    }

    pub fn modified(mut self, on: bool) -> Self {
        self.modified = on;
        self
    }
}

impl Ui<'_, '_> {
    pub fn heading(&mut self, t: &str, x: f32, y: f32) {
        self.label(t, x, y + 8.5, FontWeight::SemiBold, 10.0, self.pal.muted);
    }

    pub fn note(&mut self, t: &str, x: f32, y: f32) {
        self.label(t, x, y + 9.0, FontWeight::Regular, 10.3, self.pal.muted);
    }

    /// Equal-width row of mutually exclusive or toggle pills.
    pub fn segments(&mut self, a: Area, items: &[Segment<'_>]) {
        let gap = 5.0;
        let n = items.len().max(1) as f32;
        let w = (a.w - gap * (n - 1.0)) / n;
        for (i, it) in items.iter().enumerate() {
            let cell = Area::new(a.x + i as f32 * (w + gap), a.y, w, a.h);
            self.pill(cell, it);
        }
    }

    pub fn pill(&mut self, cell: Area, it: &Segment<'_>) {
        let pal = self.pal;
        let hov = self.is_hovered(it.target);
        let bg = match (it.active, hov) {
            (true, _) => pal.lit,
            (_, true) => pal.surface_2,
            _ => pal.surface,
        };
        self.fill(cell, 7.5, bg);
        let fg = if it.active { pal.on_lit } else { pal.text };
        let size = if cell.w < 46.0 { 10.0 } else { 10.8 };
        self.label_center(
            it.label,
            cell.cx(),
            cell.cy() + 3.9,
            FontWeight::Medium,
            size,
            fg,
        );
        if it.modified {
            self.dot(cell.right() - 6.5, cell.y + 6.5, 2.0, pal.red);
        }
        self.hit(cell, it.target);
    }

    /// Wrapping grid of pills with `cols` per row; returns the used height.
    pub fn pill_grid(&mut self, x: f32, y: f32, w: f32, cols: usize, items: &[Segment<'_>]) -> f32 {
        let (gap, h) = (5.0, 26.0);
        let cw = (w - gap * (cols as f32 - 1.0)) / cols as f32;
        for (i, it) in items.iter().enumerate() {
            let (c, r) = ((i % cols) as f32, (i / cols) as f32);
            self.pill(Area::new(x + c * (cw + gap), y + r * (h + gap), cw, h), it);
        }
        items.len().div_ceil(cols) as f32 * (h + gap)
    }

    pub fn button(&mut self, a: Area, label: &str, target: HitTarget, danger: bool) {
        let pal = self.pal;
        let hov = self.is_hovered(target);
        let (bg, fg) = match (danger, hov) {
            (true, true) => (pal.red, WHITE),
            (true, false) => (pal.surface, pal.red_text),
            (false, true) => (pal.surface_2, pal.text),
            _ => (pal.surface, pal.text),
        };
        self.card(a, 9.0, bg, pal.line);
        self.label_center(label, a.cx(), a.cy() + 4.0, FontWeight::Medium, 11.3, fg);
        self.hit(a, target);
    }

    pub fn icon_button(&mut self, a: Area, icon: Icon, target: HitTarget, active: bool) {
        let pal = self.pal;
        let hov = self.is_hovered(target);
        let bg = match (active, hov) {
            (true, _) => pal.lit,
            (_, true) => pal.surface_2,
            _ => pal.surface,
        };
        self.card(a, 8.0, bg, pal.line);
        let fg = if active { pal.on_lit } else { pal.text };
        let k = 15.0_f32.min(a.h - 8.0);
        self.icon(icon, a.cx() - k * 0.5, a.cy() - k * 0.5, k, fg);
        self.hit(a, target);
    }

    pub fn delete_button(&mut self, a: Area, target: HitTarget) {
        let pal = self.pal;
        let hov = self.is_hovered(target);
        self.fill(a, 7.0, if hov { pal.red } else { pal.surface });
        let c = if hov { WHITE } else { pal.muted };
        let (x, y, d) = (a.cx(), a.cy(), 3.4);
        self.line([x - d, y - d], [x + d, y + d], c, 1.5);
        self.line([x - d, y + d], [x + d, y - d], c, 1.5);
        self.hit(a, target);
    }

    /// Labelled on/off switch filling the row.
    pub fn toggle(&mut self, a: Area, label: &str, on: bool, target: HitTarget) {
        let pal = self.pal;
        let hov = self.is_hovered(target);
        let fg = if on || hov { pal.text } else { pal.muted };
        self.label(label, a.x, a.cy() + 4.0, FontWeight::Medium, 11.0, fg);
        let track = Area::new(a.right() - 28.0, a.cy() - 8.0, 28.0, 16.0);
        self.fill(track, 8.0, if on { pal.lit } else { pal.surface_2 });
        let knob = if on {
            track.right() - 8.0
        } else {
            track.x + 8.0
        };
        self.dot(
            knob,
            track.cy(),
            5.4,
            if on { pal.on_lit } else { pal.muted },
        );
        self.hit(a, target);
    }

    /// Single-line text field; shows the live buffer and caret while focused.
    pub fn field(&mut self, a: Area, value: &str, state: &DarkroomState, target: TextTarget) {
        let pal = self.pal;
        let edit = state.text_edit.as_ref().filter(|e| e.target == target);
        self.card(
            a,
            7.0,
            pal.surface,
            if edit.is_some() { pal.lit } else { pal.line },
        );
        let shown = edit.map_or(value, |e| e.text.as_str());
        let y = a.cy() + 4.0;
        let mut tail = shown;
        while self.measure(tail, FontWeight::Medium, 11.0) > a.w - 20.0 && !tail.is_empty() {
            let mut it = tail.chars();
            it.next();
            tail = it.as_str();
        }
        let w = self.label(tail, a.x + 9.0, y, FontWeight::Medium, 11.0, pal.text);
        if edit.is_some() {
            let caret = Area::new(a.x + 10.0 + w, a.cy() - 7.0, 1.2, 14.0);
            self.rect(caret, pal.red);
        }
        self.hit(a, HitTarget::EditText(target));
    }

    /// Full slider row (label, readout, track); returns the row height.
    pub fn slider(&mut self, state: &DarkroomState, id: SliderId, x: f32, y: f32, w: f32) -> f32 {
        let pal = self.pal;
        let spec = id.spec();
        let val = state.slider_value(id);
        let modified = (val - spec.default).abs() > 1e-3;
        let hot = [
            HitTarget::Slider(id),
            HitTarget::SliderLabel(id),
            HitTarget::SliderValue(id),
        ]
        .contains(&self.hovered.unwrap_or(HitTarget::Canvas));

        let fg = if modified || hot { pal.text } else { pal.muted };
        let lw = self.label(spec.label, x, y + 11.0, FontWeight::Medium, 11.3, fg);
        if modified {
            self.dot(x + lw + 6.0, y + 7.5, 2.1, pal.red);
        }
        let editing = state
            .text_edit
            .as_ref()
            .filter(|e| e.target == TextTarget::Slider(id));
        let value_area = Area::new(x + w - 58.0, y - 3.0, 58.0, 18.0);
        if let Some(e) = editing {
            self.card(value_area, 5.0, pal.surface, pal.lit);
            let right = value_area.right() - 7.0;
            self.label_right(&e.text, right, y + 10.5, FontWeight::Medium, 10.8, pal.text);
            self.rect(Area::new(right + 1.5, y, 1.2, 12.0), pal.red);
        } else {
            let c = if modified || self.is_hovered(HitTarget::SliderValue(id)) {
                pal.text
            } else {
                pal.muted
            };
            let shown = state.format_slider(id);
            self.label_right(&shown, x + w, y + 11.0, FontWeight::Medium, 10.8, c);
        }

        let track = Area::new(x, y + 23.5, w, 3.0);
        let norm = id.value_to_norm(val);
        let zero = id.value_to_norm(spec.default);
        let dim = |r, g, b| Rgba8::rgb(r, g, b);
        match spec.style {
            SliderTrackStyle::TempBlueAmber => {
                self.gradient(track, &[dim(0x4A, 0x8B, 0xD6), dim(0xDF, 0x9C, 0x45)]);
            }
            SliderTrackStyle::TintGreenMagenta => {
                self.gradient(track, &[dim(0x52, 0xB3, 0x6A), dim(0xC8, 0x58, 0xB2)]);
            }
            SliderTrackStyle::HueSpectrum => {
                let center = match id {
                    SliderId::HslHue(ch) => {
                        let [r, g, b] = ch.swatch_rgb();
                        rgb_hue(r, g, b)
                    }
                    _ => 180.0,
                };
                let span = if matches!(id, SliderId::HslHue(_)) {
                    34.0
                } else {
                    180.0
                };
                let stops: Vec<Rgba8> = (-3..=3)
                    .map(|i| {
                        let c = hsv_to_srgb(center + i as f32 / 3.0 * span, 0.62, 0.84);
                        let [r, g, b] = c.map(|v| (v * 255.0) as u8);
                        Rgba8::rgb(r, g, b)
                    })
                    .collect();
                self.gradient(track, &stops);
            }
            SliderTrackStyle::Luminance => {
                self.gradient(track, &[dim(0x2A, 0x2A, 0x2A), dim(0xC9, 0xC8, 0xC4)]);
            }
            _ => {
                self.fill(track, 1.5, pal.surface_2);
                let (x0, x1) = (x + zero.min(norm) * w, x + zero.max(norm) * w);
                if x1 - x0 > 1.0 {
                    self.fill(Area::new(x0, track.y, x1 - x0, 3.0), 1.5, pal.lit);
                }
            }
        }
        if spec.min < 0.0 && spec.max > 0.0 {
            let tick = Area::new(x + zero * w - 0.5, track.y - 2.0, 1.0, 7.0);
            self.rect(tick, pal.line_strong);
        }
        let (tx, ty) = (x + norm * w, track.cy());
        let r = if hot { 6.3 } else { 5.5 };
        self.dot(tx, ty, r + 1.5, pal.panel);
        self.dot(tx, ty, r, pal.lit);

        self.hit(Area::new(x, y + 14.0, w, 21.0), HitTarget::Slider(id));
        let label_w = (lw + 14.0).min(w - 62.0);
        self.hit(
            Area::new(x, y - 2.0, label_w, 16.0),
            HitTarget::SliderLabel(id),
        );
        self.hit(value_area, HitTarget::SliderValue(id));
        SLIDER_H
    }
}

fn rgb_hue(r: u8, g: u8, b: u8) -> f32 {
    let [r, g, b] = [r, g, b].map(|v| v as f32);
    let max = r.max(g).max(b);
    let d = max - r.min(g).min(b);
    if d <= 0.0 {
        return 0.0;
    }
    let h = if max == r {
        (g - b) / d
    } else if max == g {
        2.0 + (b - r) / d
    } else {
        4.0 + (r - g) / d
    };
    (h * 60.0).rem_euclid(360.0)
}
