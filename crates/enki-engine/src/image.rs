//! Source pixel stores, interactive proxies, and shared pixel buffers.

use std::sync::{Arc, OnceLock};

use enki_core::local::HealSpot;
use rayon::prelude::*;

use crate::analysis::Analysis;
use crate::heal::{self, Patch};
use crate::math::{SRGB8_LIN, SRGB16_LIN};

/// Linear `f32` RGB image used for real-time editing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LinearBuffer {
    pub width: u32,
    pub height: u32,
    /// Packed linear sRGB triplets `[r, g, b]`; out-of-gamut colors go negative.
    pub pixels: Vec<[f32; 3]>,
}

/// Compact sRGB-encoded source samples.
#[derive(Debug, Clone, PartialEq)]
pub enum SourceData {
    Rgb8(Vec<u8>),
    Rgb16(Vec<u16>),
}

/// Primaries the encoded source samples are stored in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SourceSpace {
    #[default]
    Srgb,
    DisplayP3,
}

pub const P3_TO_SRGB: [[f32; 3]; 3] = [
    [1.224_940_2, -0.224_940_18, 0.0],
    [-0.042_056_955, 1.042_057, 0.0],
    [-0.019_637_555, -0.078_636_05, 1.098_273_6],
];

pub const SRGB_TO_P3: [[f32; 3]; 3] = [
    [0.822_461_96, 0.177_538_04, 0.0],
    [0.033_194_2, 0.966_805_8, 0.0],
    [0.017_082_63, 0.072_397_44, 0.910_519_96],
];

