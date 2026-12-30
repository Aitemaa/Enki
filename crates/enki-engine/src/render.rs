//! Tile renderer shared by the interactive preview, the zoomed detail view, and export.

use std::ops::Range;

use enki_core::local::{Mask, MaskComponent, OpticsParams};
use enki_core::lut::Lut3D;
use enki_core::recipe::{CropRect, EditRecipe};
use rayon::prelude::*;

use crate::analysis::{Analysis, log_luma};
use crate::effects::{Finish, OutputGamut};
use crate::filter::{Plane, box_blur, gaussian, guided};
use crate::geometry::{ViewMap, geometry_output_dims};
use crate::image::{Level, LinearBuffer, WorkingImage, resample_area, spans};
use crate::mask::{PreparedMask, RasterCache};
use crate::math::*;
use crate::tone::{Chunk, Lane, N, Needs, Tone};
use crate::{Histogram256, RenderFlags, RenderedFrame};

const TILE_W: usize = 768;
/// Rows shaded per task when the base stage is ready; must divide `Job::band_rows`.
const STRIP_ROWS: usize = 16;

/// Everything the base stage depends on; equal keys mean cached tiles are reusable.
#[derive(Debug, Clone, PartialEq)]
struct BaseKey {
    generation: u64,
    fast: bool,
    map: ViewMap,
    out: [u32; 2],
    optics: OpticsParams,
    detail: [f32; 8],
    masks: Vec<(Vec<MaskComponent>, bool, f32)>,
    sharpen_view: bool,
}

/// Reusable base-stage tiles plus rasterized brush masks for one photo.
#[derive(Debug, Default)]
pub struct RenderCache {
    key: Option<BaseKey>,
    needs: Needs,
    tiles: Vec<Vec<Base>>,
    raster: RasterCache,
}

impl RenderCache {
    pub fn clear(&mut self) {
        self.key = None;
        self.tiles = Vec::new();
    }
}

/// Pre-tone pixels and spatial maps for one tile; empty planes were not needed.
#[derive(Debug, Default)]
struct Base {
    rgb: Vec<[f32; 3]>,
    region: Vec<f32>,
    clarity: Vec<f32>,
    texture: Vec<f32>,
    haze: Vec<f32>,
    sharp: Vec<f32>,
    view: Vec<f32>,
    alpha: Vec<Vec<f32>>,
}

#[derive(Clone, Copy)]
struct Rect {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
}

impl Rect {
    fn w(&self) -> usize {
        self.x1 - self.x0
    }
    fn h(&self) -> usize {
        self.y1 - self.y0
    }
}

struct Job<'a> {
    level: Level<'a>,
    map: ViewMap,
    out: [usize; 2],
    /// Exact pixel copy geometry (crop origin, rotated frame) when no resampling is needed.
    exact: Option<[usize; 4]>,
    turns: u8,
    flips: [bool; 2],
    passthrough: bool,
    taps: usize,
    /// Output pixels per native source pixel.
    px: f32,
    recipe: &'a EditRecipe,
    tone: Tone<'a>,
    finish: Finish,
    needs: Needs,
    masks: Vec<PreparedMask>,
    noise: Vec<f32>,
    analysis: Option<&'a Analysis>,
    halo: usize,
    sharpen_view: bool,
    overlay: Option<usize>,
}

struct Setup<'a> {
    image: &'a WorkingImage,
    level: Level<'a>,
    recipe: &'a EditRecipe,
    lut: Option<&'a Lut3D>,
    raster: &'a RasterCache,
    /// Full output frame size; the job may render any rectangle of it.
    out: [u32; 2],
    gamut: OutputGamut,
    overlay: Option<usize>,
    sharpen_view: bool,
    extra_needs: Needs,
}

