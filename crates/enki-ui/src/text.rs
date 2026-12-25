//! Embedded Archivo typography rasterizer with glyph coverage caching for `tiny-skia`.

use std::collections::HashMap;

use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use enki_core::theme::Rgba8;
use tiny_skia::PixmapMut;

static ARCHIVO_REGULAR: &[u8] = include_bytes!("../../../assets/fonts/Archivo-Regular.ttf");
static ARCHIVO_MEDIUM: &[u8] = include_bytes!("../../../assets/fonts/Archivo-Medium.ttf");
static ARCHIVO_SEMIBOLD: &[u8] =
    include_bytes!("../../../assets/fonts/ArchivoSemiExpanded-SemiBold.ttf");

/// Font weight selector matching K·A·R·E·L·I suite Archivo embeds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FontWeight {
    Regular,
    Medium,
    SemiBold,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct GlyphKey {
    weight: FontWeight,
    size_tenths: u16,
    ch: char,
    /// Horizontal subpixel offset in quarter pixels.
    phase: u8,
}

struct RasterGlyph {
    offset_x: i32,
    offset_y: i32,
    width: usize,
    height: usize,
    advance: f32,
    alpha: Vec<u8>,
}

/// Embedded Archivo font bundle + CPU glyph coverage cache.
pub struct TextRenderer {
    regular: FontRef<'static>,
    medium: FontRef<'static>,
    semibold: FontRef<'static>,
    cache: HashMap<GlyphKey, RasterGlyph>,
}

impl Default for TextRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl TextRenderer {
    pub fn new() -> Self {
        Self {
            regular: FontRef::try_from_slice(ARCHIVO_REGULAR).expect("embedded Archivo-Regular"),
            medium: FontRef::try_from_slice(ARCHIVO_MEDIUM).expect("embedded Archivo-Medium"),
            semibold: FontRef::try_from_slice(ARCHIVO_SEMIBOLD)
                .expect("embedded ArchivoSemiExpanded-SemiBold"),
            cache: HashMap::with_capacity(512),
        }
    }