#[inline(always)]
pub fn mat3(m: &[[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

/// Full-resolution decoded photo.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceImage {
    pub width: u32,
    pub height: u32,
    pub data: SourceData,
    pub space: SourceSpace,
}

/// Uniform linear-light access to either the source or a proxy.
#[derive(Clone, Copy)]
pub enum Level<'a> {
    Linear(&'a LinearBuffer),
    Source(&'a SourceImage),
}

impl Level<'_> {
    pub fn dims(&self) -> (u32, u32) {
        match self {
            Level::Linear(b) => (b.width, b.height),
            Level::Source(s) => (s.width, s.height),
        }
    }

    #[inline(always)]
    pub fn at(&self, i: usize) -> [f32; 3] {
        match self {
            Level::Linear(b) => b.pixels[i],
            Level::Source(s) => s.linear_at(i),
        }
    }

    /// Bilinear sample at pixel coordinates; `None` when clearly outside the frame.
    #[inline(always)]
    pub fn sample(&self, x: f32, y: f32) -> Option<[f32; 3]> {
        let (w, h) = self.dims();
        let (w, h) = (w as usize, h as usize);
        if !(x > -1.5 && y > -1.5 && x < w as f32 + 0.5 && y < h as f32 + 0.5) {
            return None;
        }
        let cx = x.clamp(0.0, (w - 1) as f32);
        let cy = y.clamp(0.0, (h - 1) as f32);
        let (x0, y0) = (cx as usize, cy as usize);
        let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
        let (fx, fy) = (cx - x0 as f32, cy - y0 as f32);
        let p00 = self.at(y0 * w + x0);
        let p10 = self.at(y0 * w + x1);
        let p01 = self.at(y1 * w + x0);
        let p11 = self.at(y1 * w + x1);
        Some(std::array::from_fn(|c| {
            let top = p00[c] + (p10[c] - p00[c]) * fx;
            let bot = p01[c] + (p11[c] - p01[c]) * fx;
            top + (bot - top) * fy
        }))
    }
}

impl SourceImage {
    pub fn is_16_bit(&self) -> bool {
        matches!(self.data, SourceData::Rgb16(_))
    }

    #[inline(always)]
    pub fn linear_at(&self, i: usize) -> [f32; 3] {
        let o = i * 3;
        let v = match &self.data {
            SourceData::Rgb8(d) => {
                let p = &d[o..o + 3];
                [
                    SRGB8_LIN[p[0] as usize],
                    SRGB8_LIN[p[1] as usize],
                    SRGB8_LIN[p[2] as usize],
                ]
            }
            SourceData::Rgb16(d) => {
                let p = &d[o..o + 3];
                [
                    SRGB16_LIN[p[0] as usize],
                    SRGB16_LIN[p[1] as usize],
                    SRGB16_LIN[p[2] as usize],
                ]
            }
        };
        match self.space {
            SourceSpace::Srgb => v,
            SourceSpace::DisplayP3 => mat3(&P3_TO_SRGB, v),
        }
    }

    pub fn bytes(&self) -> usize {
        match &self.data {
            SourceData::Rgb8(d) => d.len(),
            SourceData::Rgb16(d) => d.len() * 2,
        }
    }
}

/// Loaded photo: compact source plus prebuilt interactive proxies.
///
/// Heals are baked into the pixel stores in place; `patches` keep what they replaced.
#[derive(Debug, Clone)]
pub struct WorkingImage {
    pub source: Arc<SourceImage>,
    pub proxy: Arc<LinearBuffer>,
    pub fast_proxy: Option<Arc<LinearBuffer>>,
    analysis: Arc<OnceLock<Analysis>>,
    healed: Vec<HealSpot>,
    native_healed: bool,
    patches: Vec<Patch>,
    native_patches: Vec<Patch>,
    /// Bumped whenever the pixels change so render caches notice.
    pub(crate) generation: u64,
}

impl WorkingImage {
    pub const PROXY_MAX_EDGE: u32 = 2048;
    pub const FAST_PROXY_MAX_EDGE: u32 = 1024;

    pub fn new(source: SourceImage) -> Self {
        Self::from_shared(Arc::new(source))
    }

    pub fn from_shared(source: Arc<SourceImage>) -> Self {
        let proxy = downscale(Level::Source(&source), Self::PROXY_MAX_EDGE);
        let fast_proxy = (proxy.width.max(proxy.height) > Self::FAST_PROXY_MAX_EDGE)
            .then(|| Arc::new(downscale(Level::Linear(&proxy), Self::FAST_PROXY_MAX_EDGE)));
        Self {
            source,
            proxy: Arc::new(proxy),
            fast_proxy,
            analysis: Arc::new(OnceLock::new()),
            healed: Vec::new(),
            native_healed: false,
            patches: Vec::new(),
            native_patches: Vec::new(),
            generation: 0,
        }
    }

    pub fn from_rgb8(width: u32, height: u32, rgb: Vec<u8>) -> Self {
        Self::new(SourceImage {
            width,
            height,
            data: SourceData::Rgb8(rgb),
            space: SourceSpace::Srgb,
        })
    }

    pub fn width(&self) -> u32 {
        self.source.width
    }

    pub fn height(&self) -> u32 {
        self.source.height
    }

    pub(crate) fn smallest(&self) -> &LinearBuffer {
        self.fast_proxy.as_deref().unwrap_or(&self.proxy)
    }

    pub(crate) fn analysis(&self) -> &Analysis {
        self.analysis.get_or_init(|| Analysis::new(self.smallest()))
    }

    /// Makes the pixel stores reflect exactly `spots`; the native store only when asked.
    pub fn sync_heals(&mut self, spots: &[HealSpot], native: bool) {
        if self.healed != spots {
            let proxy = Arc::make_mut(&mut self.proxy);
            heal::restore(&mut self.patches, |p| p.write_linear(proxy));
            for s in spots {
                if let Some(p) = heal::apply_linear(proxy, s) {
                    self.patches.push(p);
                }
            }
            if self.fast_proxy.is_some() {
                let refreshed = downscale(Level::Linear(&self.proxy), Self::FAST_PROXY_MAX_EDGE);
                self.fast_proxy = Some(Arc::new(refreshed));
            }
            if self.native_healed {
                let source = Arc::make_mut(&mut self.source);
                heal::restore(&mut self.native_patches, |p| p.write_source(source));
                self.native_healed = false;
            }
            self.healed = spots.to_vec();
            self.generation += 1;
        }
        if native && !self.native_healed && !self.healed.is_empty() {
            let source = Arc::make_mut(&mut self.source);
            for s in &self.healed {
                if let Some(p) = heal::apply_source(source, s) {
                    self.native_patches.push(p);
                }
            }
            self.native_healed = true;
        }
    }

    /// Approximate working memory footprint in bytes (source + proxies).
    pub fn memory_bytes(&self) -> usize {
        let linear = |b: &LinearBuffer| b.pixels.len() * size_of::<[f32; 3]>();
        self.source.bytes() + linear(&self.proxy) + self.fast_proxy.as_deref().map_or(0, linear)
    }
}

/// Area-averaged downscale to at most `max_edge` on the long side (never upscales).
pub fn downscale(src: Level<'_>, max_edge: u32) -> LinearBuffer {
    let (sw, sh) = src.dims();
    let scale = (max_edge as f32 / sw.max(sh).max(1) as f32).min(1.0);
    let dw = ((sw as f32 * scale).round() as u32).max(1);
    let dh = ((sh as f32 * scale).round() as u32).max(1);
    resample_area(src, dw, dh)
}

/// Exact fractional-coverage box resample to `dw × dh` (`dw <= sw`, `dh <= sh`).
pub fn resample_area(src: Level<'_>, dw: u32, dh: u32) -> LinearBuffer {
    let (sw, sh) = src.dims();
    let (swu, dwu) = (sw as usize, dw as usize);
    let mut pixels = vec![[0.0_f32; 3]; dwu * dh as usize];
    if (sw, sh) == (dw, dh) {
        pixels.par_chunks_mut(dwu).enumerate().for_each(|(y, row)| {
            for (x, p) in row.iter_mut().enumerate() {
                *p = src.at(y * swu + x);
            }
        });
    } else {
        let xs = spans(sw, dw);
        let ys = spans(sh, dh);
        pixels.par_chunks_mut(dwu).enumerate().for_each(|(y, out)| {
            let ry = &ys[y];
            let mut acc = vec![[0.0_f32; 3]; dwu];
            for (k, wy) in ry.weights() {
                for (a, rx) in acc.iter_mut().zip(&xs) {
                    let mut p = [0.0_f32; 3];
                    for (j, wx) in rx.weights() {
                        let v = src.at(k * swu + j);
                        for c in 0..3 {
                            p[c] += v[c] * wx;
                        }
                    }
                    for c in 0..3 {
                        a[c] += p[c] * wy;
                    }
                }
            }
            out.copy_from_slice(&acc);
        });
    }
    LinearBuffer {
        width: dw,
        height: dh,
        pixels,
    }
}

/// Source interval covered by one destination pixel, with normalized partial-coverage weights.
pub(crate) struct Span {
    start: usize,
    end: usize,
    first: f32,
    last: f32,
    unit: f32,
}

impl Span {
    #[inline(always)]
    pub fn weights(&self) -> impl Iterator<Item = (usize, f32)> + '_ {
        (self.start..self.end).map(|i| {
            let w = if i == self.start {
                self.first
            } else if i + 1 == self.end {
                self.last
            } else {
                self.unit
            };
            (i, w)
        })
    }

    pub fn range(&self) -> (usize, usize) {
        (self.start, self.end)
    }
}

pub(crate) fn spans(src: u32, dst: u32) -> Vec<Span> {
    let step = src as f64 / dst as f64;
    (0..dst)
        .map(|i| {
            let a = i as f64 * step;
            let b = ((i + 1) as f64 * step).min(src as f64);
            let start = (a.floor() as usize).min(src as usize - 1);
            let end = (b.ceil() as usize).clamp(start + 1, src as usize);
            let first = ((start + 1) as f64).min(b) - a;
            let last = b - (end - 1) as f64;
            let total = if end - start == 1 {
                first
            } else {
                first + last + (end - start - 2) as f64
            };
            Span {
                start,
                end,
                first: (first / total) as f32,
                last: (last / total) as f32,
                unit: (1.0 / total) as f32,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn area_resample_preserves_flat_fields_and_mean() {
        let rgb: Vec<u8> = (0..97 * 61 * 3).map(|i| (i * 37 % 251) as u8).collect();
        let src = SourceImage {
            width: 97,
            height: 61,
            data: SourceData::Rgb8(rgb),
            space: SourceSpace::Srgb,
        };
        let mean = |b: &LinearBuffer| {
            b.pixels.iter().map(|p| p[1] as f64).sum::<f64>() / b.pixels.len() as f64
        };
        let full = resample_area(Level::Source(&src), 97, 61);
        let small = resample_area(Level::Source(&src), 40, 25);
        assert!((mean(&full) - mean(&small)).abs() < 1e-4);
    }

    #[test]
    fn display_p3_matrices_are_inverse() {
        let v = [0.3, 0.8, 0.1];
        let back = mat3(&P3_TO_SRGB, mat3(&SRGB_TO_P3, v));
        for c in 0..3 {
            assert!((back[c] - v[c]).abs() < 1e-5);
        }
    }
}