impl<'a> Job<'a> {
    fn new(s: Setup<'a>) -> Self {
        let r = s.recipe;
        let g = &r.geometry;
        let (lw, lh) = s.level.dims();
        let map = ViewMap::new(s.image.width(), s.image.height(), g, &r.optics);
        let mut picked: Vec<&Mask> = r.masks.iter().filter(|m| m.has_effect()).collect();
        let active = picked.len();
        let overlay = s.overlay.and_then(|i| r.masks.get(i)).map(|m| {
            match picked.iter().position(|p| std::ptr::eq(*p, m)) {
                Some(i) => i,
                None => {
                    picked.push(m);
                    picked.len() - 1
                }
            }
        });
        let probe = Tone::new(r, &picked[..active], s.lut, [1.0; 3]);
        let mut needs = probe.needs().union(s.extra_needs);
        needs.sharpen |= s.sharpen_view;
        let analysis = (needs.region || needs.clarity || needs.texture || needs.haze)
            .then(|| s.image.analysis());
        let tone = match analysis {
            Some(a) => Tone::new(r, &picked[..active], s.lut, a.airlight),
            None => probe,
        };
        let odd = g.rotate_90 % 2 == 1;
        let level_dims = geometry_output_dims(lw, lh, g);
        let lens = r.optics.ca_red != 0.0 || r.optics.ca_blue != 0.0 || r.optics.vignette != 0.0;
        let exact = (!map.is_warped() && !lens && level_dims == (s.out[0], s.out[1])).then(|| {
            let (fw, fh) = if odd { (lh, lw) } else { (lw, lh) };
            let c = g.crop.clamped();
            let x = ((c.x * fw as f32).round() as u32).min(fw - s.out[0].min(fw));
            let y = ((c.y * fh as f32).round() as u32).min(fh - s.out[1].min(fh));
            [x as usize, y as usize, fw as usize, fh as usize]
        });
        let (nat_w, _) = geometry_output_dims(s.image.width(), s.image.height(), g);
        let px = s.out[0] as f32 / nat_w as f32;
        let density = level_dims.0 as f32 / s.out[0] as f32;
        let noise: Vec<f32> = picked[..active]
            .iter()
            .map(|m| m.sliders.noise / 100.0)
            .collect();
        let d = &r.detail;
        let denoise = d.has_noise_reduction() || noise.iter().any(|&n| n > 0.0);
        let mut halo = 0.0;
        if denoise {
            halo += 26.0 * px + 4.0;
        }
        if needs.sharpen {
            halo += d.sharpen_radius.max(1.0) * px * 3.0 + 3.0;
        }
        if r.optics.defringe_purple > 0.0 || r.optics.defringe_green > 0.0 {
            halo += 4.0;
        }
        let defringe = r.optics.defringe_purple > 0.0 || r.optics.defringe_green > 0.0;
        Self {
            level: s.level,
            passthrough: exact.is_some_and(|e| {
                e[0] == 0 && e[1] == 0 && !g.flip_h && !g.flip_v && g.rotate_90.is_multiple_of(4)
            }) && s.out == [lw, lh]
                && !denoise
                && !defringe,
            exact,
            turns: g.rotate_90 % 4,
            flips: [g.flip_h, g.flip_v],
            taps: ((density - 0.25).ceil() as usize).clamp(1, 4),
            px,
            masks: picked
                .iter()
                .map(|m| PreparedMask::new(m, map.source_extent(), s.raster))
                .collect(),
            map,
            out: [s.out[0] as usize, s.out[1] as usize],
            finish: Finish::new(&r.effects, s.out[0], s.out[1], s.gamut),
            recipe: r,
            tone,
            needs,
            noise,
            analysis,
            halo: halo.ceil() as usize,
            sharpen_view: s.sharpen_view,
            overlay,
        }
    }

    fn needs_base(&self) -> bool {
        !self.passthrough || self.needs != Needs::default() || !self.masks.is_empty()
    }

    fn band_rows(&self) -> usize {
        if self.halo > 8 { 128 } else { 64 }
    }

    #[inline(always)]
    fn uv(&self, x: usize, y: usize) -> [f32; 2] {
        [
            (x as f32 + 0.5) / self.out[0] as f32,
            (y as f32 + 0.5) / self.out[1] as f32,
        ]
    }

    #[inline(always)]
    fn exact_index(&self, e: [usize; 4], x: usize, y: usize) -> usize {
        let [ox, oy, fw, fh] = e;
        let mut fx = (ox + x).min(fw - 1);
        let mut fy = (oy + y).min(fh - 1);
        if self.flips[0] {
            fx = fw - 1 - fx;
        }
        if self.flips[1] {
            fy = fh - 1 - fy;
        }
        match self.turns {
            1 => (fw - 1 - fx) * fh + fy,
            2 => (fh - 1 - fy) * fw + (fw - 1 - fx),
            3 => fx * fh + (fh - 1 - fy),
            _ => fy * fw + fx,
        }
    }

