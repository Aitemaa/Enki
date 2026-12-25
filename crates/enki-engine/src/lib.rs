//! Pure-Rust linear-`f32` non-destructive photo engine for Enki Darkroom.

mod analysis;
mod auto;
mod effects;
mod filter;
mod geometry;
mod heal;
mod image;
mod mask;
mod math;
mod optics;
mod render;
mod tone;

use enki_core::color::linear_to_srgb;
use enki_core::lut::Lut3D;
use enki_core::recipe::EditRecipe;

pub use auto::{auto_tone, auto_white_balance};
pub use effects::OutputGamut;
pub use geometry::{ViewMap, geometry_output_dims};
pub use heal::suggest_offset;
pub use image::{
    Level, LinearBuffer, SourceData, SourceImage, SourceSpace, WorkingImage, downscale,
};
pub use optics::estimate_ca;
pub use render::{
    ExportFrame, ExportPixels, ExportSettings, RegionView, RenderCache, export_dims, render_export,
    render_preview, render_region, render_thumbnail,
};

use tone::{Chunk, N, Tone};

/// 256-bin RGB histogram accumulated during output transform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Histogram256 {
    pub r: [u32; 256],
    pub g: [u32; 256],
    pub b: [u32; 256],
    pub shadow_clipped: u64,
    pub highlight_clipped: u64,
}

impl Default for Histogram256 {
    fn default() -> Self {
        Self {
            r: [0; 256],
            g: [0; 256],
            b: [0; 256],
            shadow_clipped: 0,
            highlight_clipped: 0,
        }
    }
}

impl Histogram256 {
    pub(crate) fn merge(&mut self, other: &Self) {
        for i in 0..256 {
            self.r[i] += other.r[i];
            self.g[i] += other.g[i];
            self.b[i] += other.b[i];
        }
        self.shadow_clipped += other.shadow_clipped;
        self.highlight_clipped += other.highlight_clipped;
    }

    /// Maximum bin count across interior bins (`4..252`) to keep histogram graphs legible.
    pub fn peak_interior(&self) -> u32 {
        let mut peak = 1_u32;
        for i in 4..252 {
            peak = peak.max(self.r[i]).max(self.g[i]).max(self.b[i]);
        }
        peak
    }
}

/// Rendered 8-bit sRGB RGBA frame + live histogram.
#[derive(Debug, Clone)]
pub struct RenderedFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub histogram: Histogram256,
}

/// Options controlling interactive rendering.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RenderFlags {
    /// Use the smaller fast-drag proxy during continuous pointer drag.
    pub fast_drag: bool,
    /// Overlay blue (shadow clip) and red (highlight clip) pixels (`J`).
    pub show_clipping: bool,
    /// Skip the crop rectangle while the crop frame is being edited.
    pub ignore_crop: bool,
    /// Render the unedited source with geometry only (Before comparison `\`).
    pub bypass_edits: bool,
    /// Tint the given mask's coverage red.
    pub mask_overlay: Option<usize>,
    /// Show that mask as white on black instead of tinting the photo.
    pub mask_alpha: bool,
    /// Show the sharpening edge mask instead of the photo.
    pub sharpen_mask: bool,
}

/// Evaluates the global tone & color stage for a single linear RGB pixel.
pub fn eval_global_tone_color_linear(rgb: [f32; 3], recipe: &EditRecipe) -> [f32; 3] {
    Tone::new(recipe, &[], None, [1.0; 3]).eval_one(rgb)
}

/// Converts an 8-bit sRGB pixel through the tone stage and back to sRGB u8.
pub fn eval_pixel_srgb8(rgb: [u8; 3], recipe: &EditRecipe) -> [u8; 3] {
    let lin = rgb.map(|v| math::SRGB8_LIN[v as usize]);
    eval_global_tone_color_linear(lin, recipe)
        .map(|v| (linear_to_srgb(v) * 255.0).round().clamp(0.0, 255.0) as u8)
}

/// Bakes the global color pipeline into a standard `.cube` 3D LUT (e.g. size 33).
pub fn bake_cube_lut(
    title: impl Into<String>,
    size: usize,
    recipe: &EditRecipe,
    active_lut: Option<&Lut3D>,
) -> Lut3D {
    let tone = Tone::new(recipe, &[], active_lut, [1.0; 3]);
    let mut inputs = Vec::with_capacity(size * size * size);
    Lut3D::from_fn("", size, |rgb| {
        inputs.push(rgb);
        rgb
    });
    let mut outputs = Vec::with_capacity(inputs.len());
    for part in inputs.chunks(N) {
        let mut c = Chunk::new(0);
        for (i, p) in part.iter().enumerate() {
            c.r[i] = math::srgb_decode(p[0]);
            c.g[i] = math::srgb_decode(p[1]);
            c.b[i] = math::srgb_decode(p[2]);
        }
        tone.eval(&mut c);
        outputs.extend((0..part.len()).map(|i| {
            [
                math::srgb_encode(c.r[i]),
                math::srgb_encode(c.g[i]),
                math::srgb_encode(c.b[i]),
            ]
        }));
    }
    let mut next = outputs.into_iter();
    Lut3D::from_fn(title, size, |rgb| next.next().unwrap_or(rgb))
}

/// Average pre-tone linear color around a source-space point.
pub fn sample_linear(image: &WorkingImage, p: [f32; 2]) -> [f32; 3] {
    let b = &image.proxy;
    let long = b.width.max(b.height) as f32;
    let mut acc = [0.0; 3];
    let mut n = 0.0;
    for dy in -2..=2 {
        for dx in -2..=2 {
            let x = p[0] * long - 0.5 + dx as f32;
            let y = p[1] * long - 0.5 + dy as f32;
            if let Some(v) = Level::Linear(b).sample(x, y) {
                (0..3).for_each(|c| acc[c] += v[c]);
                n += 1.0;
            }
        }
    }
    acc.map(|v| v / f32::max(n, 1.0))
}

#[cfg(test)]
mod tests;