    fn font(&self, weight: FontWeight) -> &FontRef<'static> {
        match weight {
            FontWeight::Regular => &self.regular,
            FontWeight::Medium => &self.medium,
            FontWeight::SemiBold => &self.semibold,
        }
    }

    /// Measures logical pixel width of `text` at `size_px` (physical pixel size).
    pub fn measure(&self, text: &str, weight: FontWeight, size_px: f32) -> f32 {
        let font = self.font(weight);
        let scaled = font.as_scaled(PxScale::from(size_px));
        let mut width = 0.0_f32;
        let mut prev = None;
        for ch in text.chars() {
            let gid = font.glyph_id(ch);
            if let Some(p) = prev {
                width += scaled.kern(p, gid);
            }
            width += scaled.h_advance(gid);
            prev = Some(gid);
        }
        width
    }

    /// Draws `text` with left-baseline at `(x, baseline_y)` in physical pixels.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        pixmap: &mut PixmapMut<'_>,
        text: &str,
        x: f32,
        baseline_y: f32,
        weight: FontWeight,
        size_px: f32,
        color: Rgba8,
    ) {
        let size_tenths = (size_px * 10.0).round().clamp(40.0, 2000.0) as u16;
        let pw = pixmap.width() as i32;
        let ph = pixmap.height() as i32;
        let data = pixmap.data_mut();

        let mut cursor_x = x;
        let font_ref = self.font(weight).clone();
        let scaled = font_ref.as_scaled(PxScale::from(size_px));
        let mut prev = None;

        for ch in text.chars() {
            let gid = font_ref.glyph_id(ch);
            if let Some(p) = prev {
                cursor_x += scaled.kern(p, gid);
            }
            prev = Some(gid);

            let quarters = (cursor_x * 4.0).round() as i32;
            let phase = quarters.rem_euclid(4) as u8;
            let key = GlyphKey {
                weight,
                size_tenths,
                ch,
                phase,
            };
            let glyph = self.cache.entry(key).or_insert_with(|| {
                let shift = ab_glyph::point(phase as f32 * 0.25, 0.0);
                let g = gid.with_scale_and_position(PxScale::from(size_px), shift);
                let adv = scaled.h_advance(gid);
                if let Some(outlined) = font_ref.outline_glyph(g) {
                    let bounds = outlined.px_bounds();
                    let w = bounds.width().ceil().max(0.0) as usize;
                    let h = bounds.height().ceil().max(0.0) as usize;
                    let mut alpha = vec![0u8; w * h];
                    outlined.draw(|gx, gy, cov| {
                        let ix = gx as usize;
                        let iy = gy as usize;
                        if ix < w && iy < h {
                            alpha[iy * w + ix] = (cov.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                        }
                    });
                    RasterGlyph {
                        offset_x: bounds.min.x.floor() as i32,
                        offset_y: bounds.min.y.floor() as i32,
                        width: w,
                        height: h,
                        advance: adv,
                        alpha,
                    }
                } else {
                    RasterGlyph {
                        offset_x: 0,
                        offset_y: 0,
                        width: 0,
                        height: 0,
                        advance: adv,
                        alpha: Vec::new(),
                    }
                }
            });

            if glyph.width > 0 && glyph.height > 0 {
                let gx0 = quarters.div_euclid(4) + glyph.offset_x;
                let gy0 = baseline_y.round() as i32 + glyph.offset_y;
                blend_glyph(data, pw, ph, gx0, gy0, glyph, color);
            }
            cursor_x += glyph.advance;
        }
    }

    /// Draws right-aligned text ending at `right_x`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_right(
        &mut self,
        pixmap: &mut PixmapMut<'_>,
        text: &str,
        right_x: f32,
        baseline_y: f32,
        weight: FontWeight,
        size_px: f32,
        color: Rgba8,
    ) {
        let w = self.measure(text, weight, size_px);
        self.draw(
            pixmap,
            text,
            right_x - w,
            baseline_y,
            weight,
            size_px,
            color,
        );
    }

    /// Draws horizontally centered text around `center_x`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_center(
        &mut self,
        pixmap: &mut PixmapMut<'_>,
        text: &str,
        center_x: f32,
        baseline_y: f32,
        weight: FontWeight,
        size_px: f32,
        color: Rgba8,
    ) {
        let w = self.measure(text, weight, size_px);
        self.draw(
            pixmap,
            text,
            center_x - w * 0.5,
            baseline_y,
            weight,
            size_px,
            color,
        );
    }
}

/// Blends a rasterized glyph into a premultiplied-alpha `tiny-skia` RGBA buffer.
fn blend_glyph(
    data: &mut [u8],
    pw: i32,
    ph: i32,
    gx0: i32,
    gy0: i32,
    glyph: &RasterGlyph,
    color: Rgba8,
) {
    let base_a = color.a as u32;
    for ry in 0..glyph.height {
        let py = gy0 + ry as i32;
        if py < 0 || py >= ph {
            continue;
        }
        let row_src = ry * glyph.width;
        let row_dst = (py as usize) * (pw as usize);
        for rx in 0..glyph.width {
            let px = gx0 + rx as i32;
            if px < 0 || px >= pw {
                continue;
            }
            let cov = glyph.alpha[row_src + rx] as u32;
            if cov == 0 {
                continue;
            }
            let a = (cov * base_a + 127) / 255;
            if a == 0 {
                continue;
            }
            let inv_a = 255 - a;
            let idx = (row_dst + px as usize) * 4;
            let dr = data[idx] as u32;
            let dg = data[idx + 1] as u32;
            let db = data[idx + 2] as u32;
            let da = data[idx + 3] as u32;

            data[idx] = ((color.r as u32 * a + dr * inv_a + 127) / 255) as u8;
            data[idx + 1] = ((color.g as u32 * a + dg * inv_a + 127) / 255) as u8;
            data[idx + 2] = ((color.b as u32 * a + db * inv_a + 127) / 255) as u8;
            data[idx + 3] = (a + (da * inv_a + 127) / 255).min(255) as u8;
        }
    }
}