    fn sample_rect(&self, r: Rect) -> Vec<[f32; 3]> {
        let mut out = Vec::with_capacity(r.w() * r.h());
        if let Some(e) = self.exact {
            for y in r.y0..r.y1 {
                out.extend((r.x0..r.x1).map(|x| self.level.at(self.exact_index(e, x, y))));
            }
            return out;
        }
        let (lw, lh) = self.level.dims();
        let long = lw.max(lh) as f32;
        let o = &self.recipe.optics;
        let ca = [o.ca_red / 100.0 * 0.003, 0.0, o.ca_blue / 100.0 * 0.003];
        let has_ca = ca[0] != 0.0 || ca[2] != 0.0;
        let half = self.map.source_extent().map(|v| v * 0.5);
        let vig_exp = 0.7 + o.vignette_midpoint / 100.0 * 2.4;
        let n = self.taps;
        let weight = 1.0 / (n * n) as f32;
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                let mut acc = [0.0_f32; 3];
                for t in 0..n * n {
                    let uv = [
                        (x as f32 + ((t % n) as f32 + 0.5) / n as f32) / self.out[0] as f32,
                        (y as f32 + ((t / n) as f32 + 0.5) / n as f32) / self.out[1] as f32,
                    ];
                    let p = self.map.to_source(uv);
                    let c = [p[0] - half[0], p[1] - half[1]];
                    let at = |k: f32| {
                        self.level.sample(
                            (half[0] + c[0] * (1.0 + k)) * long - 0.5,
                            (half[1] + c[1] * (1.0 + k)) * long - 0.5,
                        )
                    };
                    let mut v = at(0.0).unwrap_or([0.0; 3]);
                    if has_ca {
                        v[0] = at(ca[0]).map_or(v[0], |s| s[0]);
                        v[2] = at(ca[2]).map_or(v[2], |s| s[2]);
                    }
                    if o.vignette != 0.0 {
                        let r2 = self.map.radius2(c[0], c[1]);
                        let k = exp2(o.vignette / 100.0 * 1.6 * r2.powf(vig_exp));
                        v = v.map(|s| s * k);
                    }
                    for i in 0..3 {
                        acc[i] += v[i];
                    }
                }
                out.push(acc.map(|v| v * weight));
            }
        }
        out
    }

    fn build(&self, tile: Rect) -> Base {
        let h = self.halo;
        let ext = Rect {
            x0: tile.x0.saturating_sub(h),
            y0: tile.y0.saturating_sub(h),
            x1: (tile.x1 + h).min(self.out[0]),
            y1: (tile.y1 + h).min(self.out[1]),
        };
        let (w, eh) = (ext.w(), ext.h());
        let mut rgb = self.sample_rect(ext);
        let o = &self.recipe.optics;
        if o.defringe_purple > 0.0 || o.defringe_green > 0.0 {
            defringe(&mut rgb, w, eh, o.defringe_purple, o.defringe_green);
        }
        let d = &self.recipe.detail;
        if d.has_noise_reduction() {
            let nr = Denoise {
                luma: d.nr_luma,
                luma_detail: d.nr_luma_detail,
                luma_contrast: d.nr_luma_contrast,
                color: d.nr_color,
                color_detail: d.nr_color_detail,
                color_smooth: d.nr_color_smooth,
            };
            nr.apply(&mut rgb, w, eh, self.px);
        }

        let points: Vec<[f32; 2]> = if self.masks.is_empty() && self.analysis.is_none() {
            Vec::new()
        } else {
            (ext.y0..ext.y1)
                .flat_map(|y| (ext.x0..ext.x1).map(move |x| (x, y)))
                .map(|(x, y)| self.map.to_source(self.uv(x, y)))
                .collect()
        };
        let mut alpha: Vec<Vec<f32>> = self
            .masks
            .iter()
            .map(|m| {
                points
                    .iter()
                    .zip(&rgb)
                    .map(|(&p, &c)| m.alpha(p, c))
                    .collect()
            })
            .collect();

        if self.noise.iter().any(|&n| n > 0.0) {
            let mut strong = rgb.clone();
            Denoise::STRONG.apply(&mut strong, w, eh, self.px);
            for (i, (p, s)) in rgb.iter_mut().zip(&strong).enumerate() {
                let k: f32 = self.noise.iter().zip(&alpha).map(|(n, a)| n * a[i]).sum();
                let k = k.clamp(0.0, 1.0);
                for c in 0..3 {
                    p[c] += (s[c] - p[c]) * k;
                }
            }
        }

        let mut base = Base::default();
        if let Some(a) = self.analysis {
            let n = self.needs;
            let on = [n.region, n.clarity, n.texture, n.haze];
            let out = [
                &mut base.region,
                &mut base.clarity,
                &mut base.texture,
                &mut base.haze,
            ];
            let mut out: Vec<(usize, &mut Vec<f32>)> = out
                .into_iter()
                .enumerate()
                .filter(|(i, _)| on[*i])
                .collect();
            for (_, v) in &mut out {
                v.reserve_exact(tile.w() * tile.h());
            }
            for y in tile.y0..tile.y1 {
                let o = (y - ext.y0) * w + tile.x0 - ext.x0;
                for (&p, &c) in points[o..o + tile.w()].iter().zip(&rgb[o..]) {
                    let m = a.maps(p, log_luma(c));
                    for (i, v) in &mut out {
                        v.push(m[*i]);
                    }
                }
            }
        }
        if self.needs.sharpen {
            let (sharp, view) = self.sharpen_map(&rgb, w, eh);
            base.sharp = crop(&sharp, w, ext, tile);
            if self.sharpen_view {
                base.view = crop(&view, w, ext, tile);
            }
        }
        if h > 0 {
            alpha.iter_mut().for_each(|a| *a = crop(a, w, ext, tile));
        }
        base.alpha = alpha;
        base.rgb = if h > 0 { crop(&rgb, w, ext, tile) } else { rgb };
        base
    }

    /// High-pass detail and the edge mask that gates it.
    fn sharpen_map(&self, rgb: &[[f32; 3]], w: usize, h: usize) -> (Vec<f32>, Vec<f32>) {
        let d = &self.recipe.detail;
        let p = Plane::from_fn(w, h, |i| {
            fmax(luma(rgb[i][0], rgb[i][1], rgb[i][2]), 0.0).sqrt()
        });
        let blur = gaussian(&p, d.sharpen_radius * self.px);
        let soft = gaussian(&p, (1.2 * self.px).max(0.6));
        let thr = (d.sharpen_masking / 100.0).powi(2) * 0.16;
        let edge: Vec<f32> = (0..w * h)
            .map(|i| {
                if thr <= 0.0 {
                    return 1.0;
                }
                let (x, y) = (i % w, i / w);
                let at = |x: usize, y: usize| soft.data[y * w + x];
                let gx = at((x + 1).min(w - 1), y) - at(x.saturating_sub(1), y);
                let gy = at(x, (y + 1).min(h - 1)) - at(x, y.saturating_sub(1));
                smooth01(((gx * gx + gy * gy).sqrt() - thr * 0.25) / (thr * 0.75))
            })
            .collect();
        let sharp = (0..w * h)
            .map(|i| (p.data[i] - blur.data[i]) * edge[i])
            .collect();
        (sharp, edge)
    }

    /// Evaluates `rows` of a tile, handing encoded chunks to `sink`.
    fn shade(
        &self,
        tile: Rect,
        rows: Range<usize>,
        base: Option<&Base>,
        mut sink: impl FnMut(&Shaded<'_>),
    ) {
        let mut c = Chunk::new(self.masks.len());
        let (lw, _) = self.level.dims();
        let w = tile.w();
        let mut u: Lane = [0.0; N];
        for y in rows {
            let v = (y as f32 + 0.5) / self.out[1] as f32;
            let row = (y - tile.y0) * w;
            for x in (tile.x0..tile.x1).step_by(N) {
                let n = N.min(tile.x1 - x);
                let at = row + x - tile.x0;
                match base {
                    Some(b) => {
                        for (i, p) in b.rgb[at..at + n].iter().enumerate() {
                            c.r[i] = p[0];
                            c.g[i] = p[1];
                            c.b[i] = p[2];
                        }
                        load(&mut c.d_region, &b.region, at, n);
                        load(&mut c.d_clarity, &b.clarity, at, n);
                        load(&mut c.d_texture, &b.texture, at, n);
                        load(&mut c.haze, &b.haze, at, n);
                        load(&mut c.sharp, &b.sharp, at, n);
                        for (lane, a) in c.alpha.iter_mut().zip(&b.alpha) {
                            load(lane, a, at, n);
                        }
                    }
                    None => {
                        let o = y * lw as usize + x;
                        if let Level::Linear(b) = self.level {
                            for (i, p) in b.pixels[o..o + n].iter().enumerate() {
                                c.r[i] = p[0];
                                c.g[i] = p[1];
                                c.b[i] = p[2];
                            }
                        } else {
                            for i in 0..n {
                                [c.r[i], c.g[i], c.b[i]] = self.level.at(o + i);
                            }
                        }
                    }
                }
                self.tone.eval(&mut c);
                for (i, u) in u.iter_mut().enumerate() {
                    *u = ((x + i) as f32 + 0.5) / self.out[0] as f32;
                }
                self.finish.apply([&mut c.r, &mut c.g, &mut c.b], &u, v);
                sink(&Shaded {
                    x,
                    y,
                    n,
                    rgb: [&c.r, &c.g, &c.b],
                    alpha: self.overlay.map(|i| &c.alpha[i]),
                    view: base
                        .filter(|b| !b.view.is_empty())
                        .map(|b| &b.view[at..at + n]),
                });
            }
        }
    }

    fn tiles(&self, rect: Rect, rows: usize) -> Vec<Vec<Rect>> {
        (rect.y0..rect.y1)
            .step_by(rows)
            .map(|y0| {
                (rect.x0..rect.x1)
                    .step_by(TILE_W)
                    .map(|x0| Rect {
                        x0,
                        y0,
                        x1: (x0 + TILE_W).min(rect.x1),
                        y1: (y0 + rows).min(rect.y1),
                    })
                    .collect()
            })
            .collect()
    }

    /// Renders `rect` to RGBA8 with a histogram, reusing `cached` base tiles when given.
    fn to_frame(
        &self,
        rect: Rect,
        cached: Option<&[Vec<Base>]>,
        flags: RenderFlags,
    ) -> RenderedFrame {
        let (w, h) = (rect.w(), rect.h());
        let rows = self.band_rows();
        let tiles = self.tiles(rect, rows);
        let strip = if cached.is_some() || !self.needs_base() {
            STRIP_ROWS
        } else {
            rows
        };
        let mut rgba = vec![0u8; w * h * 4];
        let histogram = rgba
            .par_chunks_mut(strip * w * 4)
            .enumerate()
            .map(|(si, out)| {
                let mut hist = Histogram256::default();
                let bi = si * strip / rows;
                let y0 = rect.y0 + si * strip;
                let y1 = (y0 + strip).min(rect.y1);
                for (ti, &t) in tiles[bi].iter().enumerate() {
                    let built;
                    let base = match cached {
                        Some(c) => Some(&c[bi][ti]),
                        None if self.needs_base() => {
                            built = self.build(t);
                            Some(&built)
                        }
                        None => None,
                    };
                    self.shade(t, y0..y1, base, |s| {
                        let o = ((s.y - y0) * w + s.x - rect.x0) * 4;
                        write_rgba(s, &mut out[o..o + s.n * 4], &mut hist, flags);
                    });
                }
                hist
            })
            .reduce(Histogram256::default, |mut a, b| {
                a.merge(&b);
                a
            });
        RenderedFrame {
            width: w as u32,
            height: h as u32,
            rgba,
            histogram,
        }
    }

    fn full(&self) -> Rect {
        Rect {
            x0: 0,
            y0: 0,
            x1: self.out[0],
            y1: self.out[1],
        }
    }
}

struct Shaded<'a> {
    x: usize,
    y: usize,
    n: usize,
    rgb: [&'a Lane; 3],
    alpha: Option<&'a Lane>,
    view: Option<&'a [f32]>,
}

fn crop<T: Copy>(v: &[T], w: usize, ext: Rect, tile: Rect) -> Vec<T> {
    let mut out = Vec::with_capacity(tile.w() * tile.h());
    for y in tile.y0..tile.y1 {
        let o = (y - ext.y0) * w + tile.x0 - ext.x0;
        out.extend_from_slice(&v[o..o + tile.w()]);
    }
    out
}

#[inline(always)]
fn load(lane: &mut Lane, src: &[f32], at: usize, n: usize) {
    if !src.is_empty() {
        lane[..n].copy_from_slice(&src[at..at + n]);
    }
}

/// Rounds `v` in `[0, 1]` to `0..=255` without a saturating cast.
#[inline(always)]
fn quant(v: f32) -> u8 {
    (v * 255.0 + 8_388_608.0).to_bits() as u8
}

fn write_rgba(s: &Shaded<'_>, out: &mut [u8], hist: &mut Histogram256, flags: RenderFlags) {
    let mut q = [[0u8; N]; 3];
    for (d, lane) in q.iter_mut().zip(s.rgb) {
        for i in 0..N {
            d[i] = quant(lane[i]);
        }
    }
    let [r, g, b] = &q;
    let (mut lo, mut hi) = (0u32, 0u32);
    for i in 0..s.n {
        hist.r[r[i] as usize] += 1;
        hist.g[g[i] as usize] += 1;
        hist.b[b[i] as usize] += 1;
        lo += (r[i].max(g[i]).max(b[i]) <= 1) as u32;
        hi += (r[i].min(g[i]).min(b[i]) >= 254) as u32;
    }
    hist.shadow_clipped += lo as u64;
    hist.highlight_clipped += hi as u64;
    let px = out.as_chunks_mut::<4>().0;
    for (i, p) in px.iter_mut().enumerate() {
        *p = [r[i], g[i], b[i], 255];
    }
    if flags.show_clipping && lo + hi > 0 {
        for p in px.iter_mut() {
            if p[0].max(p[1]).max(p[2]) <= 1 {
                *p = [0x3B, 0x82, 0xF6, 255];
            } else if p[0].min(p[1]).min(p[2]) >= 254 {
                *p = [0xE8, 0x26, 0x2D, 255];
            }
        }
    }
    if let Some(a) = s.alpha {
        for (p, &a) in px.iter_mut().zip(a) {
            if flags.mask_alpha {
                let v = quant(sat(a));
                *p = [v, v, v, 255];
                continue;
            }
            let k = a * 0.55;
            for (c, t) in p.iter_mut().zip([232.0, 38.0, 45.0]) {
                *c = (*c as f32 + (t - *c as f32) * k + 0.5) as u8;
            }
        }
    }
    if let Some(v) = s.view {
        for (p, &v) in px.iter_mut().zip(v) {
            let c = quant(sat(v));
            *p = [c, c, c, 255];
        }
    }
}

fn defringe(rgb: &mut [[f32; 3]], w: usize, h: usize, purple: f32, green: f32) {
    let p = Plane::from_fn(w, h, |i| {
        fmax(luma(rgb[i][0], rgb[i][1], rgb[i][2]), 0.0).sqrt()
    });
    let mean = box_blur(&p, 2);
    let (purple, green) = (purple / 100.0, green / 100.0);
    for (i, px) in rgb.iter_mut().enumerate() {
        let edge = smooth01(((p.data[i] - mean.data[i]).abs() - 0.015) * (1.0 / 0.05));
        let q = px.map(|v| fmax(v, 0.0).sqrt());
        let pu = smooth01((fmin(q[0], q[2]) - q[1] - 0.02) * (1.0 / 0.08)) * purple;
        let gr = smooth01((q[1] - fmax(q[0], q[2]) - 0.02) * (1.0 / 0.08)) * green;
        let k = fmin(pu + gr, 1.0) * edge;
        let y = luma(px[0], px[1], px[2]);
        for v in px {
            *v += (y - *v) * k;
        }
    }
}

struct Denoise {
    luma: f32,
    luma_detail: f32,
    luma_contrast: f32,
    color: f32,
    color_detail: f32,
    color_smooth: f32,
}

impl Denoise {
    const STRONG: Self = Self {
        luma: 80.0,
        luma_detail: 40.0,
        luma_contrast: 0.0,
        color: 100.0,
        color_detail: 40.0,
        color_smooth: 60.0,
    };

    fn apply(&self, rgb: &mut [[f32; 3]], w: usize, h: usize, px: f32) {
        let px = px.min(1.0);
        let enc: Vec<[f32; 3]> = rgb.iter().map(|p| p.map(|v| fmax(v, 0.0).sqrt())).collect();
        let y = Plane::from_fn(w, h, |i| {
            0.25 * enc[i][0] + 0.5 * enc[i][1] + 0.25 * enc[i][2]
        });
        let mut yd = y.clone();
        if self.luma > 0.0 {
            let k = self.luma / 100.0;
            let r = ((4.0 * px).round() as usize).max(1);
            let eps = k * k * 0.02 * (1.7 - 1.5 * self.luma_detail / 100.0) * px;
            yd = guided(&y, &y, r, eps);
            if self.luma_contrast > 0.0 {
                let lost = box_blur(&y.zip(&yd, |a, b| a - b), 1);
                yd = yd.zip(&lost, |a, b| a + b * self.luma_contrast / 100.0);
            }
        }
        let mut chroma = [
            Plane::from_fn(w, h, |i| enc[i][0] - y.data[i]),
            Plane::from_fn(w, h, |i| enc[i][2] - y.data[i]),
        ];
        if self.color > 0.0 {
            let r = (((4.0 + 8.0 * self.color_smooth / 100.0) * px).round() as usize).max(1);
            let eps = 0.012 * (1.2 - self.color_detail / 100.0);
            let k = (self.color / 100.0).sqrt();
            for c in &mut chroma {
                let s = guided(c, &yd, r, eps);
                *c = c.zip(&s, |a, b| a + (b - a) * k);
            }
        }
        for (i, p) in rgb.iter_mut().enumerate() {
            let (l, cr, cb) = (yd.data[i], chroma[0].data[i], chroma[1].data[i]);
            let r = l + cr;
            let b = l + cb;
            let g = l - 0.5 * (cr + cb);
            *p = [r, g, b].map(|v| fmax(v, 0.0) * fmax(v, 0.0));
        }
    }
}

fn effective(recipe: &EditRecipe, flags: RenderFlags) -> EditRecipe {
    let mut r = if flags.bypass_edits {
        EditRecipe {
            geometry: recipe.geometry,
            ..Default::default()
        }
    } else {
        recipe.clone()
    };
    if flags.ignore_crop {
        r.geometry.crop = CropRect::default();
    }
    r
}

/// Renders the whole frame from an interactive proxy, reusing cached base-stage tiles.
pub fn render_preview(
    image: &mut WorkingImage,
    recipe: &EditRecipe,
    active_lut: Option<&Lut3D>,
    flags: RenderFlags,
    cache: &mut RenderCache,
) -> RenderedFrame {
    let recipe = effective(recipe, flags);
    image.sync_heals(&recipe.heals, false);
    let fast = flags.fast_drag && image.fast_proxy.is_some();
    let level = if fast {
        Level::Linear(image.smallest())
    } else {
        Level::Linear(&image.proxy)
    };
    let (lw, lh) = level.dims();
    let (ow, oh) = geometry_output_dims(lw, lh, &recipe.geometry);
    let d = &recipe.detail;
    let raster = std::mem::take(&mut cache.raster);
    let setup = |extra_needs| {
        Job::new(Setup {
            image,
            level,
            recipe: &recipe,
            lut: active_lut.filter(|_| !flags.bypass_edits),
            raster: &raster,
            out: [ow, oh],
            gamut: OutputGamut::Srgb,
            overlay: flags.mask_overlay.filter(|_| !flags.bypass_edits),
            sharpen_view: flags.sharpen_mask,
            extra_needs,
        })
    };
    let mut job = setup(Needs::default());
    let key = BaseKey {
        generation: image.generation,
        fast,
        map: job.map,
        out: [ow, oh],
        optics: recipe.optics,
        detail: [
            d.nr_luma,
            d.nr_luma_detail,
            d.nr_luma_contrast,
            d.nr_color,
            d.nr_color_detail,
            d.nr_color_smooth,
            d.sharpen_radius,
            d.sharpen_masking,
        ],
        masks: recipe
            .masks
            .iter()
            .enumerate()
            .filter(|(i, m)| m.has_effect() || flags.mask_overlay == Some(*i))
            .map(|(_, m)| (m.components.clone(), m.invert, m.sliders.noise))
            .collect(),
        sharpen_view: flags.sharpen_mask,
    };
    let frame = if job.needs_base() {
        let same = cache.key.as_ref() == Some(&key);
        if !(same && cache.needs.covers(job.needs)) {
            cache.tiles = Vec::new();
            if same {
                job = setup(cache.needs);
            }
            let bands = job.tiles(job.full(), job.band_rows());
            cache.tiles = bands
                .par_iter()
                .map(|band| band.iter().map(|&t| job.build(t)).collect())
                .collect();
            cache.key = Some(key);
            cache.needs = job.needs;
        } else if cache.needs != job.needs {
            job = setup(cache.needs);
        }
        job.to_frame(job.full(), Some(&cache.tiles), flags)
    } else {
        job.to_frame(job.full(), None, flags)
    };
    cache.raster = raster;
    frame
}

/// Visible part of the output frame at an arbitrary zoom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegionView {
    /// Size the whole (cropped) output frame would have at this zoom.
    pub full: [u32; 2],
    /// `[x, y, w, h]` rendered from that frame.
    pub rect: [u32; 4],
}

/// Renders only `view.rect`, reading native source pixels when the proxy is too coarse.
pub fn render_region(
    image: &mut WorkingImage,
    recipe: &EditRecipe,
    active_lut: Option<&Lut3D>,
    flags: RenderFlags,
    view: RegionView,
    cache: &RenderCache,
) -> RenderedFrame {
    let recipe = effective(recipe, flags);
    let (nat_w, _) = geometry_output_dims(image.width(), image.height(), &recipe.geometry);
    let wanted = view.full[0] as f32 / nat_w as f32 * image.width().max(image.height()) as f32;
    let native = wanted > image.proxy.width.max(image.proxy.height) as f32 * 1.02;
    image.sync_heals(&recipe.heals, native);
    let level = if native {
        Level::Source(&image.source)
    } else {
        Level::Linear(&image.proxy)
    };
    let job = Job::new(Setup {
        image,
        level,
        recipe: &recipe,
        lut: active_lut.filter(|_| !flags.bypass_edits),
        raster: &cache.raster,
        out: view.full.map(|v| v.max(1)),
        gamut: OutputGamut::Srgb,
        overlay: flags.mask_overlay.filter(|_| !flags.bypass_edits),
        sharpen_view: flags.sharpen_mask,
        extra_needs: Needs::default(),
    });
    let [x, y, w, h] = view.rect.map(|v| v as usize);
    let x0 = x.min(job.out[0] - 1);
    let y0 = y.min(job.out[1] - 1);
    let rect = Rect {
        x0,
        y0,
        x1: (x + w).clamp(x0 + 1, job.out[0]),
        y1: (y + h).clamp(y0 + 1, job.out[1]),
    };
    job.to_frame(rect, None, flags)
}

/// Renders a small standalone buffer (preset thumbnails) without touching any cache.
pub fn render_thumbnail(
    thumb: &WorkingImage,
    recipe: &EditRecipe,
    active_lut: Option<&Lut3D>,
) -> RenderedFrame {
    let (w, h) = geometry_output_dims(thumb.proxy.width, thumb.proxy.height, &recipe.geometry);
    let raster = RasterCache::default();
    let job = Job::new(Setup {
        image: thumb,
        level: Level::Linear(&thumb.proxy),
        recipe,
        lut: active_lut,
        raster: &raster,
        out: [w, h],
        gamut: OutputGamut::Srgb,
        overlay: None,
        sharpen_view: false,
        extra_needs: Needs::default(),
    });
    job.to_frame(job.full(), None, RenderFlags::default())
}

/// Export rendering options independent of the file format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ExportSettings {
    pub max_long_edge: Option<u32>,
    pub sixteen_bit: bool,
    pub gamut: OutputGamut,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExportPixels {
    Rgb8(Vec<u8>),
    Rgb16(Vec<u16>),
}

/// Finished full-quality render, packed RGB.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportFrame {
    pub width: u32,
    pub height: u32,
    pub pixels: ExportPixels,
}

/// Final output size for a photo of `src_w × src_h` after geometry and the long-edge limit.
pub fn export_dims(src_w: u32, src_h: u32, recipe: &EditRecipe, limit: Option<u32>) -> (u32, u32) {
    let (w, h) = geometry_output_dims(src_w, src_h, &recipe.geometry);
    match limit {
        Some(l) if l > 0 && w.max(h) > l => {
            let k = l as f64 / w.max(h) as f64;
            (
                ((w as f64 * k).round() as u32).max(1),
                ((h as f64 * k).round() as u32).max(1),
            )
        }
        _ => (w, h),
    }
}

/// Renders the finished photo from the native source.
pub fn render_export(
    image: &mut WorkingImage,
    recipe: &EditRecipe,
    active_lut: Option<&Lut3D>,
    settings: ExportSettings,
) -> ExportFrame {
    image.sync_heals(&recipe.heals, true);
    let (sw, sh) = (image.width(), image.height());
    let (fw, fh) = export_dims(sw, sh, recipe, settings.max_long_edge);
    let (nw, _) = geometry_output_dims(sw, sh, &recipe.geometry);
    let step = (nw / fw.max(1)).max(1);
    let reduced: Option<LinearBuffer> = (step >= 2).then(|| {
        resample_area(
            Level::Source(&image.source),
            (sw / step).max(1),
            (sh / step).max(1),
        )
    });
    let level = match &reduced {
        Some(b) => Level::Linear(b),
        None => Level::Source(&image.source),
    };
    let (lw, lh) = level.dims();
    let (jw, jh) = geometry_output_dims(lw, lh, &recipe.geometry);
    let raster = RasterCache::default();
    let job = Job::new(Setup {
        image,
        level,
        recipe,
        lut: active_lut,
        raster: &raster,
        out: [jw, jh],
        gamut: settings.gamut,
        overlay: None,
        sharpen_view: false,
        extra_needs: Needs::default(),
    });
    let untouched = EditRecipe {
        geometry: Default::default(),
        ..recipe.clone()
    }
    .is_identity();
    let exact = job.exact.is_some() && (jw, jh) == (fw, fh);
    let dither = !(untouched && exact) || image.source.is_16_bit();
    let len = fw as usize * fh as usize * 3;
    let pixels = if settings.sixteen_bit {
        let mut out = vec![0u16; len];
        export_rows(&job, fw as usize, fh as usize, &mut out, |v, _, _| {
            (v * 65_535.0 + 0.5) as u16
        });
        ExportPixels::Rgb16(out)
    } else {
        let mut out = vec![0u8; len];
        export_rows(&job, fw as usize, fh as usize, &mut out, |v, x, y| {
            let n = if dither {
                0.5 * (hash2(x, y) + hash2(x ^ 0x5A5A_5A5A, y.wrapping_add(7919)))
            } else {
                0.0
            };
            (v * 255.0 + 0.5 + n).clamp(0.0, 255.0) as u8
        });
        ExportPixels::Rgb8(out)
    };
    ExportFrame {
        width: fw,
        height: fh,
        pixels,
    }
}

fn export_rows<T: Send>(
    job: &Job<'_>,
    fw: usize,
    fh: usize,
    out: &mut [T],
    quantize: impl Fn(f32, u32, u32) -> T + Sync,
) {
    let [jw, jh] = job.out;
    let rows = job.band_rows();
    let resize = (jw, jh) != (fw, fh);
    let (xs, ys) = if resize {
        (spans(jw as u32, fw as u32), spans(jh as u32, fh as u32))
    } else {
        (Vec::new(), Vec::new())
    };
    out.par_chunks_mut(rows * fw * 3)
        .enumerate()
        .for_each(|(band, out)| {
            let y0 = band * rows;
            let count = out.len() / (fw * 3);
            let (from, to) = if resize {
                (ys[y0].range().0, ys[y0 + count - 1].range().1)
            } else {
                (y0, y0 + count)
            };
            let rect = Rect {
                x0: 0,
                y0: from,
                x1: jw,
                y1: to,
            };
            let mut linear = if resize {
                vec![[0.0_f32; 3]; jw * (to - from)]
            } else {
                Vec::new()
            };
            for t in job.tiles(rect, rect.h()).iter().flatten() {
                let built = job.needs_base().then(|| job.build(*t));
                job.shade(*t, t.y0..t.y1, built.as_ref(), |s| {
                    if resize {
                        let o = (s.y - from) * jw + s.x;
                        for (i, p) in linear[o..o + s.n].iter_mut().enumerate() {
                            *p = [
                                srgb_decode(s.rgb[0][i]),
                                srgb_decode(s.rgb[1][i]),
                                srgb_decode(s.rgb[2][i]),
                            ];
                        }
                    } else {
                        let o = ((s.y - from) * jw + s.x) * 3;
                        for (i, v) in out[o..o + s.n * 3].iter_mut().enumerate() {
                            let x = (s.x * 3 + i) as u32;
                            *v = quantize(s.rgb[i % 3][i / 3], x, s.y as u32);
                        }
                    }
                });
            }
            if !resize {
                return;
            }
            for (j, row) in out.chunks_mut(fw * 3).enumerate() {
                let y = y0 + j;
                for (x, rx) in xs.iter().enumerate() {
                    let mut acc = [0.0_f32; 3];
                    for (k, wy) in ys[y].weights() {
                        for (i, wx) in rx.weights() {
                            let p = linear[(k - from) * jw + i];
                            for c in 0..3 {
                                acc[c] += p[c] * wx * wy;
                            }
                        }
                    }
                    for c in 0..3 {
                        row[x * 3 + c] =
                            quantize(srgb_encode(acc[c]), (x * 3 + c) as u32, y as u32);
                    }
                }
            }
        });
}
